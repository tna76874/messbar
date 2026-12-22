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
use messbar_proto::{catalog, cmdlist, escbus, gdx, skip8};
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
    /// Text commands over a pair of USB bulk endpoints.
    CmdList,
    /// Cascadable modules, USB reports of the given size.
    EscBus { report_len: usize },
    /// Recognised, but cannot be read yet: only listed.
    Unsupported,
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
            cmdlist::USB_PID => Some(Self::CmdList),
            skip8::USB_PID_THERMOMETER => Some(Self::Skip8Thermometer),
            skip8::USB_PID_ANALOG | skip8::USB_PID_CHROMATOGRAPH => Some(Self::Skip8Analog),
            skip8::USB_PID_MOTION => Some(Self::Skip8Motion),
            _ => None,
        }
    }

    /// Like [`Self::from_usb`], but also recognises devices that cannot be
    /// used yet.
    pub fn recognise(vendor_id: u16, product_id: u16) -> Option<Self> {
        Self::from_usb(vendor_id, product_id)
            .or_else(|| catalog::find(vendor_id, product_id).map(|_| Self::Unsupported))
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
            | Protocol::CmdList
            | Protocol::EscBus { .. }
            | Protocol::Unsupported => {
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
        if protocol == Protocol::Unsupported {
            return Err(crate::unsupported(&d.name));
        }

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
            Protocol::Unsupported => return Err(crate::unsupported(&d.name)),
            Protocol::GdxUsb | Protocol::GdxBle => {
                Box::new(crate::gdx::GdxDevice::open(d.clone(), opened).await?)
            }
            Protocol::CmdList => {
                Box::new(crate::cmdlist::CmdListDevice::open(d.clone(), opened).await?)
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Weak;

    /// The Android app offers exactly the devices in its USB filter. Every
    /// one needs a protocol here, and the other way round.
    #[test]
    fn android_filter_matches_the_protocols() {
        let xml = include_str!("../../../android/app/src/main/res/xml/device_filter.xml");
        let number = |line: &str, key: &str| -> Option<u16> {
            let rest = line.split_once(&format!("{key}=\""))?.1;
            rest.split_once('"')?.0.parse().ok()
        };
        let listed: Vec<(u16, u16)> = xml
            .lines()
            .filter_map(|l| Some((number(l, "vendor-id")?, number(l, "product-id")?)))
            .collect();
        assert!(!listed.is_empty());
        for vendor in [gdx::USB_VID, escbus::USB_VID] {
            for product in 0..=u16::MAX {
                assert_eq!(
                    Protocol::from_usb(vendor, product).is_some(),
                    listed.contains(&(vendor, product)),
                    "{vendor:04x}:{product:04x}"
                );
            }
        }
    }

    #[tokio::test]
    async fn recognised_devices_are_listed_but_do_not_open() {
        let driver = ExternalDriver::new(Arc::new(Host(Mutex::new(Weak::new()))));
        assert_eq!(Protocol::recognise(0x1234, 1), None);
        let protocol = Protocol::recognise(gdx::USB_VID, 6).unwrap();
        driver.attach(1, protocol, catalog::label(gdx::USB_VID, 6, None));
        let list = driver.scan(Duration::ZERO).await.unwrap();
        assert_eq!(list[0].name, "Spektrometer (noch nicht nutzbar)");
        let e = driver.open(&list[0]).await.err().unwrap().to_string();
        assert!(e.contains("noch nicht auslesen"), "{e}");
    }

    /// Interface with text commands behind the bridge of the app.
    struct Host(Mutex<Weak<ExternalDriver>>);

    impl HostBridge for Host {
        fn open(&self, _h: u64) -> Result<()> {
            Ok(())
        }
        fn write(&self, h: u64, data: &[u8]) -> Result<()> {
            let answer = match std::str::from_utf8(data).unwrap().trim() {
                "s{7}" => {
                    let mut v = [0.0; cmdlist::STATUS_LEN];
                    (v[0], v[3]) = (6.26, 8888.0);
                    let v: Vec<String> = v.iter().map(|x| format!("{x:+.5E}")).collect();
                    format!("{{ {} }}\r\n", v.join(", "))
                }
                c if c.starts_with("s{116,") => "\" \"\r\n".into(),
                c if c.starts_with("s{3,") => "{ +2.50000E+00, +1.00000E-01 }\r\n".into(),
                _ => return Ok(()),
            };
            let driver = self.0.lock().unwrap().upgrade().unwrap();
            for part in answer.as_bytes().chunks(64) {
                driver.deliver(h, part);
            }
            Ok(())
        }
        fn close(&self, _h: u64) {}
    }

    #[tokio::test]
    async fn text_command_interface_through_the_app() {
        let host = Arc::new(Host(Mutex::new(Weak::new())));
        let driver = Arc::new(ExternalDriver::new(host.clone()));
        *host.0.lock().unwrap() = Arc::downgrade(&driver);
        let protocol = Protocol::from_usb(gdx::USB_VID, cmdlist::USB_PID).unwrap();
        driver.attach(3, protocol, "Interface");
        let list = driver.scan(Duration::ZERO).await.unwrap();
        let mut dev = driver.open(&list[0]).await.unwrap();
        assert_eq!(dev.info().firmware.as_deref(), Some("6.26000"));
        let mut rx = dev.start(&Default::default()).await.unwrap();
        let s = rx.recv().await.unwrap();
        assert_eq!((s.channel, s.value), (1, 2.5));
        dev.close().await.unwrap();
    }
}
