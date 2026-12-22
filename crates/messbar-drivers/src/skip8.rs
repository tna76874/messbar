//! Device logic for the 8-byte packet protocol ([`messbar_proto::skip8`]):
//! older USB thermometer, single-channel analog interface and ultrasonic
//! motion detector.
//!
//! The analog interface identifies the plugged-in sensor when opened and uses
//! the calibration stored in the sensor's memory (or the built-in table for
//! sensors identified by a resistor). The bare voltages remain available.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use messbar_core::{
    AcquisitionConfig, ChannelInfo, Device, DeviceDescriptor, DeviceInfo, Error, Result, Sample,
    SampleStream, SAMPLE_CHANNEL_CAPACITY,
};
use messbar_proto::sensor::{self, channel, Analog, FactoryCalibration, SensorRecord};
use messbar_proto::skip8::{self, cmd, Assembler, Incoming};
use tokio::sync::{mpsc, oneshot};

use crate::link::{OpenLink, PacketLink};

const COMMAND_TIMEOUT: Duration = Duration::from_secs(2);
/// The analog interface needs up to 6 s after being plugged in.
const POWER_UP_RETRIES: u32 = 15;
const POWER_UP_WAIT: Duration = Duration::from_millis(400);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Thermometer,
    Analog,
    Motion,
}

impl Kind {
    fn tick_s(self) -> f64 {
        match self {
            Kind::Thermometer => skip8::TICK_THERMOMETER_S,
            Kind::Analog => skip8::TICK_ANALOG_S,
            Kind::Motion => skip8::TICK_MOTION_S,
        }
    }
}

enum Conversion {
    Celsius,
    Metres,
    Analog(Analog, u8),
}

impl Conversion {
    fn apply(&self, packet: &[u8], raw: Vec<i16>) -> Vec<f64> {
        match self {
            Conversion::Celsius => raw.into_iter().map(skip8::thermometer_celsius).collect(),
            Conversion::Metres => skip8::decode_motion(packet).into_iter().collect(),
            Conversion::Analog(a, channel) => {
                raw.into_iter().map(|r| a.convert(*channel, r)).collect()
            }
        }
    }
}

struct Sink {
    tx: mpsc::Sender<Sample>,
    channel: u8,
    period_s: f64,
    index: u64,
    conversion: Conversion,
}

/// Payload, or the status code of a rejected command.
type Answer = std::result::Result<Vec<u8>, u8>;
/// A command waiting for its reply: command byte and where to send the answer.
type Pending = Option<(u8, oneshot::Sender<Answer>)>;

#[derive(Default)]
struct Shared {
    pending: Mutex<Pending>,
    sink: Mutex<Option<Sink>>,
}

pub struct Skip8Device {
    descriptor: DeviceDescriptor,
    info: DeviceInfo,
    channels: Vec<ChannelInfo>,
    kind: Kind,
    analog: Analog,
    /// Identification number of the sensor the channels were built for.
    sensor_id: Option<u32>,
    link: Arc<dyn PacketLink>,
    shared: Arc<Shared>,
    lock: tokio::sync::Mutex<()>,
    reader: tokio::task::JoinHandle<()>,
    collecting: bool,
}

async fn reader(mut incoming: mpsc::Receiver<Vec<u8>>, shared: Arc<Shared>) {
    let mut assembler = Assembler::default();
    while let Some(packet) = incoming.recv().await {
        match skip8::decode(&packet) {
            Ok(Incoming::Measurement(raw)) => {
                if let Some(s) = shared.sink.lock().unwrap().as_mut() {
                    for value in s.conversion.apply(&packet, raw) {
                        let sample = Sample {
                            channel: s.channel,
                            index: s.index,
                            time: s.index as f64 * s.period_s,
                            value,
                        };
                        s.index += 1;
                        let _ = s.tx.try_send(sample);
                    }
                }
            }
            Ok(other) => {
                if let Some(r) = assembler.push(other) {
                    let mut pending = shared.pending.lock().unwrap();
                    if pending.as_ref().is_some_and(|(c, _)| *c == r.command) {
                        let (_, reply) = pending.take().unwrap();
                        let _ = reply.send(r.result);
                    }
                }
            }
            Err(e) => tracing::debug!("Paket verworfen: {e}"),
        }
    }
    shared.sink.lock().unwrap().take();
    shared.pending.lock().unwrap().take();
}

fn channels(kind: Kind, analog: &Analog) -> Vec<ChannelInfo> {
    let base = |number, name: &str, unit: &str, min: f64, range| ChannelInfo {
        number,
        name: name.into(),
        unit: unit.into(),
        default_enabled: number == 1,
        min_period: Duration::from_secs_f64(min),
        typical_period: Duration::from_secs_f64(min.max(0.1)),
        exclusive_with: vec![],
        range: Some(range),
        uncertainty: None,
    };
    match kind {
        Kind::Thermometer => vec![base(
            1,
            "Temperatur",
            "°C",
            skip8::MIN_PERIOD_THERMOMETER_S,
            (-20.0, 110.0),
        )],
        Kind::Motion => vec![base(
            1,
            "Abstand",
            "m",
            skip8::MIN_PERIOD_MOTION_S,
            (0.0, 6.0),
        )],
        Kind::Analog => {
            let mut low = base(
                channel::LOW,
                "Spannung 0…5 V",
                "V",
                skip8::MIN_PERIOD_ANALOG_S,
                (0.0, 5.0),
            );
            let mut high = base(
                channel::HIGH,
                "Spannung ±10 V",
                "V",
                skip8::MIN_PERIOD_ANALOG_S,
                (-10.0, 10.0),
            );
            low.exclusive_with = vec![channel::HIGH, channel::SENSOR];
            high.exclusive_with = vec![channel::LOW, channel::SENSOR];
            let Some(s) = &analog.sensor else {
                return vec![low, high];
            };
            low.default_enabled = false;
            let seconds = |v: f64, fallback: f64| {
                let v = if v.is_finite() && v > 0.0 && v < 3600.0 {
                    v
                } else {
                    fallback
                };
                Duration::from_secs_f64(v.max(skip8::MIN_PERIOD_ANALOG_S))
            };
            let min_period = seconds(s.min_period_s, skip8::MIN_PERIOD_ANALOG_S);
            let sensor = ChannelInfo {
                number: channel::SENSOR,
                name: s.name.clone(),
                unit: s.calibration.unit.clone(),
                default_enabled: true,
                min_period,
                typical_period: seconds(s.typical_period_s, 0.1).max(min_period),
                exclusive_with: vec![channel::LOW, channel::HIGH],
                range: s.range,
                uncertainty: None,
            };
            vec![sensor, low, high]
        }
    }
}

impl Skip8Device {
    pub async fn open(descriptor: DeviceDescriptor, kind: Kind, opened: OpenLink) -> Result<Self> {
        let opened = crate::trace::wrap(&descriptor, opened);
        let shared = Arc::new(Shared::default());
        let reader = tokio::spawn(reader(opened.incoming, Arc::clone(&shared)));
        let mut dev = Self {
            info: DeviceInfo {
                name: descriptor.name.clone(),
                ..Default::default()
            },
            descriptor,
            channels: Vec::new(),
            kind,
            analog: Analog::default(),
            sensor_id: None,
            link: opened.link,
            shared,
            lock: tokio::sync::Mutex::new(()),
            reader,
            collecting: false,
        };
        let init = async {
            dev.init().await?;
            if let Ok(p) = dev.command(cmd::GET_STATUS, &[]).await {
                dev.info.firmware = skip8::parse_status_version(&p).ok();
            }
            if kind == Kind::Analog {
                dev.identify().await;
            }
            Ok::<_, Error>(())
        };
        if let Err(e) = init.await {
            let _ = dev.link.close().await;
            dev.reader.abort();
            return Err(e);
        }
        dev.channels = channels(kind, &dev.analog);
        Ok(dev)
    }

    async fn init(&self) -> Result<()> {
        if self.kind != Kind::Analog {
            return self.command(cmd::INIT, &[]).await.map(|_| ());
        }
        // Parameter 1: answer with an error while still powering up (older
        // firmware ignores it).
        for _ in 0..POWER_UP_RETRIES {
            match self.request(cmd::INIT, &[1]).await? {
                Err(status) if skip8::STATUS_POWERING_UP.contains(&status) => {
                    tokio::time::sleep(POWER_UP_WAIT).await
                }
                answer => return accept(cmd::INIT, answer).map(|_| ()),
            }
        }
        Err(Error::Timeout(
            POWER_UP_WAIT * POWER_UP_RETRIES,
            "Interface startet noch".into(),
        ))
    }

    async fn read_sensor_id(&self) -> Result<u32> {
        let p = self.command(cmd::GET_SENSOR_ID, &[]).await?;
        skip8::parse_sensor_id(&p).map_err(|e| Error::Protocol(e.to_string()))
    }

    /// Factory calibration and plugged-in sensor. Anything missing or
    /// unreadable only means that bare voltages are offered.
    async fn identify(&mut self) {
        let len = FactoryCalibration::LEN as u8;
        if let Ok(p) = self.command(cmd::READ_LOCAL_NV_MEM, &[0, len]).await {
            self.analog.factory = FactoryCalibration::parse(&p);
        }
        let id = match self.read_sensor_id().await {
            Ok(id) => id,
            Err(e) => {
                tracing::info!("Sensorerkennung nicht möglich: {e}");
                return;
            }
        };
        self.sensor_id = Some(id);
        self.analog.sensor = if id < sensor::FIRST_WITH_MEMORY {
            sensor::builtin(id)
        } else {
            let len = sensor::RECORD_LEN as u8;
            match self.command(cmd::READ_REMOTE_NV_MEM, &[0, len]).await {
                Ok(p) => SensorRecord::parse(&p)
                    .map_err(|e| tracing::warn!("Sensorspeicher: {e}"))
                    .ok(),
                Err(e) => {
                    tracing::warn!("Sensorspeicher nicht lesbar: {e}");
                    None
                }
            }
        }
        .filter(SensorRecord::is_supported);
    }

    async fn command(&self, command: u8, params: &[u8]) -> Result<Vec<u8>> {
        accept(command, self.request(command, params).await?)
    }

    async fn request(&self, command: u8, params: &[u8]) -> Result<Answer> {
        let _guard = self.lock.lock().await;
        let (reply, rx) = oneshot::channel();
        *self.shared.pending.lock().unwrap() = Some((command, reply));
        self.link
            .send(&skip8::encode_command(command, params))
            .await?;
        self.await_reply(command, rx).await
    }

    async fn send_raw(&self, packet: [u8; skip8::PACKET_LEN]) -> Result<Vec<u8>> {
        let _guard = self.lock.lock().await;
        let (reply, rx) = oneshot::channel();
        *self.shared.pending.lock().unwrap() = Some((packet[0], reply));
        self.link.send(&packet).await?;
        accept(packet[0], self.await_reply(packet[0], rx).await?)
    }

    async fn await_reply(&self, command: u8, rx: oneshot::Receiver<Answer>) -> Result<Answer> {
        match tokio::time::timeout(COMMAND_TIMEOUT, rx).await {
            Ok(Ok(r)) => Ok(r),
            Ok(Err(_)) => Err(Error::Closed),
            Err(_) => {
                self.shared.pending.lock().unwrap().take();
                Err(Error::Timeout(
                    COMMAND_TIMEOUT,
                    format!("Befehl 0x{command:02x}"),
                ))
            }
        }
    }
}

fn accept(command: u8, answer: Answer) -> Result<Vec<u8>> {
    answer.map_err(|status| {
        Error::Protocol(format!(
            "Befehl 0x{command:02x} abgelehnt (Status 0x{status:02x})"
        ))
    })
}

#[async_trait]
impl Device for Skip8Device {
    fn descriptor(&self) -> &DeviceDescriptor {
        &self.descriptor
    }

    fn info(&self) -> &DeviceInfo {
        &self.info
    }

    fn channels(&self) -> &[ChannelInfo] {
        &self.channels
    }

    async fn start(&mut self, config: &AcquisitionConfig) -> Result<SampleStream> {
        if self.collecting {
            self.stop().await?;
        }
        let channels = self.resolve_channels(config)?;
        if channels.len() != 1 {
            return Err(Error::Config(
                "dieses Interface misst nur einen Kanal".into(),
            ));
        }
        let selected = channels[0];
        let period = self.resolve_period(config, &channels);
        let conversion = match self.kind {
            Kind::Thermometer => Conversion::Celsius,
            Kind::Motion => Conversion::Metres,
            Kind::Analog => Conversion::Analog(self.analog.clone(), selected),
        };
        if self.kind == Kind::Analog {
            // Never apply one sensor's calibration to another one.
            if selected == channel::SENSOR && Some(self.read_sensor_id().await?) != self.sensor_id {
                return Err(Error::Config(
                    "der Sensor wurde gewechselt – bitte das Gerät trennen und neu verbinden"
                        .into(),
                ));
            }
            let input = self.analog.input(selected);
            self.command(cmd::SET_ANALOG_INPUT_CHANNEL, &[input])
                .await?;
        }
        let ticks_packet = skip8::set_period(period.as_secs_f64(), self.kind.tick_s());
        let ticks = u32::from_le_bytes(ticks_packet[1..5].try_into().unwrap());
        self.send_raw(ticks_packet).await?;

        let (tx, rx) = mpsc::channel(SAMPLE_CHANNEL_CAPACITY);
        *self.shared.sink.lock().unwrap() = Some(Sink {
            tx,
            channel: selected,
            period_s: ticks as f64 * self.kind.tick_s(),
            index: 0,
            conversion,
        });
        if let Err(e) = self.command(cmd::START_MEASUREMENTS, &[]).await {
            self.shared.sink.lock().unwrap().take();
            return Err(e);
        }
        self.collecting = true;
        Ok(rx)
    }

    async fn stop(&mut self) -> Result<()> {
        let r = if self.collecting {
            self.command(cmd::STOP_MEASUREMENTS, &[]).await.map(|_| ())
        } else {
            Ok(())
        };
        self.collecting = false;
        self.shared.sink.lock().unwrap().take();
        r
    }

    async fn close(&mut self) -> Result<()> {
        let _ = self.stop().await;
        let r = self.link.close().await;
        self.reader.abort();
        r
    }
}

// ------------------------------------------------------------------ driver

#[cfg(feature = "usb")]
pub use usb::Skip8UsbDriver;

#[cfg(feature = "usb")]
mod usb {
    use super::*;
    use crate::hid::{self, Framing};
    use messbar_core::{Driver, TransportKind};
    use messbar_proto::catalog;

    pub const DRIVER_ID: &str = "skip8-usb";

    #[derive(Debug, Default)]
    pub struct Skip8UsbDriver;

    fn kind(pid: u16) -> Option<Kind> {
        match pid {
            skip8::USB_PID_THERMOMETER => Some(Kind::Thermometer),
            skip8::USB_PID_ANALOG | skip8::USB_PID_CHROMATOGRAPH => Some(Kind::Analog),
            skip8::USB_PID_MOTION => Some(Kind::Motion),
            _ => None,
        }
    }

    #[async_trait]
    impl Driver for Skip8UsbDriver {
        fn id(&self) -> &'static str {
            DRIVER_ID
        }

        fn description(&self) -> &'static str {
            "Ältere USB-Interfaces (8-Byte-Protokoll)"
        }

        async fn scan(&self, _timeout: Duration) -> Result<Vec<DeviceDescriptor>> {
            let found = hid::list(
                skip8::USB_VID,
                &[
                    skip8::USB_PID_THERMOMETER,
                    skip8::USB_PID_ANALOG,
                    skip8::USB_PID_MOTION,
                    skip8::USB_PID_CHROMATOGRAPH,
                ],
            )
            .await?;
            #[allow(unused_mut)]
            let mut entries: Vec<(u16, String, Option<String>)> = found
                .into_iter()
                .map(|e| (e.product_id, e.path, e.product))
                .collect();
            #[cfg(target_os = "linux")]
            for e in crate::ldusb::list() {
                if e.vendor_id == skip8::USB_VID {
                    entries.push((e.product_id, format!("ldusb:{}", e.node), e.product));
                }
            }
            Ok(entries
                .into_iter()
                .filter_map(|(product_id, path, product)| {
                    kind(product_id)?;
                    let fallback = catalog::find(skip8::USB_VID, product_id)?.name;
                    Some(DeviceDescriptor {
                        // product id in the address so `open` knows the kind
                        id: format!("{DRIVER_ID}:{product_id:04x}@{path}"),
                        driver: DRIVER_ID,
                        name: product.unwrap_or_else(|| fallback.into()),
                        transport: TransportKind::Usb,
                        rssi: None,
                    })
                })
                .collect())
        }

        async fn open(&self, d: &DeviceDescriptor) -> Result<Box<dyn Device>> {
            let (pid, path) = d
                .address()
                .split_once('@')
                .ok_or_else(|| Error::NotFound(d.id.clone()))?;
            let k = u16::from_str_radix(pid, 16)
                .ok()
                .and_then(kind)
                .ok_or_else(|| Error::Unsupported(format!("Produkt-ID {pid}")))?;
            #[cfg(target_os = "linux")]
            let link = match path.strip_prefix("ldusb:") {
                Some(node) => crate::ldusb::open(node, skip8::PACKET_LEN)?,
                None => {
                    hid::open(
                        path,
                        Framing::Fixed {
                            len: skip8::PACKET_LEN,
                        },
                    )
                    .await?
                }
            };
            #[cfg(not(target_os = "linux"))]
            let link = hid::open(
                path,
                Framing::Fixed {
                    len: skip8::PACKET_LEN,
                },
            )
            .await?;
            Ok(Box::new(Skip8Device::open(d.clone(), k, link).await?))
        }
    }
}

#[cfg(test)]
mod tests {
    //! The device logic against a simulated interface on an in-memory link.

    use super::*;
    use async_trait::async_trait;
    use messbar_core::TransportKind;
    use messbar_proto::skip8::input;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    /// Behaviour of the simulated interface.
    #[derive(Default)]
    struct Script {
        /// Commands answered with the error bit set.
        reject: Vec<u8>,
        /// Commands never answered.
        silent: Vec<u8>,
        /// Raw values sent after `START_MEASUREMENTS`, up to three per packet.
        values: Vec<i16>,
        /// 32-bit values of the motion detector, one per packet.
        distances: Vec<i32>,
        /// Identification number of the plugged-in sensor.
        sensor_id: AtomicU32,
        sensor_memory: Vec<u8>,
        factory: Vec<u8>,
        /// `INIT` is rejected this often with "powering up".
        powering_up: AtomicU32,
    }

    struct FakeInterface {
        to_host: mpsc::Sender<Vec<u8>>,
        script: Script,
        received: Mutex<Vec<[u8; skip8::PACKET_LEN]>>,
        closed: AtomicBool,
    }

    /// Response packet: kind, first+last packet, byte count incl. command id.
    fn reply(kind: u8, command: u8, error: bool, payload: &[u8]) -> Vec<u8> {
        let mut p = vec![0u8; skip8::PACKET_LEN];
        p[0] = kind | 0x10 | 0x08 | (1 + payload.len()) as u8 | if error { 0x20 } else { 0 };
        p[1] = command;
        p[2..2 + payload.len()].copy_from_slice(payload);
        p
    }

    /// Memory contents, split into as many packets as needed.
    fn memory(command: u8, data: &[u8]) -> Vec<Vec<u8>> {
        let mut bytes = vec![command];
        bytes.extend_from_slice(data);
        let n = bytes.chunks(7).count();
        bytes
            .chunks(7)
            .enumerate()
            .map(|(i, c)| {
                let mut p = vec![0u8; skip8::PACKET_LEN];
                p[0] = 0x40 | c.len() as u8;
                p[0] |= if i == 0 { 0x08 } else { 0 };
                p[0] |= if i + 1 == n { 0x10 } else { 0 };
                p[1..1 + c.len()].copy_from_slice(c);
                p
            })
            .collect()
    }

    #[async_trait]
    impl PacketLink for FakeInterface {
        async fn send(&self, packet: &[u8]) -> Result<()> {
            let p: [u8; skip8::PACKET_LEN] = packet.try_into().expect("8-byte command");
            self.received.lock().unwrap().push(p);
            let c = p[0];
            if self.script.silent.contains(&c) {
                return Ok(());
            }
            let error = self.script.reject.contains(&c);
            let stored = match c {
                cmd::READ_REMOTE_NV_MEM => &self.script.sensor_memory,
                cmd::READ_LOCAL_NV_MEM => &self.script.factory,
                _ => &Vec::new(),
            };
            if !stored.is_empty() {
                assert_eq!(p[1..3], [0, stored.len() as u8]);
                for m in memory(c, stored) {
                    self.to_host.send(m).await.unwrap();
                }
                return Ok(());
            }
            if c == cmd::INIT && self.script.powering_up.load(Ordering::SeqCst) > 0 {
                self.script.powering_up.fetch_sub(1, Ordering::SeqCst);
                self.to_host
                    .send(reply(0x80, c, true, &[0x40]))
                    .await
                    .unwrap();
                return Ok(());
            }
            let r = match c {
                cmd::INIT => reply(0x80, c, error, &[]),
                // Firmware 1.21, BCD.
                cmd::GET_STATUS => reply(0x40, c, error, &[0, 0x21, 0x01, 0]),
                cmd::GET_SENSOR_ID if !error => {
                    let id = self.script.sensor_id.load(Ordering::SeqCst);
                    reply(0x40, c, false, &id.to_le_bytes())
                }
                _ => reply(0x40, c, error, &[if error { 0x31 } else { 0 }]),
            };
            self.to_host.send(r).await.unwrap();
            if c == cmd::START_MEASUREMENTS && !error {
                for (i, values) in self.script.values.chunks(3).enumerate() {
                    let mut m = vec![values.len() as u8, i as u8, 0, 0, 0, 0, 0, 0];
                    for (j, v) in values.iter().enumerate() {
                        m[2 + 2 * j..4 + 2 * j].copy_from_slice(&v.to_le_bytes());
                    }
                    self.to_host.send(m).await.unwrap();
                }
                for (i, v) in self.script.distances.iter().enumerate() {
                    let mut m = vec![1, i as u8, 0, 0, 0, 0, 0, 0];
                    m[2..6].copy_from_slice(&v.to_le_bytes());
                    self.to_host.send(m).await.unwrap();
                }
            }
            Ok(())
        }

        async fn close(&self) -> Result<()> {
            self.closed.store(true, Ordering::SeqCst);
            Ok(())
        }
    }

    impl FakeInterface {
        fn commands(&self) -> Vec<u8> {
            self.received.lock().unwrap().iter().map(|p| p[0]).collect()
        }
        fn packet(&self, command: u8) -> [u8; skip8::PACKET_LEN] {
            *self
                .received
                .lock()
                .unwrap()
                .iter()
                .find(|p| p[0] == command)
                .unwrap_or_else(|| panic!("Befehl 0x{command:02x} nicht gesendet"))
        }
    }

    async fn open(kind: Kind, script: Script) -> (Result<Skip8Device>, Arc<FakeInterface>) {
        let (tx, rx) = mpsc::channel(64);
        let fake = Arc::new(FakeInterface {
            to_host: tx,
            script,
            received: Mutex::default(),
            closed: AtomicBool::new(false),
        });
        let descriptor = DeviceDescriptor {
            id: "test:1".into(),
            driver: "test",
            name: "Testinterface".into(),
            transport: TransportKind::Usb,
            rssi: None,
        };
        let link: Arc<dyn PacketLink> = fake.clone();
        let dev = Skip8Device::open(descriptor, kind, OpenLink { link, incoming: rx }).await;
        (dev, fake)
    }

    fn config(period_s: f64, channels: &[u8]) -> AcquisitionConfig {
        AcquisitionConfig {
            period: Some(Duration::from_secs_f64(period_s)),
            channels: channels.to_vec(),
        }
    }

    async fn collect(rx: &mut SampleStream, n: usize) -> Vec<Sample> {
        let mut out = Vec::new();
        for _ in 0..n {
            out.push(rx.recv().await.expect("Messwert erwartet"));
        }
        out
    }

    #[tokio::test]
    async fn analog_low_range_measurement() {
        let script = Script {
            values: vec![0, 16384, -32768, 0],
            ..Default::default()
        };
        let (dev, fake) = open(Kind::Analog, script).await;
        let mut dev = dev.unwrap();
        let opening = [
            cmd::INIT,
            cmd::GET_STATUS,
            cmd::READ_LOCAL_NV_MEM,
            cmd::GET_SENSOR_ID,
        ];
        assert_eq!(fake.commands(), opening);
        assert_eq!(dev.info().firmware.as_deref(), Some("1.21"));
        assert_eq!(dev.info().name, "Testinterface");

        // Default channel: 0–5 V input.
        let mut rx = dev.start(&config(0.1, &[])).await.unwrap();
        assert_eq!(
            fake.commands()[opening.len()..],
            [
                cmd::SET_ANALOG_INPUT_CHANNEL,
                cmd::SET_MEASUREMENT_PERIOD,
                cmd::START_MEASUREMENTS
            ]
        );
        assert_eq!(
            fake.packet(cmd::SET_ANALOG_INPUT_CHANNEL)[1],
            input::VIN_LOW
        );
        // 100 ms = 100 ticks of 1 ms, little-endian.
        assert_eq!(
            fake.packet(cmd::SET_MEASUREMENT_PERIOD),
            [cmd::SET_MEASUREMENT_PERIOD, 100, 0, 0, 0, 0, 0, 0]
        );

        // Two packets (3 + 1 values) become four consecutive samples.
        let s = collect(&mut rx, 4).await;
        let values: Vec<f64> = s.iter().map(|s| s.value).collect();
        assert_eq!(values, [2.5, 3.75, 0.0, 2.5]);
        for (i, s) in s.iter().enumerate() {
            assert_eq!((s.channel, s.index), (1, i as u64));
            assert!((s.time - i as f64 * 0.1).abs() < 1e-12, "{s:?}");
        }

        dev.stop().await.unwrap();
        assert_eq!(fake.commands().last(), Some(&cmd::STOP_MEASUREMENTS));
        assert!(rx.recv().await.is_none(), "Datenstrom endet nach Stopp");
        dev.close().await.unwrap();
        assert!(fake.closed.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn analog_high_range_uses_other_input() {
        let script = Script {
            values: vec![16384],
            ..Default::default()
        };
        let (dev, fake) = open(Kind::Analog, script).await;
        let mut dev = dev.unwrap();
        let mut rx = dev.start(&config(0.1, &[2])).await.unwrap();
        assert_eq!(fake.packet(cmd::SET_ANALOG_INPUT_CHANNEL)[1], input::VIN);
        let s = collect(&mut rx, 1).await;
        assert_eq!((s[0].channel, s[0].value), (2, 5.0));
    }

    #[tokio::test]
    async fn analog_inputs_are_exclusive() {
        let (dev, fake) = open(Kind::Analog, Script::default()).await;
        let mut dev = dev.unwrap();
        let e = dev.start(&config(0.1, &[1, 2])).await.unwrap_err();
        assert!(matches!(e, Error::Config(_)), "{e}");
        assert!(!fake.commands().contains(&cmd::START_MEASUREMENTS));
    }

    /// Sensor with memory: `y = 10 + 4·x` N, 0–5 V input.
    fn force_sensor() -> Vec<u8> {
        let mut p = vec![0u8; sensor::RECORD_LEN];
        p[1] = 25;
        p[8..13].copy_from_slice(b"Force");
        p[44..48].copy_from_slice(&0.001f32.to_le_bytes());
        p[48..52].copy_from_slice(&0.02f32.to_le_bytes());
        p[57] = 14;
        p[58] = 1;
        p[63..67].copy_from_slice(&50.0f32.to_le_bytes());
        p[70..74].copy_from_slice(&10.0f32.to_le_bytes());
        p[74..78].copy_from_slice(&4.0f32.to_le_bytes());
        p[82..85].copy_from_slice(b"(N)");
        p[127] = p[..127].iter().fold(0, |a, b| a ^ b);
        p
    }

    #[tokio::test]
    async fn sensor_memory_gives_calibrated_default_channel() {
        let script = Script {
            sensor_id: 25.into(),
            sensor_memory: force_sensor(),
            values: vec![0],
            ..Default::default()
        };
        let (dev, fake) = open(Kind::Analog, script).await;
        let mut dev = dev.unwrap();
        let c = &dev.channels()[0];
        assert_eq!((c.name.as_str(), c.unit.as_str()), ("Force", "N"));
        assert_eq!(c.min_period, Duration::from_millis(5), "Grenze des Geräts");
        let mut rx = dev.start(&config(0.1, &[])).await.unwrap();
        let s = collect(&mut rx, 1).await;
        // Mid-scale is 2.5 V.
        assert_eq!((s[0].channel, s[0].value), (channel::SENSOR, 20.0));

        // Another sensor must not be measured with this calibration …
        fake.script.sensor_id.store(30, Ordering::SeqCst);
        let e = dev.start(&config(0.1, &[])).await.unwrap_err();
        assert!(e.to_string().contains("gewechselt"), "{e}");
        // … but the bare voltage does not depend on it.
        dev.start(&config(0.1, &[channel::LOW])).await.unwrap();
    }

    #[tokio::test]
    async fn resistor_sensor_uses_builtin_table() {
        let script = Script {
            sensor_id: 11.into(), // ±30 V probe on the ±10 V input
            values: vec![16384],
            ..Default::default()
        };
        let (dev, fake) = open(Kind::Analog, script).await;
        let mut dev = dev.unwrap();
        assert!(!fake.commands().contains(&cmd::READ_REMOTE_NV_MEM));
        let mut rx = dev.start(&config(0.1, &[])).await.unwrap();
        assert_eq!(fake.packet(cmd::SET_ANALOG_INPUT_CHANNEL)[1], input::VIN);
        assert_eq!(collect(&mut rx, 1).await[0].value, 15.0);
    }

    #[tokio::test]
    async fn unreadable_sensor_falls_back_to_voltage() {
        for script in [
            Script {
                reject: vec![cmd::GET_SENSOR_ID, cmd::READ_LOCAL_NV_MEM],
                ..Default::default()
            },
            Script {
                sensor_id: 25.into(),
                sensor_memory: vec![0xff; sensor::RECORD_LEN],
                ..Default::default()
            },
        ] {
            let (dev, _) = open(Kind::Analog, script).await;
            let dev = dev.unwrap();
            let c = dev.channels();
            assert_eq!(c.len(), 2);
            assert!(c[0].default_enabled && c[0].unit == "V");
        }
    }

    #[tokio::test]
    async fn factory_calibration_is_applied() {
        let mut factory = vec![0u8; FactoryCalibration::LEN];
        factory[1] = 0x9C;
        factory[6..8].copy_from_slice(&16384i16.to_be_bytes());
        factory[8..12].copy_from_slice(&1.0f32.to_be_bytes());
        factory[12..16].copy_from_slice(&1.0f32.to_be_bytes());
        let script = Script {
            factory,
            values: vec![0],
            ..Default::default()
        };
        let (dev, _) = open(Kind::Analog, script).await;
        let mut rx = dev.unwrap().start(&config(0.1, &[])).await.unwrap();
        assert_eq!(collect(&mut rx, 1).await[0].value, 3.75);
    }

    #[tokio::test(start_paused = true)]
    async fn waits_while_the_interface_powers_up() {
        let script = Script {
            powering_up: 3.into(),
            ..Default::default()
        };
        let (dev, fake) = open(Kind::Analog, script).await;
        dev.unwrap();
        assert_eq!(
            fake.commands()[..5],
            [cmd::INIT, cmd::INIT, cmd::INIT, cmd::INIT, cmd::GET_STATUS]
        );
        let script = Script {
            powering_up: 1000.into(),
            ..Default::default()
        };
        let (dev, _) = open(Kind::Analog, script).await;
        assert!(matches!(dev.err().unwrap(), Error::Timeout(..)));
    }

    #[tokio::test]
    async fn motion_detector_measures_distance() {
        let script = Script {
            distances: vec![400_000, 1_234_567],
            ..Default::default()
        };
        let (dev, fake) = open(Kind::Motion, script).await;
        let mut dev = dev.unwrap();
        assert_eq!(dev.channels()[0].unit, "m");
        let mut rx = dev.start(&config(0.001, &[])).await.unwrap();
        // Shortest period is 20 ms.
        assert_eq!(
            fake.packet(cmd::SET_MEASUREMENT_PERIOD)[1..5],
            [20, 0, 0, 0]
        );
        let s = collect(&mut rx, 2).await;
        assert!((s[0].value - 0.4).abs() < 1e-9 && (s[1].value - 1.234567).abs() < 1e-9);
        assert_eq!(s[1].index, 1);
    }

    #[tokio::test]
    async fn thermometer_period_is_whole_ticks() {
        let script = Script {
            values: vec![0x0b00, 0x0b80],
            ..Default::default()
        };
        let (dev, fake) = open(Kind::Thermometer, script).await;
        let mut dev = dev.unwrap();
        let mut rx = dev.start(&config(0.5, &[])).await.unwrap();
        // No input selection on the thermometer.
        assert!(!fake.commands().contains(&cmd::SET_ANALOG_INPUT_CHANNEL));
        // 0.5 s / 128 µs = 3906.25 → 3906 ticks = 0x0f42.
        assert_eq!(
            fake.packet(cmd::SET_MEASUREMENT_PERIOD)[1..5],
            [0x42, 0x0f, 0, 0]
        );
        let s = collect(&mut rx, 2).await;
        assert_eq!((s[0].value, s[1].value), (22.0, 23.0));
        // Sample times follow the period the device really uses.
        assert!((s[1].time - 3906.0 * skip8::TICK_THERMOMETER_S).abs() < 1e-12);
    }

    #[tokio::test]
    async fn thermometer_enforces_minimum_period() {
        let (dev, fake) = open(Kind::Thermometer, Script::default()).await;
        let mut dev = dev.unwrap();
        dev.start(&config(0.01, &[])).await.unwrap();
        let p = fake.packet(cmd::SET_MEASUREMENT_PERIOD);
        let ticks = u32::from_le_bytes(p[1..5].try_into().unwrap());
        assert_eq!(ticks, 3906, "10 ms ist zu schnell: Mindestintervall");
    }

    #[tokio::test]
    async fn rejected_init_fails_and_closes() {
        let script = Script {
            reject: vec![cmd::INIT],
            ..Default::default()
        };
        let (dev, fake) = open(Kind::Analog, script).await;
        let e = dev.err().unwrap();
        assert!(matches!(e, Error::Protocol(_)), "{e}");
        assert!(fake.closed.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn missing_status_is_not_fatal() {
        // Firmware version is optional: a rejected GET_STATUS still opens.
        let script = Script {
            reject: vec![cmd::GET_STATUS],
            ..Default::default()
        };
        let (dev, _) = open(Kind::Analog, script).await;
        assert_eq!(dev.unwrap().info().firmware, None);
    }

    #[tokio::test]
    async fn rejected_start_reports_error() {
        let script = Script {
            reject: vec![cmd::START_MEASUREMENTS],
            values: vec![1, 2, 3],
            ..Default::default()
        };
        let (dev, _) = open(Kind::Analog, script).await;
        let mut dev = dev.unwrap();
        let e = dev.start(&config(0.1, &[])).await.unwrap_err();
        assert!(e.to_string().contains("0x18"), "{e}");
        // Not collecting: stopping sends nothing and is not an error.
        dev.stop().await.unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn silent_device_times_out() {
        let script = Script {
            silent: vec![cmd::INIT],
            ..Default::default()
        };
        let (dev, fake) = open(Kind::Analog, script).await;
        let e = dev.err().unwrap();
        assert!(matches!(e, Error::Timeout(..)), "{e}");
        assert!(fake.closed.load(Ordering::SeqCst));
    }
}
