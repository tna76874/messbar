use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::mpsc;

use crate::{AcquisitionConfig, ChannelInfo, DeviceDescriptor, DeviceInfo, Error, Result, Sample};

/// Samples produced while acquiring. The stream ends when acquisition stops.
pub type SampleStream = mpsc::Receiver<Sample>;

/// Recommended buffer size for [`SampleStream`] channels.
pub const SAMPLE_CHANNEL_CAPACITY: usize = 16 * 1024;

/// A family of measurement interfaces (one protocol on one transport).
#[async_trait]
pub trait Driver: Send + Sync {
    /// Short, stable identifier, used as prefix of [`DeviceDescriptor::id`].
    fn id(&self) -> &'static str;

    /// Human readable description for UIs.
    fn description(&self) -> &'static str;

    /// Look for attached devices. Wired drivers usually return immediately,
    /// wireless drivers listen for up to `timeout`.
    async fn scan(&self, timeout: Duration) -> Result<Vec<DeviceDescriptor>>;

    /// Open a device previously returned by [`Driver::scan`].
    async fn open(&self, descriptor: &DeviceDescriptor) -> Result<Box<dyn Device>>;
}

/// An opened measurement interface.
#[async_trait]
pub trait Device: Send {
    fn descriptor(&self) -> &DeviceDescriptor;
    fn info(&self) -> &DeviceInfo;
    fn channels(&self) -> &[ChannelInfo];

    /// Start acquisition. Values arrive on the returned stream until
    /// [`Device::stop`] is called or the device disconnects.
    async fn start(&mut self, config: &AcquisitionConfig) -> Result<SampleStream>;

    /// Stop a running acquisition. Stopping an idle device is not an error.
    async fn stop(&mut self) -> Result<()>;

    /// Release the device. The object must not be used afterwards.
    async fn close(&mut self) -> Result<()>;

    /// Look up a channel by number.
    fn channel(&self, number: u8) -> Option<&ChannelInfo> {
        self.channels().iter().find(|c| c.number == number)
    }

    /// Check a configuration against the channel list: unknown channels,
    /// mutually exclusive combinations. Returns the effective channel list.
    fn resolve_channels(&self, config: &AcquisitionConfig) -> Result<Vec<u8>> {
        let channels: Vec<u8> = if config.channels.is_empty() {
            self.channels()
                .iter()
                .filter(|c| c.default_enabled)
                .map(|c| c.number)
                .collect()
        } else {
            config.channels.clone()
        };
        if channels.is_empty() {
            return Err(Error::Config("kein Messkanal ausgewählt".into()));
        }
        for &n in &channels {
            let ch = self
                .channel(n)
                .ok_or_else(|| Error::Config(format!("Kanal {n} existiert nicht")))?;
            if let Some(other) = ch.exclusive_with.iter().find(|o| channels.contains(*o)) {
                return Err(Error::Config(format!(
                    "Kanal {n} kann nicht gleichzeitig mit Kanal {other} gemessen werden"
                )));
            }
        }
        Ok(channels)
    }

    /// Effective period for the given channels: the requested one clamped to
    /// the slowest channel minimum, or the slowest typical period.
    fn resolve_period(&self, config: &AcquisitionConfig, channels: &[u8]) -> Duration {
        let selected = || {
            self.channels()
                .iter()
                .filter(move |c| channels.contains(&c.number))
        };
        let min = selected().map(|c| c.min_period).max().unwrap_or_default();
        let typical = selected()
            .map(|c| c.typical_period)
            .max()
            .unwrap_or(Duration::from_millis(100));
        config.period.unwrap_or(typical).max(min)
    }
}

/// The set of available drivers. Front-ends hold one registry.
#[derive(Clone, Default)]
pub struct Registry {
    drivers: Vec<Arc<dyn Driver>>,
}

impl Registry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn register(&mut self, driver: Arc<dyn Driver>) {
        self.drivers.push(driver);
    }

    pub fn with(mut self, driver: Arc<dyn Driver>) -> Self {
        self.register(driver);
        self
    }

    pub fn drivers(&self) -> &[Arc<dyn Driver>] {
        &self.drivers
    }

    /// Scan with all drivers concurrently. Failing drivers (e.g. no Bluetooth
    /// adapter present) are logged and skipped.
    pub async fn scan(&self, timeout: Duration) -> Vec<DeviceDescriptor> {
        let mut tasks = Vec::new();
        for d in &self.drivers {
            let d = Arc::clone(d);
            tasks.push(tokio::spawn(async move { (d.id(), d.scan(timeout).await) }));
        }
        let mut found = Vec::new();
        for t in tasks {
            match t.await {
                Ok((_, Ok(mut list))) => found.append(&mut list),
                Ok((id, Err(e))) => tracing::warn!("Suche mit Treiber {id} fehlgeschlagen: {e}"),
                Err(e) => tracing::warn!("Suchaufgabe abgebrochen: {e}"),
            }
        }
        found
    }

    /// Open a device by descriptor.
    pub async fn open(&self, descriptor: &DeviceDescriptor) -> Result<Box<dyn Device>> {
        self.driver_for(&descriptor.id)?.open(descriptor).await
    }

    /// Open a device by id. Scans the responsible driver first, so ids can be
    /// passed on the command line.
    pub async fn open_id(&self, id: &str, scan_timeout: Duration) -> Result<Box<dyn Device>> {
        let driver = self.driver_for(id)?;
        let list = driver.scan(scan_timeout).await?;
        let desc = list
            .into_iter()
            .find(|d| d.id == id)
            .ok_or_else(|| Error::NotFound(id.to_string()))?;
        driver.open(&desc).await
    }

    fn driver_for(&self, id: &str) -> Result<&Arc<dyn Driver>> {
        let prefix = id.split_once(':').map(|(p, _)| p).unwrap_or(id);
        self.drivers
            .iter()
            .find(|d| d.id() == prefix)
            .ok_or_else(|| Error::NotFound(format!("kein Treiber für {id}")))
    }
}
