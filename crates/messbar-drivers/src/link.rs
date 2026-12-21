use std::sync::Arc;

use async_trait::async_trait;
use messbar_core::Result;
use tokio::sync::mpsc;

/// A byte pipe to a device. Implementations take care of transport specific
/// chunking and framing; received chunks arrive on [`OpenLink::incoming`].
#[async_trait]
pub trait PacketLink: Send + Sync {
    /// Send one protocol packet (split into transport chunks as needed).
    async fn send(&self, packet: &[u8]) -> Result<()>;
    /// Disconnect. Ends the incoming stream.
    async fn close(&self) -> Result<()>;
}

/// A freshly opened link and the stream of received chunks.
pub struct OpenLink {
    pub link: Arc<dyn PacketLink>,
    pub incoming: mpsc::Receiver<Vec<u8>>,
}

/// Capacity of the incoming chunk queue.
pub const INCOMING_CAPACITY: usize = 1024;
