//! The measuring station: owns at most one open device, records its samples
//! and broadcasts state changes and live values to all connected clients
//! (e.g. the teacher's laptop and the projector at the same time).

use std::sync::{Arc, Mutex, RwLock};
use std::time::Duration;

use messbar_core::{
    AcquisitionConfig, ChannelInfo, Device, DeviceDescriptor, DeviceInfo, Error, Recording,
    Registry, Result, Sample, SampleStream,
};
use messbar_drivers::trace;
use serde::Serialize;
use tokio::sync::{broadcast, mpsc, oneshot};

const SCAN_FOR_OPEN: Duration = Duration::from_secs(3);
const FLUSH_EVERY: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, Default, Serialize)]
pub struct Status {
    /// Opened device, if any.
    pub device: Option<ConnectedDevice>,
    pub running: bool,
    /// Channels and period of the current/last run.
    pub active_channels: Vec<u8>,
    pub period: Option<f64>,
    /// Channels of the current recording. The device may have changed since.
    pub recorded: Vec<ChannelInfo>,
    /// Number of rows in the current recording.
    pub rows: usize,
    pub last_error: Option<String>,
    /// Diagnostic recording of the raw device traffic is running.
    pub trace: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ConnectedDevice {
    pub descriptor: DeviceDescriptor,
    pub info: DeviceInfo,
    pub channels: Vec<ChannelInfo>,
}

/// Messages to clients.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum Event {
    Status(Box<Status>),
    /// Batched samples as `[channel, index, time, value]`.
    Samples {
        data: Vec<(u8, u64, f64, f64)>,
    },
    Cleared,
    /// The library changed: lists have to be read again.
    Library,
    /// Members of the group of stations (see [`crate::mesh`]).
    Verbund(Box<crate::mesh::Overview>),
}

enum Cmd {
    Connect(String, oneshot::Sender<Result<()>>),
    Disconnect(oneshot::Sender<Result<()>>),
    Start(AcquisitionConfig, oneshot::Sender<Result<()>>),
    Stop(oneshot::Sender<Result<()>>),
}

#[derive(Clone)]
pub struct Station {
    registry: Registry,
    cmd: mpsc::Sender<Cmd>,
    events: broadcast::Sender<Event>,
    status: Arc<RwLock<Status>>,
    recording: Arc<Mutex<Recording>>,
    last_scan: Arc<Mutex<Vec<DeviceDescriptor>>>,
}

impl Station {
    pub fn new(registry: Registry) -> Self {
        let (cmd, rx) = mpsc::channel(16);
        let (events, _) = broadcast::channel(512);
        let station = Self {
            registry,
            cmd,
            events,
            status: Arc::default(),
            recording: Arc::default(),
            last_scan: Arc::default(),
        };
        tokio::spawn(actor(station.clone(), rx));
        station
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    pub fn library_changed(&self) {
        let _ = self.events.send(Event::Library);
    }

    pub fn status(&self) -> Status {
        let mut s = self.status.read().unwrap().clone();
        s.trace = trace::is_active();
        s
    }

    /// Start or end the diagnostic recording (see [`messbar_drivers::trace`]).
    pub fn set_trace(&self, on: bool) -> std::io::Result<()> {
        if on && !trace::is_active() {
            trace::start(None)?;
        } else if !on {
            trace::stop();
        }
        self.update(|_| {});
        Ok(())
    }

    /// Samples recorded so far, for clients joining late.
    pub fn snapshot(&self) -> Vec<(u8, u64, f64, f64)> {
        let rec = self.recording.lock().unwrap();
        let mut out = Vec::new();
        for c in rec.channels() {
            for (i, &(t, v)) in rec.series(c.number).iter().enumerate() {
                out.push((c.number, i as u64, t, v));
            }
        }
        out
    }

    /// Up to `max` values of a channel, starting with number `from`.
    pub fn values(&self, channel: u8, from: usize, max: usize) -> Vec<f64> {
        let rec = self.recording.lock().unwrap();
        let s = rec.series(channel);
        let from = from.min(s.len());
        let to = s.len().min(from + max);
        s[from..to].iter().map(|p| p.1).collect()
    }

    pub fn csv(&self, opt: messbar_core::CsvOptions) -> Vec<u8> {
        let mut out = Vec::new();
        let _ = self.recording.lock().unwrap().write_csv(&mut out, opt);
        out
    }

    pub async fn scan(&self, timeout: Duration) -> Vec<DeviceDescriptor> {
        let list = self.registry.scan(timeout).await;
        let ids: Vec<&str> = list.iter().map(|d| d.id.as_str()).collect();
        trace::note(&format!("Gerätesuche: {} gefunden {ids:?}", list.len()));
        *self.last_scan.lock().unwrap() = list.clone();
        list
    }

    async fn call(&self, make: impl FnOnce(oneshot::Sender<Result<()>>) -> Cmd) -> Result<()> {
        let (tx, rx) = oneshot::channel();
        self.cmd.send(make(tx)).await.map_err(|_| Error::Closed)?;
        rx.await.map_err(|_| Error::Closed)?
    }

    pub async fn connect(&self, id: String) -> Result<()> {
        self.call(|tx| Cmd::Connect(id, tx)).await
    }
    pub async fn disconnect(&self) -> Result<()> {
        self.call(Cmd::Disconnect).await
    }
    pub async fn start(&self, config: AcquisitionConfig) -> Result<()> {
        self.call(|tx| Cmd::Start(config, tx)).await
    }
    pub async fn stop(&self) -> Result<()> {
        self.call(Cmd::Stop).await
    }

    fn send_batch(&self, batch: &mut Vec<(u8, u64, f64, f64)>) {
        if !batch.is_empty() {
            let _ = self.events.send(Event::Samples {
                data: std::mem::take(batch),
            });
            let rows = self.recording.lock().unwrap().len();
            self.status.write().unwrap().rows = rows;
        }
    }

    fn update(&self, f: impl FnOnce(&mut Status)) {
        let status = {
            let mut s = self.status.write().unwrap();
            let before = s.last_error.clone();
            f(&mut s);
            {
                let rec = self.recording.lock().unwrap();
                s.rows = rec.len();
                s.recorded = rec.channels().to_vec();
            }
            s.trace = trace::is_active();
            if s.last_error != before {
                if let Some(e) = &s.last_error {
                    trace::note(&format!("Fehler: {e}"));
                }
            }
            s.clone()
        };
        let _ = self.events.send(Event::Status(Box::new(status)));
    }
}

async fn next_sample(stream: &mut Option<SampleStream>) -> Option<Sample> {
    match stream {
        Some(rx) => rx.recv().await,
        None => std::future::pending().await,
    }
}

async fn actor(st: Station, mut rx: mpsc::Receiver<Cmd>) {
    let mut device: Option<Box<dyn Device>> = None;
    let mut stream: Option<SampleStream> = None;
    let mut batch = Vec::new();
    let mut flush = tokio::time::interval(FLUSH_EVERY);

    loop {
        tokio::select! {
            cmd = rx.recv() => {
                let Some(cmd) = cmd else { break };
                // Values of the old run must not follow the "cleared" of a new one.
                st.send_batch(&mut batch);
                handle(&st, cmd, &mut device, &mut stream).await;
            }
            sample = next_sample(&mut stream) => match sample {
                Some(s) => {
                    st.recording.lock().unwrap().push(s);
                    batch.push((s.channel, s.index, s.time, s.value));
                }
                None => {
                    // Device stopped on its own or disconnected.
                    stream = None;
                    st.update(|s| s.running = false);
                }
            },
            _ = flush.tick() => {
                st.send_batch(&mut batch);
            }
        }
    }
    if let Some(mut d) = device {
        let _ = d.close().await;
    }
}

async fn handle(
    st: &Station,
    cmd: Cmd,
    device: &mut Option<Box<dyn Device>>,
    stream: &mut Option<SampleStream>,
) {
    let report = |r: &Result<()>| {
        let err = r.as_ref().err().map(ToString::to_string);
        st.update(|s| s.last_error = err);
    };
    match cmd {
        Cmd::Connect(id, reply) => {
            if let Some(mut old) = device.take() {
                *stream = None;
                let _ = old.close().await;
            }
            let known = st
                .last_scan
                .lock()
                .unwrap()
                .iter()
                .find(|d| d.id == id)
                .cloned();
            let opened = match known {
                Some(desc) => st.registry.open(&desc).await,
                None => st.registry.open_id(&id, SCAN_FOR_OPEN).await,
            };
            let r = opened.map(|d| {
                let connected = ConnectedDevice {
                    descriptor: d.descriptor().clone(),
                    info: d.info().clone(),
                    channels: d.channels().to_vec(),
                };
                *device = Some(d);
                st.update(|s| {
                    *s = Status {
                        device: Some(connected),
                        ..Default::default()
                    };
                });
            });
            report(&r);
            let _ = reply.send(r);
        }
        Cmd::Disconnect(reply) => {
            *stream = None;
            let r = match device.take() {
                Some(mut d) => d.close().await,
                None => Ok(()),
            };
            st.update(|s| {
                s.device = None;
                s.running = false;
            });
            let _ = reply.send(r);
        }
        Cmd::Start(config, reply) => {
            let r = match device.as_mut() {
                None => Err(Error::Config("kein Gerät verbunden".into())),
                Some(d) => {
                    let started = async {
                        let channels = d.resolve_channels(&config)?;
                        let period = d.resolve_period(&config, &channels);
                        let rx = d.start(&config).await?;
                        Ok::<_, Error>((channels, period, rx))
                    }
                    .await;
                    started.map(|(channels, period, rx)| {
                        let infos = d
                            .channels()
                            .iter()
                            .filter(|c| channels.contains(&c.number))
                            .cloned()
                            .collect();
                        *st.recording.lock().unwrap() = Recording::new(infos);
                        let _ = st.events.send(Event::Cleared);
                        *stream = Some(rx);
                        st.update(|s| {
                            s.running = true;
                            s.active_channels = channels;
                            s.period = Some(period.as_secs_f64());
                        });
                    })
                }
            };
            report(&r);
            let _ = reply.send(r);
        }
        Cmd::Stop(reply) => {
            let r = match device.as_mut() {
                Some(d) => d.stop().await,
                None => Ok(()),
            };
            // Keep the stream until it drains, so the last values arrive.
            st.update(|s| s.running = false);
            report(&r);
            let _ = reply.send(r);
        }
    }
}
