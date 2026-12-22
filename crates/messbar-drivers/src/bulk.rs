//! USB bulk transport (nusb) for interfaces that are not HID devices.

use std::sync::Arc;

use async_trait::async_trait;
use messbar_core::{Error, Result};
use nusb::descriptors::TransferType;
use nusb::transfer::{Bulk, Direction, In, Out};
use tokio::sync::{mpsc, Mutex};
use tokio::task::JoinHandle;

use crate::link::{OpenLink, PacketLink, INCOMING_CAPACITY};

/// Transfers queued at the host controller so that no data is missed.
const PENDING: usize = 4;

fn transport(e: impl std::fmt::Display) -> Error {
    Error::Transport(e.to_string())
}

#[derive(Debug, Clone)]
pub struct BulkEntry {
    /// Stable while the device stays plugged in.
    pub address: String,
    pub product: Option<String>,
}

fn address(d: &nusb::DeviceInfo) -> String {
    format!("{}-{}", d.bus_id(), d.device_address())
}

async fn matching(vendor_id: u16, product_id: u16) -> Result<Vec<nusb::DeviceInfo>> {
    Ok(nusb::list_devices()
        .await
        .map_err(transport)?
        .filter(|d| (d.vendor_id(), d.product_id()) == (vendor_id, product_id))
        .collect())
}

pub async fn list(vendor_id: u16, product_id: u16) -> Result<Vec<BulkEntry>> {
    Ok(matching(vendor_id, product_id)
        .await?
        .iter()
        .map(|d| BulkEntry {
            address: address(d),
            product: d.product_string().map(str::to_owned),
        })
        .collect())
}

/// Every USB device with its vendor and product id.
pub async fn all() -> Result<Vec<(u16, u16, BulkEntry)>> {
    let devices = nusb::list_devices().await.map_err(transport)?;
    Ok(devices
        .map(|d| {
            let entry = BulkEntry {
                address: address(&d),
                product: d.product_string().map(str::to_owned),
            };
            (d.vendor_id(), d.product_id(), entry)
        })
        .collect())
}

pub struct BulkLink {
    out: Mutex<Option<nusb::Endpoint<Bulk, Out>>>,
    reader: JoinHandle<()>,
}

/// Open the first interface and its pair of bulk endpoints.
pub async fn open(vendor_id: u16, product_id: u16, wanted: &str) -> Result<OpenLink> {
    let info = matching(vendor_id, product_id)
        .await?
        .into_iter()
        .find(|d| address(d) == wanted)
        .ok_or_else(|| Error::NotFound(wanted.to_string()))?;
    let device = info.open().await.map_err(|e| {
        Error::Transport(format!(
            "USB-Gerät lässt sich nicht öffnen: {e} – unter Linux udev-Regel, unter Windows WinUSB-Treiber nötig"
        ))
    })?;
    let interface = device
        .detach_and_claim_interface(0)
        .await
        .map_err(transport)?;
    let (mut ep_in, mut ep_out) = (None, None);
    if let Some(d) = interface.descriptor() {
        for e in d
            .endpoints()
            .filter(|e| e.transfer_type() == TransferType::Bulk)
        {
            let slot = match e.direction() {
                Direction::In => &mut ep_in,
                Direction::Out => &mut ep_out,
            };
            slot.get_or_insert(e.address());
        }
    }
    let (Some(ep_in), Some(ep_out)) = (ep_in, ep_out) else {
        return Err(Error::Unsupported("USB-Gerät ohne Bulk-Endpunkte".into()));
    };
    let mut input = interface.endpoint::<Bulk, In>(ep_in).map_err(transport)?;
    let output = interface.endpoint::<Bulk, Out>(ep_out).map_err(transport)?;

    let (tx, incoming) = mpsc::channel(INCOMING_CAPACITY);
    let reader = tokio::spawn(async move {
        let size = input.max_packet_size();
        for _ in 0..PENDING {
            let buffer = input.allocate(size);
            input.submit(buffer);
        }
        loop {
            let done = input.next_complete().await;
            if let Err(e) = done.status {
                tracing::warn!("USB-Lesefehler, Verbindung wird geschlossen: {e}");
                return;
            }
            let n = done.actual_len;
            if n > 0 && tx.send(done.buffer[..n].to_vec()).await.is_err() {
                return;
            }
            let mut buffer = done.buffer;
            buffer.clear();
            buffer.set_requested_len(size);
            input.submit(buffer);
        }
    });
    Ok(OpenLink {
        link: Arc::new(BulkLink {
            out: Mutex::new(Some(output)),
            reader,
        }),
        incoming,
    })
}

#[async_trait]
impl PacketLink for BulkLink {
    async fn send(&self, packet: &[u8]) -> Result<()> {
        let mut guard = self.out.lock().await;
        let out = guard.as_mut().ok_or(Error::Closed)?;
        out.submit(packet.to_vec().into());
        out.next_complete().await.status.map_err(transport)
    }

    async fn close(&self) -> Result<()> {
        self.reader.abort();
        self.out.lock().await.take();
        Ok(())
    }
}

impl Drop for BulkLink {
    fn drop(&mut self) {
        self.reader.abort();
    }
}
