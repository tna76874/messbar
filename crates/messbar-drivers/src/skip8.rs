//! Device logic for the 8-byte packet protocol ([`messbar_proto::skip8`]):
//! older USB thermometer and single-channel analog interface.
//!
//! Status: raw voltage / temperature. Automatic sensor identification and
//! stored calibrations of plugged-in analog sensors are not read yet.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use messbar_core::{
    AcquisitionConfig, ChannelInfo, Device, DeviceDescriptor, DeviceInfo, Error, Result, Sample,
    SampleStream, SAMPLE_CHANNEL_CAPACITY,
};
use messbar_proto::skip8::{self, cmd, input, Incoming};
use tokio::sync::{mpsc, oneshot};

use crate::link::{OpenLink, PacketLink};

const COMMAND_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Thermometer,
    Analog,
}

impl Kind {
    fn tick_s(self) -> f64 {
        match self {
            Kind::Thermometer => skip8::TICK_THERMOMETER_S,
            Kind::Analog => skip8::TICK_ANALOG_S,
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Conversion {
    Celsius,
    Volts(u8),
}

impl Conversion {
    fn apply(self, raw: i16) -> f64 {
        match self {
            Conversion::Celsius => skip8::thermometer_celsius(raw),
            Conversion::Volts(inp) => skip8::analog_volts(raw, inp),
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

/// A command waiting for its reply: command byte and where to send the answer.
type Pending = Option<(u8, oneshot::Sender<Result<Vec<u8>>>)>;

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
    link: Arc<dyn PacketLink>,
    shared: Arc<Shared>,
    lock: tokio::sync::Mutex<()>,
    reader: tokio::task::JoinHandle<()>,
    collecting: bool,
}

async fn reader(mut incoming: mpsc::Receiver<Vec<u8>>, shared: Arc<Shared>) {
    while let Some(packet) = incoming.recv().await {
        match skip8::decode(&packet) {
            Ok(Incoming::Measurement(raw)) => {
                if let Some(s) = shared.sink.lock().unwrap().as_mut() {
                    for r in raw {
                        let sample = Sample {
                            channel: s.channel,
                            index: s.index,
                            time: s.index as f64 * s.period_s,
                            value: s.conversion.apply(r),
                        };
                        s.index += 1;
                        let _ = s.tx.try_send(sample);
                    }
                }
            }
            Ok(Incoming::Response {
                command,
                error,
                payload,
            }) => {
                let mut pending = shared.pending.lock().unwrap();
                if pending.as_ref().is_some_and(|(c, _)| *c == command) {
                    let (_, reply) = pending.take().unwrap();
                    let _ = reply.send(if error {
                        Err(Error::Protocol(format!(
                            "Befehl 0x{command:02x} abgelehnt (Status 0x{:02x})",
                            payload.first().copied().unwrap_or(0)
                        )))
                    } else {
                        Ok(payload)
                    });
                }
            }
            Ok(_) => {}
            Err(e) => tracing::debug!("Paket verworfen: {e}"),
        }
    }
    shared.sink.lock().unwrap().take();
    shared.pending.lock().unwrap().take();
}

fn channels(kind: Kind) -> Vec<ChannelInfo> {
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
        Kind::Analog => {
            let mut low = base(
                1,
                "Spannung 0…5 V",
                "V",
                skip8::MIN_PERIOD_ANALOG_S,
                (0.0, 5.0),
            );
            let mut high = base(
                2,
                "Spannung ±10 V",
                "V",
                skip8::MIN_PERIOD_ANALOG_S,
                (-10.0, 10.0),
            );
            low.exclusive_with = vec![2];
            high.exclusive_with = vec![1];
            vec![low, high]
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
            channels: channels(kind),
            kind,
            link: opened.link,
            shared,
            lock: tokio::sync::Mutex::new(()),
            reader,
            collecting: false,
        };
        let init = async {
            dev.command(cmd::INIT, &[]).await?;
            if let Ok(p) = dev.command(cmd::GET_STATUS, &[]).await {
                dev.info.firmware = skip8::parse_status_version(&p).ok();
            }
            Ok::<_, Error>(())
        };
        if let Err(e) = init.await {
            let _ = dev.link.close().await;
            dev.reader.abort();
            return Err(e);
        }
        Ok(dev)
    }

    async fn command(&self, command: u8, params: &[u8]) -> Result<Vec<u8>> {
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
        self.await_reply(packet[0], rx).await
    }

    async fn await_reply(
        &self,
        command: u8,
        rx: oneshot::Receiver<Result<Vec<u8>>>,
    ) -> Result<Vec<u8>> {
        match tokio::time::timeout(COMMAND_TIMEOUT, rx).await {
            Ok(Ok(r)) => r,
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
        let channel = channels[0];
        let period = self.resolve_period(config, &channels);
        let conversion = match (self.kind, channel) {
            (Kind::Thermometer, _) => Conversion::Celsius,
            (Kind::Analog, 2) => Conversion::Volts(input::VIN),
            (Kind::Analog, _) => Conversion::Volts(input::VIN_LOW),
        };
        if let Conversion::Volts(inp) = conversion {
            self.command(cmd::SET_ANALOG_INPUT_CHANNEL, &[inp]).await?;
        }
        let ticks_packet = skip8::set_period(period.as_secs_f64(), self.kind.tick_s());
        let ticks = u32::from_le_bytes(ticks_packet[1..5].try_into().unwrap());
        self.send_raw(ticks_packet).await?;

        let (tx, rx) = mpsc::channel(SAMPLE_CHANNEL_CAPACITY);
        *self.shared.sink.lock().unwrap() = Some(Sink {
            tx,
            channel,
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

    pub const DRIVER_ID: &str = "skip8-usb";

    #[derive(Debug, Default)]
    pub struct Skip8UsbDriver;

    fn kind(pid: u16) -> Option<Kind> {
        match pid {
            skip8::USB_PID_THERMOMETER => Some(Kind::Thermometer),
            skip8::USB_PID_ANALOG => Some(Kind::Analog),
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
                &[skip8::USB_PID_THERMOMETER, skip8::USB_PID_ANALOG],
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
                    let k = kind(product_id)?;
                    let fallback = match k {
                        Kind::Thermometer => "USB-Thermometer",
                        Kind::Analog => "USB-Analog-Interface",
                    };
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
    use std::sync::atomic::{AtomicBool, Ordering};

    /// Behaviour of the simulated interface.
    #[derive(Default)]
    struct Script {
        /// Commands answered with the error bit set.
        reject: Vec<u8>,
        /// Commands never answered.
        silent: Vec<u8>,
        /// Raw values sent after `START_MEASUREMENTS`, up to three per packet.
        values: Vec<i16>,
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
            let r = match c {
                cmd::INIT => reply(0x80, c, error, &[]),
                // Firmware 1.21, BCD.
                cmd::GET_STATUS => reply(0x40, c, error, &[0, 0x21, 0x01, 0]),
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
        assert_eq!(fake.commands(), [cmd::INIT, cmd::GET_STATUS]);
        assert_eq!(dev.info().firmware.as_deref(), Some("1.21"));
        assert_eq!(dev.info().name, "Testinterface");

        // Default channel: 0–5 V input.
        let mut rx = dev.start(&config(0.1, &[])).await.unwrap();
        assert_eq!(
            fake.commands()[2..],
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
