//! Devices Messbar recognises by their USB ids but cannot read yet. They are
//! listed by name, so that nobody has to guess why "nothing" was found.

use std::time::Duration;

use async_trait::async_trait;
use messbar_core::{Device, DeviceDescriptor, Driver, Result, TransportKind};
use messbar_proto::catalog::{self, Protocol};

pub const DRIVER_ID: &str = "known";

#[derive(Debug, Default)]
pub struct KnownUsbDriver;

#[async_trait]
impl Driver for KnownUsbDriver {
    fn id(&self) -> &'static str {
        DRIVER_ID
    }

    fn description(&self) -> &'static str {
        "Erkannte, noch nicht unterstützte Geräte (USB)"
    }

    async fn scan(&self, _timeout: Duration) -> Result<Vec<DeviceDescriptor>> {
        let found = crate::bulk::all().await?;
        Ok(found
            .into_iter()
            .filter(|(vendor, product, _)| {
                catalog::find(*vendor, *product).is_some_and(|d| d.protocol == Protocol::Unknown)
            })
            .map(|(vendor, product, e)| DeviceDescriptor {
                id: format!("{DRIVER_ID}:{}", e.address),
                driver: DRIVER_ID,
                name: catalog::label(vendor, product, e.product.as_deref()),
                transport: TransportKind::Usb,
                rssi: None,
            })
            .collect())
    }

    async fn open(&self, d: &DeviceDescriptor) -> Result<Box<dyn Device>> {
        Err(crate::unsupported(&d.name))
    }
}
