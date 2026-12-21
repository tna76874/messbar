//! Linux only: older USB interfaces are claimed by the kernel's `ldusb`
//! driver (not `usbhid`), which exposes them as `/dev/ldusbN`. Every
//! `read` returns one input report, every `write` sends one output report.

use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::sync::mpsc as std_mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use messbar_core::{Error, Result};
use tokio::sync::{mpsc, oneshot};

use crate::link::{OpenLink, PacketLink, INCOMING_CAPACITY};

/// `O_NONBLOCK` on all Linux architectures we build for.
const O_NONBLOCK: i32 = 0o4000;

fn transport(e: impl std::fmt::Display) -> Error {
    Error::Transport(e.to_string())
}

#[derive(Debug, Clone)]
pub struct LdusbEntry {
    pub node: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub product: Option<String>,
}

fn read_hex(p: &Path) -> Option<u16> {
    u16::from_str_radix(fs::read_to_string(p).ok()?.trim(), 16).ok()
}

/// Devices bound to `ldusb`, found through sysfs.
pub fn list() -> Vec<LdusbEntry> {
    let Ok(dir) = fs::read_dir("/sys/class/usbmisc") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in dir.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if !name.starts_with("ldusb") {
            continue;
        }
        // …/ldusbN/device is the interface; ids live in its parent.
        let usb = e.path().join("device").join("..");
        let (Some(vendor_id), Some(product_id)) = (
            read_hex(&usb.join("idVendor")),
            read_hex(&usb.join("idProduct")),
        ) else {
            continue;
        };
        let product = fs::read_to_string(usb.join("product"))
            .ok()
            .map(|s| s.trim().to_string());
        out.push(LdusbEntry {
            node: format!("/dev/{name}"),
            vendor_id,
            product_id,
            product,
        });
    }
    out.sort_by(|a, b| a.node.cmp(&b.node));
    out
}

struct WriteReq {
    data: Vec<u8>,
    done: oneshot::Sender<Result<()>>,
}

pub struct LdusbLink {
    writes: Mutex<Option<std_mpsc::Sender<WriteReq>>>,
}

pub fn open(node: &str, report_len: usize) -> Result<OpenLink> {
    let mut file: File = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(O_NONBLOCK)
        .open(node)
        .map_err(|e| {
            if e.kind() == ErrorKind::PermissionDenied {
                Error::Transport(format!(
                    "{node}: keine Berechtigung – udev-Regel installieren"
                ))
            } else {
                transport(e)
            }
        })?;
    let (in_tx, in_rx) = mpsc::channel(INCOMING_CAPACITY);
    let (w_tx, w_rx) = std_mpsc::channel::<WriteReq>();

    std::thread::Builder::new()
        .name("messbar-ldusb".into())
        .spawn(move || {
            let mut buf = vec![0u8; 64];
            loop {
                loop {
                    match w_rx.try_recv() {
                        Ok(req) => {
                            let r = file.write_all(&req.data).map_err(transport);
                            let _ = req.done.send(r);
                        }
                        Err(std_mpsc::TryRecvError::Empty) => break,
                        Err(std_mpsc::TryRecvError::Disconnected) => return,
                    }
                }
                match file.read(&mut buf) {
                    Ok(0) => std::thread::sleep(Duration::from_millis(5)),
                    Ok(n) => {
                        if in_tx
                            .blocking_send(buf[..n.min(report_len)].to_vec())
                            .is_err()
                        {
                            return;
                        }
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(5))
                    }
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    Err(e) => {
                        tracing::warn!("USB-Lesefehler: {e}");
                        return;
                    }
                }
            }
        })
        .map_err(transport)?;

    Ok(OpenLink {
        link: Arc::new(LdusbLink {
            writes: Mutex::new(Some(w_tx)),
        }),
        incoming: in_rx,
    })
}

#[async_trait]
impl PacketLink for LdusbLink {
    async fn send(&self, packet: &[u8]) -> Result<()> {
        let (done, rx) = oneshot::channel();
        {
            let guard = self.writes.lock().map_err(transport)?;
            let tx = guard.as_ref().ok_or(Error::Closed)?;
            tx.send(WriteReq {
                data: packet.to_vec(),
                done,
            })
            .map_err(|_| Error::Closed)?;
        }
        match tokio::time::timeout(Duration::from_secs(2), rx).await {
            Ok(Ok(r)) => r,
            Ok(Err(_)) => Err(Error::Closed),
            Err(_) => Err(Error::Timeout(
                Duration::from_secs(2),
                "USB-Schreiben".into(),
            )),
        }
    }

    async fn close(&self) -> Result<()> {
        self.writes.lock().map_err(transport)?.take();
        Ok(())
    }
}
