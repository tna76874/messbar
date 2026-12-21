use std::fmt;
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// How a device is attached.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TransportKind {
    Usb,
    Bluetooth,
    Serial,
    Network,
    Simulated,
}

impl fmt::Display for TransportKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            TransportKind::Usb => "USB",
            TransportKind::Bluetooth => "Bluetooth",
            TransportKind::Serial => "Seriell",
            TransportKind::Network => "Netzwerk",
            TransportKind::Simulated => "Simulation",
        })
    }
}

/// Result of a scan: enough information to show the device in a list and to
/// open it later via [`crate::Registry::open`].
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DeviceDescriptor {
    /// Globally unique id, always `"<driver-id>:<driver-specific-address>"`.
    pub id: String,
    /// Id of the driver that produced this descriptor.
    pub driver: &'static str,
    /// Human readable name as reported by the device or the OS.
    pub name: String,
    pub transport: TransportKind,
    /// Signal strength for wireless devices (dBm), if known.
    pub rssi: Option<i16>,
}

impl DeviceDescriptor {
    /// The driver specific part of [`Self::id`].
    pub fn address(&self) -> &str {
        self.id.split_once(':').map(|(_, a)| a).unwrap_or("")
    }
}

/// Static information read from an opened device.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub name: String,
    /// Manufacturer order code / model designation, if available.
    pub model: Option<String>,
    pub serial: Option<String>,
    pub firmware: Option<String>,
    pub battery_percent: Option<u8>,
}

/// One measurement channel (one physical quantity) of a device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChannelInfo {
    /// Channel number as used by the device. Unique per device.
    pub number: u8,
    pub name: String,
    pub unit: String,
    /// Enabled when the user does not choose channels explicitly.
    pub default_enabled: bool,
    #[serde(with = "crate::serde_secs")]
    pub min_period: Duration,
    #[serde(with = "crate::serde_secs")]
    pub typical_period: Duration,
    /// Channels that cannot be measured at the same time as this one.
    pub exclusive_with: Vec<u8>,
    /// Nominal measurement range `(min, max)` in [`Self::unit`].
    pub range: Option<(f64, f64)>,
    /// Absolute uncertainty in [`Self::unit`].
    pub uncertainty: Option<f64>,
}

impl ChannelInfo {
    /// Label for tables and plot legends, e.g. `"Temperatur (°C)"`.
    pub fn label(&self) -> String {
        if self.unit.is_empty() {
            self.name.clone()
        } else {
            format!("{} ({})", self.name, self.unit)
        }
    }
}

/// What to measure and how fast.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AcquisitionConfig {
    /// Sampling period. `None` = let the device choose a sensible default.
    #[serde(default, with = "crate::serde_secs::option")]
    pub period: Option<Duration>,
    /// Channel numbers. Empty = the device's default channels.
    #[serde(default)]
    pub channels: Vec<u8>,
}

/// A single measured value.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Sample {
    pub channel: u8,
    /// Running index of this channel's samples since start, beginning at 0.
    pub index: u64,
    /// Time since start of acquisition in seconds (`index * period`).
    pub time: f64,
    pub value: f64,
}
