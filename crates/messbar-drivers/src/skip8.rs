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
