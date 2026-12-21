//! Core abstractions shared by all drivers and front-ends.
//!
//! A *driver* knows how to find and open one family of measurement
//! interfaces. Opening yields a [`Device`], which exposes its measurement
//! channels and produces a stream of [`Sample`]s while acquiring.
//!
//! Front-ends (CLI, GUI, future web/network services) only talk to these
//! traits and never to a concrete protocol.

mod device;
mod error;
mod recording;
pub mod serde_secs;
pub mod sim;
mod types;

pub use device::{Device, Driver, Registry, SampleStream, SAMPLE_CHANNEL_CAPACITY};
pub use error::{Error, Result};
pub use recording::{CsvOptions, Recording};
pub use types::{
    AcquisitionConfig, ChannelInfo, DeviceDescriptor, DeviceInfo, Sample, TransportKind,
};
