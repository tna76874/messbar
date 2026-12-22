//! Serial ports (RS-232 and USB serial adapters). A serial port does not
//! reveal what is attached, so the protocol is detected when opening.

use std::io::{ErrorKind, Read, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use messbar_core::{Device, DeviceDescriptor, Driver, Error, Result, TransportKind};
use messbar_proto::{cmdlist, escbus};
use serialport::{SerialPort, SerialPortType};
use tokio::sync::{mpsc, watch};

use crate::link::{OpenLink, PacketLink, INCOMING_CAPACITY};
use crate::{cmdlist::CmdListDevice, escbus::EscBusDevice};

pub const DRIVER_ID: &str = "serial";

// Both known protocols use the same line settings.
const _: () = assert!(cmdlist::BAUD == escbus::BAUD);

fn transport(e: impl std::fmt::Display) -> Error {
    Error::Transport(e.to_string())
}

pub struct SerialLink {
    port: Arc<Mutex<Box<dyn SerialPort>>>,
    closed: watch::Sender<bool>,
}

pub fn open(path: &str) -> Result<OpenLink> {
    let port = serialport::new(path, cmdlist::BAUD)
        .timeout(Duration::from_millis(20))
        .open()
        .map_err(|e| match e.kind() {
            serialport::ErrorKind::Io(ErrorKind::PermissionDenied) => Error::Transport(format!(
                "{path}: keine Berechtigung – Benutzer in die Gruppe „dialout“ aufnehmen"
            )),
            _ => transport(e),
        })?;
    let mut reader = port.try_clone().map_err(transport)?;
    let (tx, incoming) = mpsc::channel(INCOMING_CAPACITY);
    let (closed, is_closed) = watch::channel(false);
    std::thread::Builder::new()
        .name("messbar-serial".into())
        .spawn(move || {
            let mut buf = [0u8; 256];
            // Ends on close() or when the link is dropped.
            while is_closed.has_changed().is_ok_and(|changed| !changed) {
                match reader.read(&mut buf) {
                    Ok(0) => {}
                    Ok(n) => {
                        if tx.blocking_send(buf[..n].to_vec()).is_err() {
                            return;
                        }
                    }
                    Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
                    Err(e) => {
                        tracing::warn!("Lesefehler an der seriellen Schnittstelle: {e}");
                        return;
                    }
                }
            }
        })
        .map_err(transport)?;
    Ok(OpenLink {
        link: Arc::new(SerialLink {
            port: Arc::new(Mutex::new(port)),
            closed,
        }),
        incoming,
    })
}

#[async_trait]
impl PacketLink for SerialLink {
    async fn send(&self, packet: &[u8]) -> Result<()> {
        let (port, data) = (Arc::clone(&self.port), packet.to_vec());
        tokio::task::spawn_blocking(move || {
            port.lock()
                .map_err(transport)?
                .write_all(&data)
                .map_err(transport)
        })
        .await
        .map_err(transport)?
    }

    async fn close(&self) -> Result<()> {
        let _ = self.closed.send(true);
        Ok(())
    }
}

#[derive(Debug, Default)]
pub struct SerialDriver;

#[async_trait]
impl Driver for SerialDriver {
    fn id(&self) -> &'static str {
        DRIVER_ID
    }

    fn description(&self) -> &'static str {
        "Interfaces an seriellen Schnittstellen"
    }

    /// Lists the ports. Nothing is sent: other equipment may be attached.
    async fn scan(&self, _timeout: Duration) -> Result<Vec<DeviceDescriptor>> {
        let ports = tokio::task::spawn_blocking(serialport::available_ports)
            .await
            .map_err(transport)?
            .map_err(transport)?;
        Ok(ports
            .into_iter()
            // Linux lists legacy ports that do not exist physically.
            .filter(|p| {
                cfg!(not(target_os = "linux")) || !matches!(p.port_type, SerialPortType::Unknown)
            })
            .map(|p| DeviceDescriptor {
                id: format!("{DRIVER_ID}:{}", p.port_name),
                driver: DRIVER_ID,
                name: format!("Serielle Schnittstelle {}", p.port_name),
                transport: TransportKind::Serial,
                rssi: None,
            })
            .collect())
    }

    async fn open(&self, d: &DeviceDescriptor) -> Result<Box<dyn Device>> {
        let path = d.address().to_string();
        let port = path.clone();
        let link = tokio::task::spawn_blocking(move || open(&port))
            .await
            .map_err(transport)??;
        // The module protocol answers within 100 ms or not at all.
        match EscBusDevice::open(d.clone(), None, link).await {
            Ok(dev) => return Ok(Box::new(dev)),
            Err(e @ Error::Unsupported(_)) => return Err(e),
            Err(e) => tracing::debug!("{path}: kein kaskadierbares Modul ({e})"),
        }
        let link = tokio::task::spawn_blocking(move || {
            // The reader of the first attempt holds the port for up to 20 ms.
            std::thread::sleep(Duration::from_millis(60));
            open(&path)
        })
        .await
        .map_err(transport)??;
        Ok(Box::new(CmdListDevice::open(d.clone(), link).await?))
    }
}
