//! Device drivers and the default driver registry.
//!
//! Layering:
//!
//! ```text
//!  front-end (CLI / GUI / …)
//!        │  messbar_core::{Registry, Driver, Device}
//!  driver logic      gdx.rs, skip8.rs, cmdlist.rs, escbus.rs  (sequencing, channels)
//!        │  link::PacketLink
//!  diagnostics       trace.rs              (optional raw byte recording)
//!        │
//!  transports        hid.rs, ldusb.rs, bulk.rs, serial.rs, ble.rs  (bytes in, bytes out)
//!        │
//!  codecs            messbar-proto        (pure encode/decode)
//! ```

use std::sync::Arc;

use messbar_core::{sim::SimDriver, Registry};

pub mod cmdlist;
pub mod escbus;
pub mod external;
pub mod gdx;
#[cfg(feature = "usb")]
pub mod known;
pub mod link;
pub mod skip8;
pub mod trace;

#[cfg(feature = "ble")]
pub mod ble;
#[cfg(feature = "usb")]
pub mod bulk;
#[cfg(feature = "usb")]
pub mod hid;
#[cfg(all(feature = "usb", target_os = "linux"))]
pub mod ldusb;
#[cfg(feature = "serial")]
pub mod serial;

/// Answer to every attempt to open a device that is only recognised.
fn unsupported(name: &str) -> messbar_core::Error {
    messbar_core::Error::Config(format!(
        "{name}: Messbar erkennt das Gerät, kann es aber noch nicht auslesen."
    ))
}

/// Registry with every driver compiled into this build.
///
/// `with_simulator` adds a simulated device, useful for demos and lessons
/// without hardware.
pub fn default_registry(with_simulator: bool) -> Registry {
    let mut r = Registry::new();
    #[cfg(feature = "usb")]
    {
        r.register(Arc::new(gdx::GdxUsbDriver));
        r.register(Arc::new(skip8::Skip8UsbDriver));
        r.register(Arc::new(cmdlist::CmdListUsbDriver));
        r.register(Arc::new(escbus::EscBusUsbDriver));
        r.register(Arc::new(known::KnownUsbDriver));
    }
    #[cfg(feature = "serial")]
    r.register(Arc::new(serial::SerialDriver));
    #[cfg(feature = "ble")]
    r.register(Arc::new(gdx::GdxBleDriver::default()));
    if with_simulator {
        r.register(Arc::new(SimDriver));
    }
    r
}

#[cfg(test)]
mod tests {
    //! End-to-end test of the framed protocol driver against a scripted
    //! fake device on an external (in-memory) link.

    use super::external::{ExternalDriver, HostBridge, Protocol};
    use messbar_core::{AcquisitionConfig, Driver, Result};
    use messbar_proto::gdx::{self, cmd};
    use std::sync::{Arc, Mutex, Weak};
    use std::time::Duration;

    /// Answers commands like a one-channel sensor.
    struct FakeSensor {
        driver: Mutex<Weak<ExternalDriver>>,
    }

    fn response(command: u8, counter: u8, payload: &[u8]) -> Vec<u8> {
        let mut p = vec![0x4e, 0, counter, 0, command, counter];
        p.extend_from_slice(payload);
        p[1] = p.len() as u8;
        p
    }

    fn sensor_info() -> Vec<u8> {
        let mut p = vec![0u8; 148];
        p[0] = 1;
        p[2..6].copy_from_slice(&1234u32.to_le_bytes());
        p[8..18].copy_from_slice(b"Temperatur");
        p[68..71].copy_from_slice("°C".as_bytes());
        p[124..128].copy_from_slice(&10_000u32.to_le_bytes());
        p[136..140].copy_from_slice(&100_000u32.to_le_bytes());
        p
    }

    impl HostBridge for FakeSensor {
        fn open(&self, _h: u64) -> Result<()> {
            Ok(())
        }
        fn write(&self, h: u64, data: &[u8]) -> Result<()> {
            // BLE framing: only the first chunk of a packet starts with the header.
            if data.len() < 5 || data[0] != 0x58 {
                return Ok(());
            }
            let (command, counter) = (data[4], data[2]);
            let mut replies = Vec::new();
            match command {
                cmd::GET_INFO => {
                    let mut p = vec![0u8; 64];
                    p[..4].copy_from_slice(b"T-01");
                    p[16..20].copy_from_slice(b"4711");
                    p[32..37].copy_from_slice(b"Probe");
                    replies.push(response(command, counter, &p));
                }
                cmd::GET_SENSOR_IDS | cmd::GET_DEFAULT_SENSORS_MASK => {
                    replies.push(response(command, counter, &2u32.to_le_bytes()))
                }
                cmd::GET_SENSOR_INFO => replies.push(response(command, counter, &sensor_info())),
                cmd::GET_STATUS => replies.push(response(command, counter, &[0; 12])),
                cmd::START_MEASUREMENTS => {
                    replies.push(response(command, counter, &[0]));
                    let mut m = vec![
                        gdx::PACKET_MEASUREMENT,
                        0,
                        0,
                        0,
                        gdx::meas::NORMAL_REAL32,
                        2,
                        0,
                        2,
                        0,
                    ];
                    m.extend_from_slice(&21.5f32.to_le_bytes());
                    m.extend_from_slice(&22.0f32.to_le_bytes());
                    m[1] = m.len() as u8;
                    replies.push(m);
                }
                _ => replies.push(response(command, counter, &[0])),
            }
            if let Some(d) = self.driver.lock().unwrap().upgrade() {
                for r in replies {
                    for chunk in r.chunks(gdx::BLE_CHUNK) {
                        d.deliver(h, chunk);
                    }
                }
            }
            Ok(())
        }
        fn close(&self, _h: u64) {}
    }

    #[tokio::test]
    async fn framed_protocol_round_trip() {
        // The only test that records: the recording is process-wide.
        super::trace::start(None).unwrap();
        let fake = Arc::new(FakeSensor {
            driver: Mutex::new(Weak::new()),
        });
        let driver = Arc::new(ExternalDriver::new(fake.clone()));
        *fake.driver.lock().unwrap() = Arc::downgrade(&driver);
        driver.attach(7, Protocol::GdxBle, "Probe");

        let list = driver.scan(Duration::ZERO).await.unwrap();
        assert_eq!(list[0].id, "ext:7");
        let mut dev = driver.open(&list[0]).await.unwrap();
        assert_eq!(dev.info().serial.as_deref(), Some("4711"));
        assert_eq!(dev.channels()[0].unit, "°C");
        assert!(dev.channels()[0].default_enabled);

        let mut rx = dev.start(&AcquisitionConfig::default()).await.unwrap();
        let a = rx.recv().await.unwrap();
        let b = rx.recv().await.unwrap();
        assert_eq!((a.channel, a.value, a.index), (1, 21.5, 0));
        assert_eq!(b.index, 1);
        assert!((b.time - 0.1).abs() < 1e-9);
        dev.stop().await.unwrap();
        assert!(rx.recv().await.is_none());

        super::trace::stop();
        let text = super::trace::text();
        assert!(text.contains("# Gerät ext:7 (Probe"), "{text}");
        let entries = super::trace::parse(&text).unwrap();
        use super::trace::Direction::{FromDevice, ToDevice};
        // Commands in the order sent: the handshake starts with INIT, then
        // asks for the device info. Every command is answered.
        let sent: Vec<u8> = entries
            .iter()
            .filter(|e| e.dir == ToDevice && e.bytes.len() >= 5 && e.bytes[0] == 0x58)
            .map(|e| e.bytes[4])
            .collect();
        assert_eq!(sent[0], cmd::INIT, "{text}");
        assert!(sent.contains(&cmd::GET_INFO), "{text}");
        assert!(entries
            .iter()
            .any(|e| e.dir == FromDevice && e.bytes[0] == 0x4e));
        dev.close().await.unwrap();
    }
}
