//! Bluetooth LE transport (btleplug: BlueZ on Linux, WinRT on Windows,
//! CoreBluetooth on macOS).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use btleplug::api::{
    Central, CharPropFlags, Characteristic, Manager as _, Peripheral as _, ScanFilter, WriteType,
};
use btleplug::platform::{Adapter, Manager, Peripheral};
use futures::StreamExt;
use messbar_core::{Error, Result};
use tokio::sync::{mpsc, OnceCell};
use uuid::Uuid;

use crate::link::{OpenLink, PacketLink, INCOMING_CAPACITY};

fn transport(e: impl std::fmt::Display) -> Error {
    Error::Transport(e.to_string())
}

fn uuid(s: &str) -> Uuid {
    Uuid::parse_str(s).expect("valid uuid constant")
}

/// A found peripheral.
#[derive(Debug, Clone)]
pub struct BleEntry {
    pub name: String,
    pub rssi: Option<i16>,
}

/// Shared Bluetooth context: adapter plus the peripherals seen in the last scan.
#[derive(Default)]
pub struct Ble {
    ctx: OnceCell<(Manager, Adapter)>,
    seen: Mutex<HashMap<String, Peripheral>>,
}

impl Ble {
    async fn adapter(&self) -> Result<&Adapter> {
        let (_, adapter) = self
            .ctx
            .get_or_try_init(|| async {
                let manager = Manager::new().await.map_err(transport)?;
                let adapter = manager
                    .adapters()
                    .await
                    .map_err(transport)?
                    .into_iter()
                    .next()
                    .ok_or_else(|| Error::NotFound("kein Bluetooth-Adapter".into()))?;
                Ok::<_, Error>((manager, adapter))
            })
            .await?;
        Ok(adapter)
    }

    /// Listen for advertisements for `timeout` and return peripherals whose
    /// name starts with `name_prefix`. Names are used as addresses because
    /// they are stable and readable on every platform.
    pub async fn scan(&self, name_prefix: &str, timeout: Duration) -> Result<Vec<BleEntry>> {
        let adapter = self.adapter().await?;
        adapter
            .start_scan(ScanFilter::default())
            .await
            .map_err(transport)?;
        tokio::time::sleep(timeout).await;
        let _ = adapter.stop_scan().await;

        let mut out = Vec::new();
        let mut seen = self.seen.lock().map_err(transport)?.clone();
        for p in adapter.peripherals().await.map_err(transport)? {
            let Ok(Some(props)) = p.properties().await else {
                continue;
            };
            let Some(name) = props.local_name else {
                continue;
            };
            if !name.starts_with(name_prefix) {
                continue;
            }
            out.push(BleEntry {
                name: name.clone(),
                rssi: props.rssi,
            });
            seen.insert(name, p);
        }
        *self.seen.lock().map_err(transport)? = seen;
        Ok(out)
    }

    /// Connect to a peripheral found by [`Ble::scan`] and subscribe to the
    /// response characteristic.
    pub async fn open(
        &self,
        name: &str,
        service: &str,
        command_char: &str,
        response_char: &str,
        chunk: usize,
    ) -> Result<OpenLink> {
        let p = self
            .seen
            .lock()
            .map_err(transport)?
            .get(name)
            .cloned()
            .ok_or_else(|| Error::NotFound(format!("{name} (bitte erneut suchen)")))?;

        if !p.is_connected().await.map_err(transport)? {
            p.connect().await.map_err(transport)?;
        }
        p.discover_services().await.map_err(transport)?;

        let service = uuid(service);
        let find = |id: Uuid| -> Result<Characteristic> {
            p.characteristics()
                .into_iter()
                .find(|c| c.uuid == id && c.service_uuid == service)
                .ok_or_else(|| Error::Protocol(format!("Merkmal {id} fehlt")))
        };
        let command = find(uuid(command_char))?;
        let response = find(uuid(response_char))?;

        let mut notifications = p.notifications().await.map_err(transport)?;
        p.subscribe(&response).await.map_err(transport)?;

        let (tx, rx) = mpsc::channel(INCOMING_CAPACITY);
        let response_id = response.uuid;
        let pump = tokio::spawn(async move {
            while let Some(n) = notifications.next().await {
                if n.uuid == response_id && tx.send(n.value).await.is_err() {
                    break;
                }
            }
            tracing::debug!("Bluetooth-Benachrichtigungen beendet");
        });

        let write_type = if command.properties.contains(CharPropFlags::WRITE) {
            WriteType::WithResponse
        } else {
            WriteType::WithoutResponse
        };

        Ok(OpenLink {
            link: Arc::new(BleLink {
                peripheral: p,
                command,
                write_type,
                chunk,
                pump,
            }),
            incoming: rx,
        })
    }
}

pub struct BleLink {
    peripheral: Peripheral,
    command: Characteristic,
    write_type: WriteType,
    chunk: usize,
    pump: tokio::task::JoinHandle<()>,
}

#[async_trait]
impl PacketLink for BleLink {
    async fn send(&self, packet: &[u8]) -> Result<()> {
        for part in packet.chunks(self.chunk) {
            self.peripheral
                .write(&self.command, part, self.write_type)
                .await
                .map_err(transport)?;
        }
        Ok(())
    }

    async fn close(&self) -> Result<()> {
        self.pump.abort();
        self.peripheral.disconnect().await.map_err(transport)
    }
}

impl Drop for BleLink {
    fn drop(&mut self) {
        self.pump.abort();
    }
}
