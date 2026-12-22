//! Driver logic for the oldest multi-channel interface (text commands):
//! four analog and two ultrasonic inputs, over USB bulk or serial.
//!
//! The interface identifies its sensors itself and sends calibrated values.
//! Inputs without an identified sensor deliver the voltage.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use messbar_core::{
    AcquisitionConfig, ChannelInfo, Device, DeviceDescriptor, DeviceInfo, Error, Result, Sample,
    SampleStream, TransportKind, SAMPLE_CHANNEL_CAPACITY,
};
use messbar_proto::cmdlist::{self, operation, Reassembler, Reply};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::link::{OpenLink, PacketLink};

const ANSWER_TIMEOUT: Duration = Duration::from_millis(1500);
/// Attempts to wake the interface up.
const WAKE_ATTEMPTS: u32 = 3;

const ANALOG: std::ops::RangeInclusive<u8> = 1..=4;
const SONIC: [u8; 2] = [11, 12];
/// Channel number offset of the ±10 V variant of the analog inputs.
const TEN_VOLT: u8 = 30;

/// Our channel number → input and operation of the interface.
fn hardware(channel: u8) -> (u8, u8) {
    match channel {
        c if SONIC.contains(&c) => (c, operation::METRES),
        c if c > TEN_VOLT => (c - TEN_VOLT, operation::TEN_VOLT),
        c => (c, operation::AUTO),
    }
}

struct Sink {
    tx: mpsc::Sender<Sample>,
    /// Channels in the order the interface reports them.
    channels: Vec<u8>,
    index: u64,
    time: f64,
}

type SharedSink = Arc<Mutex<Option<Sink>>>;

pub struct CmdListDevice {
    descriptor: DeviceDescriptor,
    info: DeviceInfo,
    channels: Vec<ChannelInfo>,
    /// Sensor names found when opening, by analog input.
    sensors: [Option<String>; 4],
    link: Arc<dyn PacketLink>,
    replies: mpsc::Receiver<Reply>,
    sink: SharedSink,
    reader: JoinHandle<()>,
    collecting: bool,
}

async fn reader(
    mut incoming: mpsc::Receiver<Vec<u8>>,
    replies: mpsc::Sender<Reply>,
    sink: SharedSink,
) {
    let mut r = Reassembler::default();
    while let Some(chunk) = incoming.recv().await {
        for reply in r.push(&chunk) {
            let mut guard = sink.lock().unwrap();
            match (guard.as_mut(), reply) {
                (Some(s), Reply::List(v)) if v.len() == s.channels.len() + 1 => {
                    // The last value is the time since the previous sample.
                    if s.index > 0 {
                        s.time += v[v.len() - 1].max(0.0);
                    }
                    for (&channel, &value) in s.channels.iter().zip(&v) {
                        let _ = s.tx.try_send(Sample {
                            channel,
                            index: s.index,
                            time: s.time,
                            value,
                        });
                    }
                    s.index += 1;
                }
                (_, reply) => {
                    let _ = replies.try_send(reply);
                }
            }
        }
    }
    sink.lock().unwrap().take();
}

impl CmdListDevice {
    pub async fn open(descriptor: DeviceDescriptor, opened: OpenLink) -> Result<Self> {
        let opened = crate::trace::wrap(&descriptor, opened);
        let (tx, replies) = mpsc::channel(64);
        let sink = SharedSink::default();
        let mut dev = Self {
            info: DeviceInfo {
                name: descriptor.name.clone(),
                ..Default::default()
            },
            descriptor,
            channels: Vec::new(),
            sensors: Default::default(),
            link: opened.link,
            replies,
            reader: tokio::spawn(reader(opened.incoming, tx, Arc::clone(&sink))),
            sink,
            collecting: false,
        };
        if let Err(e) = dev.handshake().await {
            let _ = dev.link.close().await;
            return Err(e);
        }
        Ok(dev)
    }

    async fn send(&self, command: &str) -> Result<()> {
        self.link.send(command.as_bytes()).await
    }

    /// Send a request and wait for the first answer `pick` accepts.
    async fn ask<T>(&mut self, request: &str, pick: impl Fn(Reply) -> Option<T>) -> Result<T> {
        while self.replies.try_recv().is_ok() {}
        self.send(request).await?;
        let wait = async {
            loop {
                let r = self.replies.recv().await.ok_or(Error::Closed)?;
                if let Some(v) = pick(r) {
                    return Ok(v);
                }
            }
        };
        tokio::time::timeout(ANSWER_TIMEOUT, wait)
            .await
            .unwrap_or_else(|_| {
                Err(Error::Timeout(
                    ANSWER_TIMEOUT,
                    format!("Antwort auf {}", request.trim()),
                ))
            })
    }

    async fn status(&mut self) -> Result<cmdlist::Status> {
        self.ask(cmdlist::REQUEST_STATUS, |r| match r {
            Reply::List(l) => cmdlist::parse_status(&l),
            _ => None,
        })
        .await
    }

    /// Stop everything and wait until the interface responds again.
    async fn reset(&mut self) -> Result<cmdlist::Status> {
        let mut result = Err(Error::Closed);
        for _ in 0..WAKE_ATTEMPTS {
            self.send(cmdlist::WAKE).await?;
            self.send(cmdlist::ABORT).await?;
            self.send(cmdlist::RESET).await?;
            result = self.status().await;
            if !matches!(result, Err(Error::Timeout(..))) {
                break;
            }
        }
        result
    }

    async fn sensor_name(&mut self, input: u8) -> Option<String> {
        self.ask(&cmdlist::request_name(input), |r| match r {
            Reply::Text(t) => Some(t),
            _ => None,
        })
        .await
        .ok()
        .filter(|n| !n.is_empty())
    }

    async fn handshake(&mut self) -> Result<()> {
        self.info.firmware = Some(self.reset().await?.firmware);
        // Serial lines carry about 3800 characters per second.
        let min_period = Duration::from_millis(match self.descriptor.transport {
            TransportKind::Serial => 50,
            _ => 10,
        });
        let base = |number, name: String, unit: &str, range| ChannelInfo {
            number,
            name,
            unit: unit.into(),
            default_enabled: false,
            min_period,
            typical_period: Duration::from_millis(100),
            exclusive_with: Vec::new(),
            range,
            uncertainty: None,
        };
        for input in ANALOG {
            self.send(&cmdlist::setup_channel(input, operation::AUTO))
                .await?;
            let name = self.sensor_name(input).await;
            let mut c = match &name {
                Some(raw) => {
                    let setup = self
                        .ask(&cmdlist::request_setup(input), |r| match r {
                            Reply::List(l) => cmdlist::parse_setup(&l),
                            _ => None,
                        })
                        .await
                        .ok();
                    let (name, unit) = cmdlist::split_name(raw);
                    let mut c = base(
                        input,
                        format!("Eingang {input}: {name}"),
                        &unit,
                        setup.and_then(|s| s.range),
                    );
                    c.default_enabled = true;
                    c
                }
                None => base(
                    input,
                    format!("Eingang {input}: Spannung 0…5 V"),
                    "V",
                    Some((0.0, 5.0)),
                ),
            };
            c.exclusive_with = vec![input + TEN_VOLT];
            self.channels.push(c);
            self.sensors[input as usize - 1] = name;
        }
        if self.sensors.iter().all(Option::is_none) {
            self.channels[0].default_enabled = true;
        }
        for input in ANALOG {
            let mut c = base(
                input + TEN_VOLT,
                format!("Eingang {input}: Spannung ±10 V"),
                "V",
                Some((-10.0, 10.0)),
            );
            c.exclusive_with = vec![input];
            self.channels.push(c);
        }
        for (i, input) in SONIC.into_iter().enumerate() {
            let mut c = base(input, format!("Abstand {}", i + 1), "m", Some((0.0, 6.0)));
            c.min_period = Duration::from_millis(50);
            self.channels.push(c);
        }
        self.reset().await.map(|_| ())
    }
}

#[async_trait]
impl Device for CmdListDevice {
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
        let mut channels = self.resolve_channels(config)?;
        // The interface reports in ascending order of its inputs.
        channels.sort_by_key(|&c| hardware(c).0);
        channels.dedup();
        let period = self.resolve_period(config, &channels);
        self.sink.lock().unwrap().take();
        self.collecting = false;
        self.reset().await?;
        for &c in &channels {
            let (input, op) = hardware(c);
            self.send(&cmdlist::setup_channel(input, op)).await?;
            if op == operation::AUTO {
                // The interface would silently switch to another calibration.
                let known = self.sensors[input as usize - 1].clone();
                if self.sensor_name(input).await != known {
                    return Err(Error::Config(format!(
                        "der Sensor an Eingang {input} wurde gewechselt – bitte das Gerät trennen und neu verbinden"
                    )));
                }
            }
        }
        let error = self.status().await?.error;
        if error != 0 {
            return Err(Error::Config(format!(
                "{} (Fehler {error})",
                cmdlist::error_text(error)
            )));
        }
        let (tx, rx) = mpsc::channel(SAMPLE_CHANNEL_CAPACITY);
        *self.sink.lock().unwrap() = Some(Sink {
            tx,
            channels,
            index: 0,
            time: 0.0,
        });
        if let Err(e) = self
            .send(&cmdlist::start_realtime(period.as_secs_f64()))
            .await
        {
            self.sink.lock().unwrap().take();
            return Err(e);
        }
        self.collecting = true;
        Ok(rx)
    }

    async fn stop(&mut self) -> Result<()> {
        self.sink.lock().unwrap().take();
        if std::mem::take(&mut self.collecting) {
            self.reset().await?;
        }
        Ok(())
    }

    async fn close(&mut self) -> Result<()> {
        let _ = self.stop().await;
        let r = self.link.close().await;
        self.reader.abort();
        r
    }
}

impl Drop for CmdListDevice {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

#[cfg(feature = "usb")]
pub use usb::CmdListUsbDriver;

#[cfg(feature = "usb")]
mod usb {
    use super::*;
    use crate::bulk;
    use messbar_core::Driver;
    use messbar_proto::{catalog, gdx::USB_VID};

    pub const DRIVER_ID: &str = "cmdlist-usb";

    #[derive(Debug, Default)]
    pub struct CmdListUsbDriver;

    #[async_trait]
    impl Driver for CmdListUsbDriver {
        fn id(&self) -> &'static str {
            DRIVER_ID
        }

        fn description(&self) -> &'static str {
            "Älteres Mehrkanal-Interface (USB)"
        }

        async fn scan(&self, _timeout: Duration) -> Result<Vec<DeviceDescriptor>> {
            let fallback = catalog::find(USB_VID, cmdlist::USB_PID).map_or("", |d| d.name);
            Ok(bulk::list(USB_VID, cmdlist::USB_PID)
                .await?
                .into_iter()
                .map(|e| DeviceDescriptor {
                    id: format!("{DRIVER_ID}:{}", e.address),
                    driver: DRIVER_ID,
                    name: e.product.unwrap_or_else(|| fallback.into()),
                    transport: TransportKind::Usb,
                    rssi: None,
                })
                .collect())
        }

        async fn open(&self, d: &DeviceDescriptor) -> Result<Box<dyn Device>> {
            let link = bulk::open(USB_VID, cmdlist::USB_PID, d.address()).await?;
            Ok(Box::new(CmdListDevice::open(d.clone(), link).await?))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    struct FakeInterface {
        to_host: Mutex<Option<mpsc::Sender<Vec<u8>>>>,
        sent: Mutex<Vec<String>>,
        /// Name of the sensor at input 2, the others are empty.
        sensor: Mutex<String>,
        /// The first commands are lost, as with a sleeping interface.
        asleep: AtomicBool,
        error: u16,
    }

    impl FakeInterface {
        fn list(values: &[f64]) -> String {
            let v: Vec<String> = values.iter().map(|v| format!("{v:+.5E}")).collect();
            format!("{{ {} }}\r\n", v.join(", "))
        }

        fn answer(&self, command: &str) -> Option<String> {
            let mut status = [0.0; cmdlist::STATUS_LEN];
            (status[0], status[1], status[3]) = (6.26, self.error as f64, 8888.0);
            Some(match command {
                "s{7}" => Self::list(&status),
                "s{116,2}" => format!("\"{} \"\r\n", self.sensor.lock().unwrap()),
                "s{115,2}" => Self::list(&[
                    4.0, 4.0, 80.0, 110.0, 5.0, 600.0, 180.0, 14.0, 1.0, 0.0, 81.952, 7.8, 0.0,
                    2.0, 0.0,
                ]),
                c if c.starts_with("s{116,") => "\" \"\r\n".into(),
                c if c.starts_with("s{3,") => {
                    Self::list(&[101.3, 0.1]) + &Self::list(&[101.4, 0.11])
                }
                _ => return None,
            })
        }
    }

    #[async_trait]
    impl PacketLink for FakeInterface {
        async fn send(&self, p: &[u8]) -> Result<()> {
            let text = std::str::from_utf8(p).unwrap().trim().to_string();
            self.sent.lock().unwrap().push(text.clone());
            if self.asleep.load(Ordering::SeqCst) {
                // Awake after the first complete attempt.
                if text == "s{7}" {
                    self.asleep.store(false, Ordering::SeqCst);
                }
                return Ok(());
            }
            if let Some(a) = self.answer(&text) {
                let mut bytes = a.into_bytes();
                bytes.resize(bytes.len().next_multiple_of(64), b'x');
                let tx = self.to_host.lock().unwrap().clone().ok_or(Error::Closed)?;
                for c in bytes.chunks(64) {
                    tx.send(c.to_vec()).await.unwrap();
                }
            }
            Ok(())
        }
        async fn close(&self) -> Result<()> {
            self.to_host.lock().unwrap().take();
            Ok(())
        }
    }

    async fn open(asleep: bool, error: u16) -> (Result<CmdListDevice>, Arc<FakeInterface>) {
        let (tx, incoming) = mpsc::channel(64);
        let fake = Arc::new(FakeInterface {
            to_host: Mutex::new(Some(tx)),
            sent: Mutex::default(),
            sensor: Mutex::new("BAROMETER(KPA)".into()),
            asleep: asleep.into(),
            error,
        });
        let descriptor = DeviceDescriptor {
            id: "test:1".into(),
            driver: "test",
            name: "Test".into(),
            transport: TransportKind::Usb,
            rssi: None,
        };
        let link = OpenLink {
            link: fake.clone(),
            incoming,
        };
        (CmdListDevice::open(descriptor, link).await, fake)
    }

    #[tokio::test(start_paused = true)]
    async fn identified_sensor_is_measured() {
        let (dev, fake) = open(true, 0).await;
        let mut dev = dev.unwrap();
        assert_eq!(dev.info().firmware.as_deref(), Some("6.26000"));
        let c = dev.channel(2).unwrap();
        assert_eq!(
            (c.name.as_str(), c.unit.as_str(), c.range),
            ("Eingang 2: Barometer", "kPa", Some((80.0, 110.0)))
        );
        assert!(!dev.channel(1).unwrap().default_enabled);

        let mut rx = dev.start(&AcquisitionConfig::default()).await.unwrap();
        assert_eq!(
            fake.sent.lock().unwrap().last().unwrap(),
            "s{3,0.1000,-1,0}"
        );
        let (a, b) = (rx.recv().await.unwrap(), rx.recv().await.unwrap());
        assert_eq!((a.channel, a.index, a.time, a.value), (2, 0, 0.0, 101.3));
        assert_eq!((b.index, b.time, b.value), (1, 0.11, 101.4));

        dev.stop().await.unwrap();
        assert!(rx.recv().await.is_none());
        let sent = fake.sent.lock().unwrap().clone();
        assert_eq!(sent[sent.len() - 3..], ["s{6,0}", "s{0}", "s{7}"]);
    }

    #[tokio::test(start_paused = true)]
    async fn swapped_sensor_and_errors_are_reported() {
        let (dev, fake) = open(false, 0).await;
        let mut dev = dev.unwrap();
        *fake.sensor.lock().unwrap() = "PH".into();
        let e = dev.start(&AcquisitionConfig::default()).await.unwrap_err();
        assert!(e.to_string().contains("gewechselt"), "{e}");
        // The bare voltage input does not care.
        let config = AcquisitionConfig {
            period: None,
            channels: vec![32],
        };
        dev.start(&config).await.unwrap();
        assert!(fake.sent.lock().unwrap().contains(&"s{1,2,2}".to_string()));

        let (dev, _) = open(false, 32).await;
        let e = dev
            .unwrap()
            .start(&AcquisitionConfig::default())
            .await
            .unwrap_err();
        assert!(e.to_string().contains("Fehler 32"), "{e}");
    }

    #[tokio::test(start_paused = true)]
    async fn silence_is_a_timeout() {
        let (tx, incoming) = mpsc::channel(1);
        struct Silent(#[allow(dead_code)] mpsc::Sender<Vec<u8>>);
        #[async_trait]
        impl PacketLink for Silent {
            async fn send(&self, _p: &[u8]) -> Result<()> {
                Ok(())
            }
            async fn close(&self) -> Result<()> {
                Ok(())
            }
        }
        let descriptor = DeviceDescriptor {
            id: "test:1".into(),
            driver: "test",
            name: "Test".into(),
            transport: TransportKind::Serial,
            rssi: None,
        };
        let link = OpenLink {
            link: Arc::new(Silent(tx)),
            incoming,
        };
        let e = CmdListDevice::open(descriptor, link).await.err().unwrap();
        assert!(matches!(e, Error::Timeout(..)));
    }
}
