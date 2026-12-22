use std::collections::{HashMap, VecDeque};

use messbar_proto::gdx::{self, payload, Incoming as GdxIn, Reassembler};
use messbar_proto::skip8::{self, cmd as scmd, input, Incoming as SkipIn};
use messbar_proto::{bits_mask, mask_bits};
use serde::Serialize;

const TIMEOUT_MS: f64 = 5000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    GdxUsb,
    GdxBle,
    Skip8Thermometer,
    Skip8Analog,
}

/// Device info, same field names as the native `DeviceInfo`.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Info {
    pub name: String,
    pub model: Option<String>,
    pub serial: Option<String>,
    pub firmware: Option<String>,
    pub battery_percent: Option<u8>,
}

/// Channel description, same field names as the native `ChannelInfo`
/// (periods in seconds).
#[derive(Debug, Clone, Serialize)]
pub struct Channel {
    pub number: u8,
    pub name: String,
    pub unit: String,
    pub default_enabled: bool,
    pub min_period: f64,
    pub typical_period: f64,
    pub exclusive_with: Vec<u8>,
    pub range: Option<(f64, f64)>,
    pub uncertainty: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Event {
    Opened {
        info: Info,
        channels: Vec<Channel>,
    },
    Started {
        channels: Vec<u8>,
        period: f64,
    },
    Stopped,
    /// `[channel, index, time, value]`
    Samples {
        data: Vec<(u8, u64, f64, f64)>,
    },
    Error {
        message: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    Init,
    Status,
    Info,
    DefaultMask,
    SensorIds,
    SensorInfo,
    SetInput,
    SetPeriod,
    Start,
    Stop,
}

struct Request {
    step: Step,
    /// command payload (gdx) or 8-byte packet (skip8)
    bytes: Vec<u8>,
}

struct InFlight {
    step: Step,
    command: u8,
    counter: u8,
    since: f64,
}

pub struct Session {
    transport: Transport,
    queue: VecDeque<Request>,
    in_flight: Option<InFlight>,
    output: VecDeque<Vec<u8>>,
    counter: u8,
    reassembler: Reassembler,
    now: f64,

    info: Info,
    channels: Vec<Channel>,
    default_mask: u32,
    opening: bool,

    run: Option<Run>,
    pending_start: Option<(Vec<u8>, f64)>,
}

struct Run {
    period: f64,
    next: HashMap<u8, u64>,
    /// skip8 only: active channel and conversion input
    skip_channel: u8,
    skip_input: u8,
}

impl Session {
    pub fn new(kind: &str) -> Result<Self, String> {
        let transport = match kind {
            "gdx-usb" => Transport::GdxUsb,
            "gdx-ble" => Transport::GdxBle,
            "skip8-thermometer" => Transport::Skip8Thermometer,
            "skip8-analog" => Transport::Skip8Analog,
            other => return Err(format!("unbekannter Gerätetyp {other}")),
        };
        Ok(Self {
            transport,
            queue: VecDeque::new(),
            in_flight: None,
            output: VecDeque::new(),
            counter: 0xff,
            reassembler: Reassembler::new(),
            now: 0.0,
            info: Info::default(),
            channels: Vec::new(),
            default_mask: 0,
            opening: false,
            run: None,
            pending_start: None,
        })
    }

    fn is_gdx(&self) -> bool {
        matches!(self.transport, Transport::GdxUsb | Transport::GdxBle)
    }

    pub fn set_now(&mut self, now_ms: f64) {
        self.now = now_ms;
    }

    pub fn open(&mut self) {
        self.opening = true;
        if self.is_gdx() {
            self.push(Step::Init, payload::INIT.to_vec());
            self.push(Step::Status, payload::GET_STATUS.to_vec());
            self.push(Step::Info, payload::GET_INFO.to_vec());
            self.push(
                Step::DefaultMask,
                payload::GET_DEFAULT_SENSORS_MASK.to_vec(),
            );
            self.push(Step::SensorIds, payload::GET_SENSOR_IDS.to_vec());
        } else {
            self.channels = skip_channels(self.transport);
            self.push(Step::Init, skip8::encode_command(scmd::INIT, &[]).to_vec());
            self.push(
                Step::Status,
                skip8::encode_command(scmd::GET_STATUS, &[]).to_vec(),
            );
        }
        self.pump();
    }

    pub fn start(&mut self, period: Option<f64>, channels: Vec<u8>) -> Result<(), String> {
        let channels = if channels.is_empty() {
            self.channels
                .iter()
                .filter(|c| c.default_enabled)
                .map(|c| c.number)
                .collect()
        } else {
            channels
        };
        if channels.is_empty() {
            return Err("kein Messkanal ausgewählt".into());
        }
        let selected: Vec<&Channel> = self
            .channels
            .iter()
            .filter(|c| channels.contains(&c.number))
            .collect();
        if selected.len() != channels.len() {
            return Err("unbekannter Kanal".into());
        }
        for c in &selected {
            if let Some(o) = c.exclusive_with.iter().find(|o| channels.contains(*o)) {
                return Err(format!(
                    "Kanal {} nicht zusammen mit Kanal {o} messbar",
                    c.number
                ));
            }
        }
        let min = selected.iter().map(|c| c.min_period).fold(0.0, f64::max);
        let typical = selected
            .iter()
            .map(|c| c.typical_period)
            .fold(0.0, f64::max);
        let mut period = period.unwrap_or(typical).max(min).max(0.001);

        if self.is_gdx() {
            let us = (period * 1e6).round().min(u32::MAX as f64) as u32;
            period = us as f64 / 1e6;
            self.push(
                Step::SetPeriod,
                payload::set_measurement_period(us).to_vec(),
            );
            self.push(
                Step::Start,
                payload::start_measurements(bits_mask(&channels)).to_vec(),
            );
        } else {
            if channels.len() != 1 {
                return Err("dieses Interface misst nur einen Kanal".into());
            }
            let tick = if self.transport == Transport::Skip8Thermometer {
                skip8::TICK_THERMOMETER_S
            } else {
                skip8::TICK_ANALOG_S
            };
            let p = skip8::set_period(period, tick);
            period = u32::from_le_bytes(p[1..5].try_into().unwrap()) as f64 * tick;
            if self.transport == Transport::Skip8Analog {
                let inp = if channels[0] == 2 {
                    input::VIN
                } else {
                    input::VIN_LOW
                };
                self.push(
                    Step::SetInput,
                    skip8::encode_command(scmd::SET_ANALOG_INPUT_CHANNEL, &[inp]).to_vec(),
                );
            }
            self.push(Step::SetPeriod, p.to_vec());
            self.push(
                Step::Start,
                skip8::encode_command(scmd::START_MEASUREMENTS, &[]).to_vec(),
            );
        }
        self.pending_start = Some((channels, period));
        self.pump();
        Ok(())
    }

    pub fn stop(&mut self) {
        let bytes = if self.is_gdx() {
            payload::STOP_MEASUREMENTS.to_vec()
        } else {
            skip8::encode_command(scmd::STOP_MEASUREMENTS, &[]).to_vec()
        };
        self.push(Step::Stop, bytes);
        self.pump();
    }

    pub fn take_output(&mut self) -> Option<Vec<u8>> {
        self.output.pop_front()
    }

    pub fn tick(&mut self, now_ms: f64) -> Vec<Event> {
        self.now = now_ms;
        match &self.in_flight {
            Some(f) if now_ms - f.since > TIMEOUT_MS => {
                let step = f.step;
                self.in_flight = None;
                self.queue.clear();
                self.opening = false;
                vec![Event::Error {
                    message: format!("Gerät antwortet nicht ({step:?})"),
                }]
            }
            _ => Vec::new(),
        }
    }

    pub fn receive(&mut self, data: &[u8]) -> Vec<Event> {
        let mut events = Vec::new();
        match self.transport {
            Transport::GdxUsb | Transport::GdxBle => {
                let chunk = if self.transport == Transport::GdxUsb {
                    match data.split_first() {
                        Some((&len, rest)) => &rest[..(len as usize).min(rest.len())],
                        None => return events,
                    }
                } else {
                    data
                };
                for packet in self.reassembler.push(chunk) {
                    match gdx::decode(&packet) {
                        Ok(GdxIn::Response {
                            command,
                            rolling_counter,
                            payload,
                        }) => {
                            let ok = self.in_flight.as_ref().is_some_and(|f| {
                                f.command == command && f.counter == rolling_counter
                            });
                            if ok {
                                let step = self.in_flight.take().unwrap().step;
                                self.on_response(step, &payload, &mut events);
                            }
                        }
                        Ok(GdxIn::Measurement(values)) => self.on_values(values, &mut events),
                        Ok(GdxIn::Ignored) => {}
                        Err(_) => {}
                    }
                }
            }
            Transport::Skip8Thermometer | Transport::Skip8Analog => match skip8::decode(data) {
                Ok(SkipIn::Measurement(raw)) => {
                    if let Some(run) = &self.run {
                        let (ch, inp) = (run.skip_channel, run.skip_input);
                        let values = raw
                            .into_iter()
                            .map(|r| {
                                let v = if self.transport == Transport::Skip8Thermometer {
                                    skip8::thermometer_celsius(r)
                                } else {
                                    skip8::analog_volts(r as f64, inp)
                                };
                                (ch, v)
                            })
                            .collect();
                        self.on_values(values, &mut events);
                    }
                }
                Ok(SkipIn::Response {
                    command,
                    error,
                    payload,
                    ..
                }) => {
                    let ok = self
                        .in_flight
                        .as_ref()
                        .is_some_and(|f| f.command == command);
                    if ok {
                        let step = self.in_flight.take().unwrap().step;
                        if error {
                            self.queue.clear();
                            events.push(Event::Error {
                                message: format!("Befehl 0x{command:02x} abgelehnt"),
                            });
                        } else {
                            self.on_response(step, &payload, &mut events);
                        }
                    }
                }
                _ => {}
            },
        }
        self.pump();
        events
    }

    // ------------------------------------------------------------ internals

    fn push(&mut self, step: Step, bytes: Vec<u8>) {
        self.queue.push_back(Request { step, bytes });
    }

    /// Send the next queued request if nothing is in flight.
    fn pump(&mut self) {
        if self.in_flight.is_some() {
            return;
        }
        let Some(req) = self.queue.pop_front() else {
            return;
        };
        if self.is_gdx() {
            self.counter = self.counter.wrapping_sub(1);
            let packet = gdx::encode_command(self.counter, &req.bytes);
            self.in_flight = Some(InFlight {
                step: req.step,
                command: req.bytes[0],
                counter: self.counter,
                since: self.now,
            });
            match self.transport {
                Transport::GdxUsb => {
                    for part in packet.chunks(gdx::HID_CHUNK) {
                        let mut report = vec![0u8; gdx::HID_CHUNK + 1];
                        report[0] = part.len() as u8;
                        report[1..1 + part.len()].copy_from_slice(part);
                        self.output.push_back(report);
                    }
                }
                _ => {
                    for part in packet.chunks(gdx::BLE_CHUNK) {
                        self.output.push_back(part.to_vec());
                    }
                }
            }
        } else {
            self.in_flight = Some(InFlight {
                step: req.step,
                command: req.bytes[0],
                counter: 0,
                since: self.now,
            });
            self.output.push_back(req.bytes);
        }
    }

    fn on_response(&mut self, step: Step, p: &[u8], events: &mut Vec<Event>) {
        let gdx = self.is_gdx();
        match step {
            Step::Init | Step::SetInput | Step::SetPeriod => {}
            Step::Status => {
                if gdx {
                    if let Ok(s) = gdx::parse_status(p) {
                        self.info.firmware = Some(s.main_firmware);
                        self.info.battery_percent = Some(s.battery_percent);
                    }
                } else {
                    self.info.firmware = skip8::parse_status_version(p).ok();
                }
            }
            Step::Info => {
                if let Ok(i) = gdx::parse_info(p) {
                    self.info.name = i.name;
                    self.info.model = Some(i.order_code).filter(|s| !s.is_empty());
                    self.info.serial = Some(i.serial).filter(|s| !s.is_empty());
                }
            }
            Step::DefaultMask => self.default_mask = gdx::parse_mask(p).unwrap_or(0),
            Step::SensorIds => {
                let mask = gdx::parse_mask(p).unwrap_or(0);
                // Sensor info requests go before anything queued later.
                for ch in mask_bits(mask)
                    .filter(|&c| c < 31)
                    .collect::<Vec<_>>()
                    .into_iter()
                    .rev()
                {
                    self.queue.push_front(Request {
                        step: Step::SensorInfo,
                        bytes: payload::get_sensor_info(ch).to_vec(),
                    });
                }
            }
            Step::SensorInfo => {
                if let Ok(Some(s)) = gdx::parse_sensor_info(p) {
                    self.channels.push(Channel {
                        number: s.number,
                        default_enabled: self.default_mask & (1 << s.number) != 0,
                        min_period: s.min_period_us as f64 / 1e6,
                        typical_period: s.typical_period_us as f64 / 1e6,
                        exclusive_with: mask_bits(s.mutual_exclusion_mask)
                            .filter(|&b| b != s.number)
                            .collect(),
                        range: (s.min_value.is_finite()
                            && s.max_value.is_finite()
                            && s.min_value < s.max_value)
                            .then_some((s.min_value, s.max_value)),
                        uncertainty: (s.uncertainty.is_finite() && s.uncertainty > 0.0)
                            .then_some(s.uncertainty),
                        name: s.description,
                        unit: s.unit,
                    });
                }
            }
            Step::Start => {
                if gdx && gdx::parse_ack(p).is_err() {
                    events.push(Event::Error {
                        message: "Gerät hat den Start abgelehnt".into(),
                    });
                    return;
                }
                if let Some((channels, period)) = self.pending_start.take() {
                    let skip_channel = channels[0];
                    let skip_input = if skip_channel == 2 {
                        input::VIN
                    } else {
                        input::VIN_LOW
                    };
                    self.run = Some(Run {
                        period,
                        next: HashMap::new(),
                        skip_channel,
                        skip_input,
                    });
                    events.push(Event::Started { channels, period });
                }
            }
            Step::Stop => {
                self.run = None;
                events.push(Event::Stopped);
            }
        }
        if self.opening && self.queue.is_empty() && self.in_flight.is_none() {
            self.opening = false;
            if self.info.name.is_empty() {
                self.info.name = default_name(self.transport).into();
            }
            events.push(Event::Opened {
                info: self.info.clone(),
                channels: self.channels.clone(),
            });
        }
    }

    fn on_values(&mut self, values: Vec<(u8, f64)>, events: &mut Vec<Event>) {
        let Some(run) = self.run.as_mut() else { return };
        let data = values
            .into_iter()
            .map(|(ch, v)| {
                let i = run.next.entry(ch).or_insert(0);
                let out = (ch, *i, *i as f64 * run.period, v);
                *i += 1;
                out
            })
            .collect();
        events.push(Event::Samples { data });
    }
}

fn default_name(t: Transport) -> &'static str {
    match t {
        Transport::GdxUsb | Transport::GdxBle => "Sensor",
        Transport::Skip8Thermometer => "USB-Thermometer",
        Transport::Skip8Analog => "USB-Analog-Interface",
    }
}

fn skip_channels(t: Transport) -> Vec<Channel> {
    let ch = |number, name: &str, unit: &str, min: f64, range: (f64, f64), excl: Vec<u8>| Channel {
        number,
        name: name.into(),
        unit: unit.into(),
        default_enabled: number == 1,
        min_period: min,
        typical_period: min.max(0.1),
        exclusive_with: excl,
        range: Some(range),
        uncertainty: None,
    };
    match t {
        Transport::Skip8Thermometer => {
            vec![ch(
                1,
                "Temperatur",
                "°C",
                skip8::MIN_PERIOD_THERMOMETER_S,
                (-20.0, 110.0),
                vec![],
            )]
        }
        _ => vec![
            ch(
                1,
                "Spannung 0…5 V",
                "V",
                skip8::MIN_PERIOD_ANALOG_S,
                (0.0, 5.0),
                vec![2],
            ),
            ch(
                2,
                "Spannung ±10 V",
                "V",
                skip8::MIN_PERIOD_ANALOG_S,
                (-10.0, 10.0),
                vec![1],
            ),
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skip8_session_flow() {
        let mut s = Session::new("skip8-thermometer").unwrap();
        s.open();
        let init = s.take_output().unwrap();
        assert_eq!(init[0], scmd::INIT);
        assert!(s.take_output().is_none(), "one command at a time");
        let ev = s.receive(&[0x80 | 0x18 | 2, scmd::INIT, 0, 0, 0, 0, 0, 0]);
        assert!(ev.is_empty());
        assert_eq!(s.take_output().unwrap()[0], scmd::GET_STATUS);
        let ev = s.receive(&[0x40 | 0x18 | 6, scmd::GET_STATUS, 0, 0x21, 0x01, 0, 0, 0]);
        assert!(matches!(&ev[0], Event::Opened { channels, .. } if channels.len() == 1));

        s.start(Some(1.0), vec![]).unwrap();
        assert_eq!(s.take_output().unwrap()[0], scmd::SET_MEASUREMENT_PERIOD);
        s.receive(&[
            0x40 | 0x18 | 2,
            scmd::SET_MEASUREMENT_PERIOD,
            0,
            0,
            0,
            0,
            0,
            0,
        ]);
        assert_eq!(s.take_output().unwrap()[0], scmd::START_MEASUREMENTS);
        let ev = s.receive(&[0x40 | 0x18 | 2, scmd::START_MEASUREMENTS, 0, 0, 0, 0, 0, 0]);
        assert!(matches!(&ev[0], Event::Started { .. }));
        let ev = s.receive(&[1, 0, 0x00, 0x0b, 0, 0, 0, 0]);
        match &ev[0] {
            Event::Samples { data } => assert_eq!(data[0].3, 22.0),
            e => panic!("{e:?}"),
        }
    }

    #[test]
    fn gdx_ble_chunks_commands() {
        let mut s = Session::new("gdx-ble").unwrap();
        s.open();
        // INIT is 25 bytes -> two BLE writes
        assert_eq!(s.take_output().unwrap().len(), 20);
        assert_eq!(s.take_output().unwrap().len(), 5);
        assert!(s.take_output().is_none());
    }
}
