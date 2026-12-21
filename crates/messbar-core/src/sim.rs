//! A simulated measurement interface. Useful for lessons without hardware,
//! demos, UI development and automated tests.

use std::time::Duration;

use async_trait::async_trait;
use tokio::sync::{mpsc, oneshot};

use crate::{
    AcquisitionConfig, ChannelInfo, Device, DeviceDescriptor, DeviceInfo, Driver, Result, Sample,
    SampleStream, TransportKind, SAMPLE_CHANNEL_CAPACITY,
};

pub const DRIVER_ID: &str = "sim";

/// Driver that always "finds" one simulated device.
#[derive(Debug, Default)]
pub struct SimDriver;

#[async_trait]
impl Driver for SimDriver {
    fn id(&self) -> &'static str {
        DRIVER_ID
    }

    fn description(&self) -> &'static str {
        "Simuliertes Messgerät"
    }

    async fn scan(&self, _timeout: Duration) -> Result<Vec<DeviceDescriptor>> {
        Ok(vec![descriptor()])
    }

    async fn open(&self, _descriptor: &DeviceDescriptor) -> Result<Box<dyn Device>> {
        Ok(Box::new(SimDevice::new()))
    }
}

fn descriptor() -> DeviceDescriptor {
    DeviceDescriptor {
        id: format!("{DRIVER_ID}:demo"),
        driver: DRIVER_ID,
        name: "Demo-Messgerät".into(),
        transport: TransportKind::Simulated,
        rssi: None,
    }
}

fn channel(number: u8, name: &str, unit: &str, range: (f64, f64)) -> ChannelInfo {
    ChannelInfo {
        number,
        name: name.into(),
        unit: unit.into(),
        default_enabled: number == 1,
        min_period: Duration::from_millis(1),
        typical_period: Duration::from_millis(100),
        exclusive_with: vec![],
        range: Some(range),
        uncertainty: Some(0.1),
    }
}

pub struct SimDevice {
    descriptor: DeviceDescriptor,
    info: DeviceInfo,
    channels: Vec<ChannelInfo>,
    stop: Option<oneshot::Sender<()>>,
}

impl SimDevice {
    pub fn new() -> Self {
        Self {
            descriptor: descriptor(),
            info: DeviceInfo {
                name: "Demo-Messgerät".into(),
                model: Some("SIM-1".into()),
                serial: Some("0000".into()),
                firmware: Some(env!("CARGO_PKG_VERSION").into()),
                battery_percent: Some(100),
            },
            channels: vec![
                channel(1, "Temperatur", "°C", (-20.0, 120.0)),
                channel(2, "Spannung", "V", (-10.0, 10.0)),
                channel(3, "Kraft", "N", (-50.0, 50.0)),
            ],
            stop: None,
        }
    }
}

impl Default for SimDevice {
    fn default() -> Self {
        Self::new()
    }
}

/// Deterministic pseudo random noise in [-0.5, 0.5).
struct Noise(u64);
impl Noise {
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 11) as f64 / (1u64 << 53) as f64) - 0.5
    }
}

fn simulate(channel: u8, t: f64, noise: &mut Noise) -> f64 {
    match channel {
        // Warming liquid: exponential approach from 20 °C to 80 °C.
        1 => 20.0 + 60.0 * (1.0 - (-t / 60.0).exp()) + 0.05 * noise.next(),
        // 0.5 Hz sine with 5 V amplitude.
        2 => 5.0 * (std::f64::consts::TAU * 0.5 * t).sin() + 0.02 * noise.next(),
        // Damped spring oscillation.
        3 => 10.0 * (-t / 8.0).exp() * (std::f64::consts::TAU * 1.2 * t).cos() + 0.1 * noise.next(),
        _ => 0.0,
    }
}

#[async_trait]
impl Device for SimDevice {
    fn descriptor(&self) -> &DeviceDescriptor {
        &self.descriptor
    }

    fn info(&self) -> &DeviceInfo {
        &self.info
    }

    fn channels(&self) -> &[ChannelInfo] {
        &self.channels
    }

    async fn start(&mut self, config: &AcquisitionConfig) -> Result<SampleStream> {
        self.stop().await?;
        let channels = self.resolve_channels(config)?;
        let period = self.resolve_period(config, &channels);
        let (tx, rx) = mpsc::channel(SAMPLE_CHANNEL_CAPACITY);
        let (stop_tx, mut stop_rx) = oneshot::channel();
        self.stop = Some(stop_tx);

        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(period);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Burst);
            let mut noise = Noise(0x5eed);
            let mut index = 0u64;
            loop {
                tokio::select! {
                    _ = &mut stop_rx => break,
                    _ = ticker.tick() => {
                        let time = index as f64 * period.as_secs_f64();
                        for &ch in &channels {
                            let value = simulate(ch, time, &mut noise);
                            if tx.send(Sample { channel: ch, index, time, value }).await.is_err() {
                                return;
                            }
                        }
                        index += 1;
                    }
                }
            }
        });
        Ok(rx)
    }

    async fn stop(&mut self) -> Result<()> {
        if let Some(s) = self.stop.take() {
            let _ = s.send(());
        }
        Ok(())
    }

    async fn close(&mut self) -> Result<()> {
        self.stop().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Registry;
    use std::sync::Arc;

    #[tokio::test(start_paused = true)]
    async fn produces_samples() {
        let reg = Registry::new().with(Arc::new(SimDriver));
        let list = reg.scan(Duration::from_millis(1)).await;
        assert_eq!(list.len(), 1);
        let mut dev = reg.open(&list[0]).await.unwrap();
        let cfg = AcquisitionConfig {
            period: Some(Duration::from_millis(10)),
            channels: vec![1, 2],
        };
        let mut rx = dev.start(&cfg).await.unwrap();
        let mut got = Vec::new();
        while got.len() < 6 {
            got.push(rx.recv().await.unwrap());
        }
        assert_eq!(got[0].channel, 1);
        assert_eq!(got[1].channel, 2);
        assert_eq!(got[2].index, 1);
        assert!((got[2].time - 0.01).abs() < 1e-12);
        dev.stop().await.unwrap();
        while rx.recv().await.is_some() {}
    }

    #[tokio::test]
    async fn rejects_unknown_channel() {
        let mut dev = SimDevice::new();
        let cfg = AcquisitionConfig {
            period: None,
            channels: vec![9],
        };
        assert!(dev.start(&cfg).await.is_err());
    }
}
