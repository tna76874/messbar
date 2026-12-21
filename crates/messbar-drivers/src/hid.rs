//! USB HID transport (hidapi). One OS thread per open device owns the
//! handle and alternates between writing queued reports and reading.

use std::ffi::CString;
use std::sync::mpsc as std_mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use hidapi::HidApi;
use messbar_core::{Error, Result};
use tokio::sync::{mpsc, oneshot};

use crate::link::{OpenLink, PacketLink, INCOMING_CAPACITY};

/// hidapi allows only one context per process.
static API: Mutex<Option<HidApi>> = Mutex::new(None);

fn transport(e: impl std::fmt::Display) -> Error {
    Error::Transport(e.to_string())
}

fn with_api<R>(f: impl FnOnce(&mut HidApi) -> hidapi::HidResult<R>) -> Result<R> {
    let mut guard = API.lock().map_err(transport)?;
    if guard.is_none() {
        *guard = Some(HidApi::new().map_err(transport)?);
    }
    f(guard.as_mut().expect("initialised above")).map_err(transport)
}

/// An attached HID device matching a filter.
#[derive(Debug, Clone)]
pub struct HidEntry {
    pub path: String,
    pub product_id: u16,
    pub product: Option<String>,
    pub serial: Option<String>,
}

/// List attached devices with the given vendor id and one of the product ids.
pub async fn list(vendor_id: u16, product_ids: &'static [u16]) -> Result<Vec<HidEntry>> {
    tokio::task::spawn_blocking(move || {
        with_api(|api| {
            api.refresh_devices()?;
            let mut out: Vec<HidEntry> = Vec::new();
            for d in api.device_list() {
                if d.vendor_id() != vendor_id || !product_ids.contains(&d.product_id()) {
                    continue;
                }
                let path = d.path().to_string_lossy().into_owned();
                if out.iter().any(|e| e.path == path) {
                    continue;
                }
                out.push(HidEntry {
                    path,
                    product_id: d.product_id(),
                    product: d.product_string().map(str::to_owned),
                    serial: d
                        .serial_number()
                        .map(str::to_owned)
                        .filter(|s| !s.is_empty()),
                });
            }
            Ok(out)
        })
    })
    .await
    .map_err(transport)?
}

/// How protocol bytes map onto HID reports.
#[derive(Debug, Clone, Copy)]
pub enum Framing {
    /// Reports carry `[len, data…]`; packets longer than `chunk` are split.
    LengthPrefixed { chunk: usize, report_len: usize },
    /// Every protocol packet is exactly one report of `len` bytes.
    Fixed { len: usize },
}

struct WriteReq {
    data: Vec<u8>,
    done: oneshot::Sender<Result<()>>,
}

pub struct HidLink {
    writes: Mutex<Option<std_mpsc::Sender<WriteReq>>>,
    framing: Framing,
}

/// Open a device by its OS path.
pub async fn open(path: &str, framing: Framing) -> Result<OpenLink> {
    let cpath = CString::new(path).map_err(transport)?;
    let device = tokio::task::spawn_blocking(move || with_api(|api| api.open_path(&cpath)))
        .await
        .map_err(transport)??;

    let (in_tx, in_rx) = mpsc::channel(INCOMING_CAPACITY);
    let (w_tx, w_rx) = std_mpsc::channel::<WriteReq>();

    std::thread::Builder::new()
        .name("messbar-hid".into())
        .spawn(move || {
            let mut buf = [0u8; 256];
            loop {
                // 1. pending writes
                loop {
                    match w_rx.try_recv() {
                        Ok(req) => {
                            let r = device.write(&req.data).map(|_| ()).map_err(transport);
                            let _ = req.done.send(r);
                        }
                        Err(std_mpsc::TryRecvError::Empty) => break,
                        Err(std_mpsc::TryRecvError::Disconnected) => return,
                    }
                }
                // 2. one read with a short timeout
                let n = match device.read_timeout(&mut buf, 5) {
                    Ok(n) => n,
                    Err(e) => {
                        tracing::warn!("USB-Lesefehler, Verbindung wird geschlossen: {e}");
                        return;
                    }
                };
                if n == 0 {
                    continue;
                }
                let data = match framing {
                    Framing::LengthPrefixed { .. } => {
                        let len = (buf[0] as usize).min(n - 1);
                        buf[1..1 + len].to_vec()
                    }
                    Framing::Fixed { len } => buf[..n.min(len)].to_vec(),
                };
                if !data.is_empty() && in_tx.blocking_send(data).is_err() {
                    return;
                }
            }
        })
        .map_err(transport)?;

    Ok(OpenLink {
        link: Arc::new(HidLink {
            writes: Mutex::new(Some(w_tx)),
            framing,
        }),
        incoming: in_rx,
    })
}

impl HidLink {
    async fn write_report(&self, report: Vec<u8>) -> Result<()> {
        let (done, rx) = oneshot::channel();
        {
            let guard = self.writes.lock().map_err(transport)?;
            let tx = guard.as_ref().ok_or(Error::Closed)?;
            tx.send(WriteReq { data: report, done })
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
}

#[async_trait]
impl PacketLink for HidLink {
    async fn send(&self, packet: &[u8]) -> Result<()> {
        match self.framing {
            Framing::LengthPrefixed { chunk, report_len } => {
                for part in packet.chunks(chunk) {
                    // byte 0: report id (none), byte 1: length, then data
                    let mut report = vec![0u8; 1 + report_len];
                    report[1] = part.len() as u8;
                    report[2..2 + part.len()].copy_from_slice(part);
                    self.write_report(report).await?;
                }
            }
            Framing::Fixed { len } => {
                let mut report = vec![0u8; 1 + len];
                let n = packet.len().min(len);
                report[1..1 + n].copy_from_slice(&packet[..n]);
                self.write_report(report).await?;
            }
        }
        Ok(())
    }

    async fn close(&self) -> Result<()> {
        // Dropping the sender ends the I/O thread, which closes the handle.
        self.writes.lock().map_err(transport)?.take();
        Ok(())
    }
}
