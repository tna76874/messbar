//! Device logic for the framed protocol ([`messbar_proto::gdx`]), independent
//! of the transport. Drivers for USB HID and Bluetooth LE live at the bottom.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use messbar_core::{
    AcquisitionConfig, ChannelInfo, Device, DeviceDescriptor, DeviceInfo, Error, Result, Sample,
    SampleStream, SAMPLE_CHANNEL_CAPACITY,
};
use messbar_proto::gdx::{self, payload, Incoming, Reassembler};
use messbar_proto::{bits_mask, mask_bits};
use tokio::sync::{mpsc, oneshot};

use crate::link::{OpenLink, PacketLink};

const COMMAND_TIMEOUT: Duration = Duration::from_secs(5);

fn proto(e: messbar_proto::DecodeError) -> Error {
    Error::Protocol(e.0)
}

struct Pending {
    command: u8,
    counter: u8,
    reply: oneshot::Sender<Vec<u8>>,
}

struct Sink {
    tx: mpsc::Sender<Sample>,
    period_s: f64,
    next: HashMap<u8, u64>,
    dropped: u64,
}

impl Sink {
    fn push(&mut self, values: Vec<(u8, f64)>) {
        for (channel, value) in values {
            let index = self.next.entry(channel).or_insert(0);
            let s = Sample {
                channel,
                index: *index,
                time: *index as f64 * self.period_s,
                value,
            };
            *index += 1;
            if self.tx.try_send(s).is_err() {
                self.dropped += 1;
                if self.dropped.is_power_of_two() {
                    tracing::warn!(
                        "{} Messwerte verworfen (Empfänger zu langsam)",
                        self.dropped
                    );
                }
            }
        }
    }
}

#[derive(Default)]
struct Shared {
    pending: Mutex<Option<Pending>>,
    sink: Mutex<Option<Sink>>,
}

/// An opened device speaking the framed protocol.
pub struct GdxDevice {
    descriptor: DeviceDescriptor,
    info: DeviceInfo,
    channels: Vec<ChannelInfo>,
    link: Arc<dyn PacketLink>,
    shared: Arc<Shared>,
    /// Rolling counter; the lock also serialises commands.
    counter: tokio::sync::Mutex<u8>,
    reader: tokio::task::JoinHandle<()>,
    collecting: bool,
}

async fn reader(mut incoming: mpsc::Receiver<Vec<u8>>, shared: Arc<Shared>) {
    let mut reassembler = Reassembler::new();
    while let Some(chunk) = incoming.recv().await {
        for packet in reassembler.push(&chunk) {
            match gdx::decode(&packet) {
                Ok(Incoming::Response {
                    command,
                    rolling_counter,
                    payload,
                }) => {
                    let mut pending = shared.pending.lock().unwrap();
                    let matches = pending
                        .as_ref()
                        .is_some_and(|p| p.command == command && p.counter == rolling_counter);
                    if matches {
                        let _ = pending.take().unwrap().reply.send(payload);
                    } else {
                        tracing::debug!("unerwartete Antwort auf 0x{command:02x}");
                    }
                }
                Ok(Incoming::Measurement(values)) => {
                    if let Some(sink) = shared.sink.lock().unwrap().as_mut() {
                        sink.push(values);
                    }
                }
                Ok(Incoming::Ignored) => {}
                Err(e) => tracing::debug!("Paket verworfen: {e}"),
            }
        }
    }
    // Link closed: end a running sample stream and fail a waiting command.
    shared.sink.lock().unwrap().take();
    shared.pending.lock().unwrap().take();
}

fn channel_info(s: gdx::SensorInfo, default_mask: u32) -> ChannelInfo {
    let us = |v: u64| Duration::from_micros(v);
    ChannelInfo {
        number: s.number,
        name: s.description,
        unit: s.unit,
        default_enabled: default_mask & (1 << s.number) != 0,
        min_period: us(s.min_period_us as u64),
        typical_period: us(s.typical_period_us as u64),
        exclusive_with: mask_bits(s.mutual_exclusion_mask)
            .filter(|&b| b != s.number)
            .collect(),
        range: (s.min_value.is_finite() && s.max_value.is_finite() && s.min_value < s.max_value)
            .then_some((s.min_value, s.max_value)),
        uncertainty: (s.uncertainty.is_finite() && s.uncertainty > 0.0).then_some(s.uncertainty),
    }
}

impl GdxDevice {
    /// Perform the opening handshake on a connected link.
    pub async fn open(descriptor: DeviceDescriptor, opened: OpenLink) -> Result<Self> {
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
            link: opened.link,
            shared,
            counter: tokio::sync::Mutex::new(0xff),
            reader,
            collecting: false,
        };
        if let Err(e) = dev.handshake().await {
            let _ = dev.link.close().await;
            dev.reader.abort();
            return Err(e);
        }
        Ok(dev)
    }

    async fn handshake(&mut self) -> Result<()> {
        self.command(&payload::INIT).await?;
        let status = gdx::parse_status(&self.command(&payload::GET_STATUS).await?).ok();
        let info = gdx::parse_info(&self.command(&payload::GET_INFO).await?).map_err(proto)?;
        let default_mask =
            gdx::parse_mask(&self.command(&payload::GET_DEFAULT_SENSORS_MASK).await?)
                .map_err(proto)?;
        let available =
            gdx::parse_mask(&self.command(&payload::GET_SENSOR_IDS).await?).map_err(proto)?;

        let mut channels = Vec::new();
        for ch in mask_bits(available).filter(|&c| c < 31) {
            let resp = self.command(&payload::get_sensor_info(ch)).await?;
            if let Some(s) = gdx::parse_sensor_info(&resp).map_err(proto)? {
                channels.push(channel_info(s, default_mask));
            }
        }
        if channels.is_empty() {
            return Err(Error::Protocol("Gerät meldet keine Messkanäle".into()));
        }

        self.info = DeviceInfo {
            name: if info.name.is_empty() {
                self.descriptor.name.clone()
            } else {
                info.name
            },
            model: Some(info.order_code).filter(|s| !s.is_empty()),
            serial: Some(info.serial).filter(|s| !s.is_empty()),
            firmware: status.as_ref().map(|s| s.main_firmware.clone()),
            battery_percent: status.map(|s| s.battery_percent),
        };
        self.channels = channels;
        Ok(())
    }

    async fn command(&self, payload: &[u8]) -> Result<Vec<u8>> {
        self.command_timeout(payload, COMMAND_TIMEOUT).await
    }

    async fn command_timeout(&self, payload: &[u8], timeout: Duration) -> Result<Vec<u8>> {
        let mut counter = self.counter.lock().await;
        *counter = counter.wrapping_sub(1);
        let packet = gdx::encode_command(*counter, payload);
        let (reply, rx) = oneshot::channel();
        *self.shared.pending.lock().unwrap() = Some(Pending {
            command: payload[0],
            counter: *counter,
            reply,
        });
        self.link.send(&packet).await?;
        match tokio::time::timeout(timeout, rx).await {
            Ok(Ok(p)) => Ok(p),
            Ok(Err(_)) => Err(Error::Closed),
            Err(_) => {
                self.shared.pending.lock().unwrap().take();
                Err(Error::Timeout(
                    timeout,
                    format!("Befehl 0x{:02x}", payload[0]),
                ))
            }
        }
    }
}

#[async_trait]
impl Device for GdxDevice {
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
        let period = self
            .resolve_period(config, &channels)
            .max(Duration::from_millis(1));
        let period_us = period.as_micros().min(u32::MAX as u128) as u32;
        self.command(&payload::set_measurement_period(period_us))
            .await?;

        let (tx, rx) = mpsc::channel(SAMPLE_CHANNEL_CAPACITY);
        *self.shared.sink.lock().unwrap() = Some(Sink {
            tx,
            period_s: period_us as f64 / 1e6,
            next: HashMap::new(),
            dropped: 0,
        });
        let ack = self
            .command(&payload::start_measurements(bits_mask(&channels)))
            .await;
        if let Err(e) = ack.and_then(|p| gdx::parse_ack(&p).map_err(proto)) {
            self.shared.sink.lock().unwrap().take();
            return Err(e);
        }
        self.collecting = true;
        Ok(rx)
    }

    async fn stop(&mut self) -> Result<()> {
        let result = if self.collecting {
            self.command(&payload::STOP_MEASUREMENTS)
                .await
                .and_then(|p| gdx::parse_ack(&p).map_err(proto))
        } else {
            Ok(())
        };
        self.collecting = false;
        self.shared.sink.lock().unwrap().take();
        result
    }

    async fn close(&mut self) -> Result<()> {
        let _ = self.stop().await;
        let _ = self
            .command_timeout(&payload::DISCONNECT, Duration::from_millis(500))
            .await;
        let r = self.link.close().await;
        self.reader.abort();
        r
    }
}

// ------------------------------------------------------------------ drivers

#[cfg(feature = "usb")]
pub use usb::GdxUsbDriver;

#[cfg(feature = "usb")]
mod usb {
    use super::*;
    use crate::hid::{self, Framing};
    use messbar_core::{Driver, TransportKind};

    pub const DRIVER_ID: &str = "gdx-usb";

    /// Framed-protocol sensors connected by USB cable.
    #[derive(Debug, Default)]
    pub struct GdxUsbDriver;

    #[async_trait]
    impl Driver for GdxUsbDriver {
        fn id(&self) -> &'static str {
            DRIVER_ID
        }

        fn description(&self) -> &'static str {
            "Sensoren mit Paketprotokoll (USB)"
        }

        async fn scan(&self, _timeout: Duration) -> Result<Vec<DeviceDescriptor>> {
            Ok(hid::list(gdx::USB_VID, &[gdx::USB_PID])
                .await?
                .into_iter()
                .map(|e| DeviceDescriptor {
                    id: format!("{DRIVER_ID}:{}", e.path),
                    driver: DRIVER_ID,
                    name: e.product.unwrap_or_else(|| "Sensor (USB)".into()),
                    transport: TransportKind::Usb,
                    rssi: None,
                })
                .collect())
        }

        async fn open(&self, d: &DeviceDescriptor) -> Result<Box<dyn Device>> {
            let link = hid::open(
                d.address(),
                Framing::LengthPrefixed {
                    chunk: gdx::HID_CHUNK,
                    report_len: gdx::HID_CHUNK + 1,
                },
            )
            .await?;
            Ok(Box::new(GdxDevice::open(d.clone(), link).await?))
        }
    }
}

#[cfg(feature = "ble")]
pub use ble_driver::GdxBleDriver;

#[cfg(feature = "ble")]
mod ble_driver {
    use super::*;
    use crate::ble::Ble;
    use messbar_core::{Driver, TransportKind};

    pub const DRIVER_ID: &str = "gdx-ble";

    /// Framed-protocol sensors connected by Bluetooth LE.
    #[derive(Default)]
    pub struct GdxBleDriver {
        ble: Ble,
    }

    #[async_trait]
    impl Driver for GdxBleDriver {
        fn id(&self) -> &'static str {
            DRIVER_ID
        }

        fn description(&self) -> &'static str {
            "Sensoren mit Paketprotokoll (Bluetooth)"
        }

        async fn scan(&self, timeout: Duration) -> Result<Vec<DeviceDescriptor>> {
            Ok(self
                .ble
                .scan(gdx::BLE_NAME_PREFIX, timeout)
                .await?
                .into_iter()
                .map(|e| DeviceDescriptor {
                    id: format!("{DRIVER_ID}:{}", e.name),
                    driver: DRIVER_ID,
                    name: e.name,
                    transport: TransportKind::Bluetooth,
                    rssi: e.rssi,
                })
                .collect())
        }

        async fn open(&self, d: &DeviceDescriptor) -> Result<Box<dyn Device>> {
            let link = self
                .ble
                .open(
                    d.address(),
                    gdx::BLE_SERVICE,
                    gdx::BLE_COMMAND_CHAR,
                    gdx::BLE_RESPONSE_CHAR,
                    gdx::BLE_CHUNK,
                )
                .await?;
            Ok(Box::new(GdxDevice::open(d.clone(), link).await?))
        }
    }
}
