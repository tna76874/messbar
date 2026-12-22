//! Devices whose bytes are moved by the host application, not by this crate.
//!
//! Used where the operating system only grants device access to the app
//! itself, e.g. Android (UsbManager, BluetoothGatt): the app finds devices,
//! obtains permission, and then
//!
//! 1. calls [`ExternalDriver::attach`] with a handle of its choice,
//! 2. pushes every received USB report / BLE notification into
//!    [`ExternalDriver::deliver`],
//! 3. performs the writes requested through [`HostBridge::write`].
//!
//! Protocol logic (handshake, channels, decoding) is the same as for the
//! native transports.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use messbar_core::{Device, DeviceDescriptor, Driver, Error, Result, TransportKind};
use messbar_proto::{escbus, gdx, skip8};
use tokio::sync::mpsc;

use crate::link::{OpenLink, PacketLink, INCOMING_CAPACITY};
use crate::skip8::{Kind, Skip8Device};

pub const DRIVER_ID: &str = "ext";

/// Implemented by the host application.
pub trait HostBridge: Send + Sync {
    /// Open the connection behind `handle` (claim interface, connect GATT …).
    fn open(&self, handle: u64) -> Result<()>;
    /// Send one transport unit (USB report without report id / BLE write).
    fn write(&self, handle: u64, data: &[u8]) -> Result<()>;
    fn close(&self, handle: u64);
    /// Look for devices for up to `timeout` and attach them (e.g. BLE scan).
    /// Called from a blocking thread when a front-end scans.
    fn scan(&self, _timeout: Duration) {}
}

/// Which protocol runs over an attached device and how its bytes are framed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    /// Framed protocol over USB HID reports (`[len, data…]`, 64 bytes).
    GdxUsb,
    /// Framed protocol over BLE (raw chunks of 20 bytes).
    GdxBle,
    /// 8-byte protocol, USB thermometer.
    Skip8Thermometer,
    /// 8-byte protocol, analog interface.
    Skip8Analog,
    /// 8-byte protocol, motion detector.
    Skip8Motion,
    /// Cascadable modules, USB reports of the given size.
    EscBus { report_len: usize },
}

impl Protocol {
    /// Pick the protocol from USB ids, if supported.
    pub fn from_usb(vendor_id: u16, product_id: u16) -> Option<Self> {
        if vendor_id == escbus::USB_VID {
            return escbus::report_len(product_id).map(|report_len| Self::EscBus { report_len });
        }
        if vendor_id != gdx::USB_VID {
            return None;
        }
        match product_id {
            gdx::USB_PID => Some(Self::GdxUsb),
            skip8::USB_PID_THERMOMETER => Some(Self::Skip8Thermometer),
            skip8::USB_PID_ANALOG | skip8::USB_PID_CHROMATOGRAPH => Some(Self::Skip8Analog),
            skip8::USB_PID_MOTION => Some(Self::Skip8Motion),
            _ => None,
        }
    }

    fn transport(self) -> TransportKind {
        match self {
            Protocol::GdxBle => TransportKind::Bluetooth,
            _ => TransportKind::Usb,
        }
    }
}

#[derive(Debug, Clone)]
struct Attached {
    protocol: Protocol,
    name: String,
}

pub struct ExternalDriver {
    bridge: Arc<dyn HostBridge>,
    attached: Mutex<HashMap<u64, Attached>>,
    inboxes: Arc<Mutex<HashMap<u64, mpsc::Sender<Vec<u8>>>>>,
}

impl ExternalDriver {
    pub fn new(bridge: Arc<dyn HostBridge>) -> Self {
        Self {
            bridge,
            attached: Mutex::default(),
            inboxes: Arc::default(),
        }
    }

    pub fn attach(&self, handle: u64, protocol: Protocol, name: impl Into<String>) {
        self.attached.lock().unwrap().insert(
            handle,
            Attached {
                protocol,
                name: name.into(),
            },
        );
    }

    pub fn detach(&self, handle: u64) {
        self.attached.lock().unwrap().remove(&handle);
        // Dropping the sender ends the device's reader task.
        self.inboxes.lock().unwrap().remove(&handle);
    }

    /// Bytes received from the device (one USB report or BLE notification).
    pub fn deliver(&self, handle: u64, data: &[u8]) {
        let Some(protocol) = self
            .attached
            .lock()
            .unwrap()
            .get(&handle)
            .map(|a| a.protocol)
        else {
            return;
        };
        let chunk = match protocol {
            Protocol::GdxUsb => {
                let Some((&len, rest)) = data.split_first() else {
                    return;
                };
                rest[..(len as usize).min(rest.len())].to_vec()
            }
            _ => data.to_vec(),
        };
        if let Some(tx) = self.inboxes.lock().unwrap().get(&handle) {
            if tx.try_send(chunk).is_err() {
                tracing::warn!("Empfangspuffer voll, Daten verworfen");
            }
        }
    }
}

struct ExternalLink {
    bridge: Arc<dyn HostBridge>,
    handle: u64,
    protocol: Protocol,
    inboxes: Arc<Mutex<HashMap<u64, mpsc::Sender<Vec<u8>>>>>,
}

#[async_trait]
impl PacketLink for ExternalLink {
    async fn send(&self, packet: &[u8]) -> Result<()> {
        match self.protocol {
            Protocol::GdxUsb => {
                for part in packet.chunks(gdx::HID_CHUNK) {
                    let mut report = vec![0u8; gdx::HID_CHUNK + 1];
                    report[0] = part.len() as u8;
                    report[1..1 + part.len()].copy_from_slice(part);
                    self.bridge.write(self.handle, &report)?;
                }
            }
            Protocol::GdxBle => {
                for part in packet.chunks(gdx::BLE_CHUNK) {
                    self.bridge.write(self.handle, part)?;
                }
            }
            Protocol::Skip8Thermometer
            | Protocol::Skip8Analog
            | Protocol::Skip8Motion
            | Protocol::EscBus { .. } => {
                self.bridge.write(self.handle, packet)?;
            }
        }
        Ok(())
    }

    async fn close(&self) -> Result<()> {
        self.inboxes.lock().unwrap().remove(&self.handle);
        self.bridge.close(self.handle);
        Ok(())
    }
}

#[async_trait]
impl Driver for ExternalDriver {
    fn id(&self) -> &'static str {
        DRIVER_ID
    }

    fn description(&self) -> &'static str {
        "Vom Betriebssystem bereitgestellte Geräte"
    }

    async fn scan(&self, timeout: Duration) -> Result<Vec<DeviceDescriptor>> {
        let bridge = Arc::clone(&self.bridge);
        let _ = tokio::task::spawn_blocking(move || bridge.scan(timeout)).await;
        let mut list: Vec<_> = self
            .attached
            .lock()
            .unwrap()
            .iter()
            .map(|(h, a)| DeviceDescriptor {
                id: format!("{DRIVER_ID}:{h}"),
                driver: DRIVER_ID,
                name: a.name.clone(),
                transport: a.protocol.transport(),
                rssi: None,
            })
            .collect();
        list.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(list)
    }

    async fn open(&self, d: &DeviceDescriptor) -> Result<Box<dyn Device>> {
        let handle: u64 = d
            .address()
            .parse()
            .map_err(|_| Error::NotFound(d.id.clone()))?;
        let protocol = self
            .attached
            .lock()
            .unwrap()
            .get(&handle)
            .map(|a| a.protocol)
            .ok_or_else(|| Error::NotFound(d.id.clone()))?;

        let (tx, rx) = mpsc::channel(INCOMING_CAPACITY);
        self.inboxes.lock().unwrap().insert(handle, tx);
        let bridge = Arc::clone(&self.bridge);
        let opened = tokio::task::spawn_blocking(move || bridge.open(handle))
            .await
            .map_err(|e| Error::Transport(e.to_string()))
            .and_then(|r| r);
        if let Err(e) = opened {
            self.inboxes.lock().unwrap().remove(&handle);
            return Err(e);
        }
        let opened = OpenLink {
            link: Arc::new(ExternalLink {
                bridge: Arc::clone(&self.bridge),
                handle,
                protocol,
                inboxes: Arc::clone(&self.inboxes),
            }),
            incoming: rx,
        };
        let dev: Box<dyn Device> = match protocol {
            Protocol::GdxUsb | Protocol::GdxBle => {
                Box::new(crate::gdx::GdxDevice::open(d.clone(), opened).await?)
            }
            Protocol::EscBus { report_len } => Box::new(
                crate::escbus::EscBusDevice::open(d.clone(), Some(report_len), opened).await?,
            ),
            Protocol::Skip8Thermometer | Protocol::Skip8Analog | Protocol::Skip8Motion => {
                let kind = match protocol {
                    Protocol::Skip8Thermometer => Kind::Thermometer,
                    Protocol::Skip8Motion => Kind::Motion,
                    _ => Kind::Analog,
                };
                Box::new(Skip8Device::open(d.clone(), kind, opened).await?)
            }
        };
        Ok(dev)
    }
}
