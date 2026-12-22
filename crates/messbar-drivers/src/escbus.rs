//! Driver logic for cascadable measuring modules with addressed commands.
//!
//! The host asks for every value, so the driver polls the selected inputs.
//! Measuring ranges are chosen automatically. Sensor boxes are reported by
//! type; their value is the bare voltage at the sensor socket because the
//! conversion of the individual boxes is not part of the public protocol
//! description.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use messbar_core::{
    AcquisitionConfig, ChannelInfo, Device, DeviceDescriptor, DeviceInfo, Error, Result, Sample,
    SampleStream, SAMPLE_CHANNEL_CAPACITY,
};
use messbar_proto::escbus::{self, cmd, ranges, AutoRange, Module, Outcome, Range};
use tokio::sync::{mpsc, Mutex};
use tokio::task::JoinHandle;
use tokio::time::{Instant, MissedTickBehavior};

use crate::link::{OpenLink, PacketLink};

/// The specification asks for 100 ms; adapters and drivers add latency.
const ANSWER_TIMEOUT: Duration = Duration::from_millis(escbus::TIMEOUT_MS + 100);
const MIN_PERIOD: Duration = Duration::from_millis(50);
/// Settling time after a range change.
const SETTLE: Duration = Duration::from_millis(5);
/// Channel numbers: `module * CHANNELS_PER_MODULE + input`.
const CHANNELS_PER_MODULE: u8 = 8;
/// Unanswered requests in a row until the connection counts as lost.
const MAX_FAILURES: u32 = 10;

struct Bus {
    link: Arc<dyn PacketLink>,
    incoming: Mutex<mpsc::Receiver<Vec<u8>>>,
    /// USB report size, `None` for a plain byte stream.
    report_len: Option<usize>,
}

impl Bus {
    /// Send a command and wait for `len` answer bytes.
    async fn request(
        &self,
        address: u8,
        command: u8,
        params: &[u8],
        len: usize,
    ) -> Result<Vec<u8>> {
        let mut incoming = self.incoming.lock().await;
        // Late answers to an earlier command that timed out.
        while incoming.try_recv().is_ok() {}
        let bytes = escbus::command(address, command, params);
        match self.report_len {
            Some(n) => {
                for r in escbus::reports(&bytes, n) {
                    self.link.send(&r).await?;
                }
            }
            None => self.link.send(&bytes).await?,
        }
        let collect = async {
            let mut answer = Vec::with_capacity(len);
            while answer.len() < len {
                let chunk = incoming.recv().await.ok_or(Error::Closed)?;
                answer.extend_from_slice(match self.report_len {
                    Some(n) => escbus::report_data(&chunk, n),
                    None => &chunk,
                });
                if answer.first() == Some(&0) {
                    return Err(Error::Protocol(format!("Befehl {command} abgelehnt")));
                }
            }
            answer.truncate(len);
            Ok(answer)
        };
        tokio::time::timeout(ANSWER_TIMEOUT, collect)
            .await
            .unwrap_or_else(|_| {
                Err(Error::Timeout(
                    ANSWER_TIMEOUT,
                    format!("Antwort auf Befehl {command}"),
                ))
            })
    }
}

/// What to poll for a channel.
#[derive(Debug, Clone)]
struct Input {
    channel: u8,
    address: u8,
    command: u8,
    range: AutoRange,
}

pub struct EscBusDevice {
    descriptor: DeviceDescriptor,
    info: DeviceInfo,
    channels: Vec<ChannelInfo>,
    inputs: Vec<Input>,
    bus: Arc<Bus>,
    task: Option<JoinHandle<()>>,
}

impl EscBusDevice {
    /// `report_len`: USB report size, `None` on serial lines.
    pub async fn open(
        descriptor: DeviceDescriptor,
        report_len: Option<usize>,
        opened: OpenLink,
    ) -> Result<Self> {
        let opened = crate::trace::wrap(&descriptor, opened);
        let mut dev = Self {
            info: DeviceInfo {
                name: descriptor.name.clone(),
                ..Default::default()
            },
            descriptor,
            channels: Vec::new(),
            inputs: Vec::new(),
            bus: Arc::new(Bus {
                link: opened.link,
                incoming: Mutex::new(opened.incoming),
                report_len,
            }),
            task: None,
        };
        if let Err(e) = dev.discover().await {
            let _ = dev.bus.link.close().await;
            return Err(e);
        }
        Ok(dev)
    }

    /// Find all modules of the cascade and their inputs.
    async fn discover(&mut self) -> Result<()> {
        let mut names = Vec::new();
        for (i, &address) in escbus::ADDRESSES.iter().enumerate() {
            let hardware = match self.bus.request(address, cmd::GET_HARDWARE, &[], 3).await {
                Ok(h) => h,
                // Modules are numbered without gaps.
                Err(Error::Timeout(..)) if i > 0 => break,
                Err(e) => return Err(e),
            };
            let module = Module::from_code(hardware[1]);
            names.push(module.name());
            if i == 0 {
                if let Ok(v) = self.bus.request(address, cmd::GET_FIRMWARE, &[], 3).await {
                    let v = u16::from_be_bytes([v[1], v[2]]);
                    self.info.firmware = Some(format!("{}.{:02}", v / 100, v % 100));
                }
                let serial = self
                    .bus
                    .request(address, cmd::READ_USER_DATA, &escbus::SERIAL_NUMBER, 5)
                    .await;
                if let Ok(s) = serial {
                    let n = u32::from_be_bytes([s[1], s[2], s[3], s[4]]);
                    self.info.serial = (n != 0 && n != u32::MAX).then(|| n.to_string());
                }
            }
            self.add_module(i as u8, address, module).await?;
        }
        if self.channels.is_empty() {
            return Err(Error::Unsupported(format!(
                "keine Messeingänge ({})",
                names.join(", ")
            )));
        }
        if names.len() > 1 {
            // Without the module number the channels would be ambiguous.
            for c in &mut self.channels {
                let module = (c.number - 1) / CHANNELS_PER_MODULE + 1;
                c.name = format!("Modul {module}: {}", c.name);
            }
        }
        Ok(())
    }

    /// Type number of the sensor box at an input, `None` if there is none.
    async fn sensor_box(&self, address: u8, module: Module, input: u8) -> Option<u8> {
        let mut answer = Err(Error::Closed);
        if module == Module::Sensor2 {
            let any = [0xFF; 4];
            answer = self
                .bus
                .request(address, cmd::GET_SENSOR_BOX_2 + input, &any, 2)
                .await;
        }
        if answer.is_err() {
            answer = self
                .bus
                .request(address, cmd::GET_SENSOR_BOX + input, &[], 2)
                .await;
        }
        answer.ok().map(|a| a[1]).filter(|&b| b as i8 != -1)
    }

    async fn add_module(&mut self, index: u8, address: u8, module: Module) -> Result<()> {
        // number within the module, input (0 = A, 1 = B), name, unit, ranges
        type Spec = (u8, u8, String, &'static str, &'static [Range]);
        let fixed = |n, input, name: &str, unit, r| -> Spec { (n, input, name.into(), unit, r) };
        let mut specs: Vec<Spec> = match module {
            Module::Sensor | Module::Sensor2 => {
                let (u, i) = if module == Module::Sensor {
                    (ranges::VOLTAGE, ranges::CURRENT)
                } else {
                    (ranges::VOLTAGE_2, ranges::CURRENT_2)
                };
                vec![
                    fixed(1, 0, "Spannung A", "V", u),
                    fixed(2, 0, "Stromstärke A", "A", i),
                    fixed(3, 1, "Spannung B", "V", u),
                ]
            }
            Module::Wattmeter => vec![
                fixed(1, 0, "Spannung", "V", ranges::WATTMETER_VOLTAGE),
                fixed(3, 1, "Stromstärke", "A", ranges::WATTMETER_CURRENT),
            ],
            Module::Power => {
                let mode = self
                    .bus
                    .request(address, cmd::GET_CONTROL_MODE, &[], 2)
                    .await?;
                if mode[1] as i8 == -4 {
                    vec![
                        fixed(
                            1,
                            0,
                            "Ausgang: Stromstärke",
                            "A",
                            ranges::POWER_CURRENT_SOURCE,
                        ),
                        fixed(
                            3,
                            1,
                            "Ausgang: Spannung",
                            "V",
                            ranges::POWER_VOLTAGE_MEASURED,
                        ),
                    ]
                } else {
                    vec![
                        fixed(1, 0, "Ausgang: Spannung", "V", ranges::POWER_VOLTAGE),
                        fixed(3, 1, "Ausgang: Stromstärke", "A", ranges::POWER_CURRENT),
                    ]
                }
            }
            _ => Vec::new(),
        };
        let has_sensor_sockets = matches!(
            module,
            Module::Sensor | Module::Sensor2 | Module::Mobile | Module::Pocket2 | Module::Handheld
        );
        if has_sensor_sockets {
            for (input, letter) in [(0u8, 'A'), (1, 'B')] {
                if let Some(b) = self.sensor_box(address, module, input).await {
                    // The code counts from this catalogue number.
                    let name = format!("Sensorspannung {letter} (Typ {:03})", 30 + b as u16);
                    specs.push((4 + input, input, name, "V", ranges::SENSOR));
                }
            }
        }
        let numbers: Vec<u8> = specs.iter().map(|s| s.0).collect();
        // Inputs sharing one converter cannot be read at the same time.
        let conflicts = |n: u8| -> &[u8] {
            match (n, module) {
                (1, Module::Sensor) => &[2, 4],
                (2, Module::Sensor) => &[1, 4],
                (4, Module::Sensor) => &[1, 2],
                (3, Module::Sensor) => &[5],
                (5, Module::Sensor) => &[3],
                (1, Module::Sensor2) => &[2],
                (2, Module::Sensor2) => &[1],
                _ => &[],
            }
        };
        let base = index * CHANNELS_PER_MODULE;
        for (n, input, name, unit, r) in specs {
            let exclusive_with: Vec<u8> = conflicts(n)
                .iter()
                .filter(|c| numbers.contains(c))
                .map(|c| base + c)
                .collect();
            // A plugged-in sensor box takes precedence over the sockets.
            let default_enabled = match n {
                1 => !(module == Module::Sensor && numbers.contains(&4)),
                3 => !(module == Module::Sensor && numbers.contains(&5)),
                2 => false,
                _ => true,
            };
            self.channels.push(ChannelInfo {
                number: base + n,
                name,
                unit: unit.into(),
                default_enabled,
                min_period: MIN_PERIOD,
                typical_period: Duration::from_millis(200),
                exclusive_with,
                range: Some((-r[0].1, r[0].1)),
                uncertainty: None,
            });
            self.inputs.push(Input {
                channel: base + n,
                address,
                command: cmd::GET_INPUT + input,
                range: AutoRange::new(r),
            });
        }
        Ok(())
    }
}

/// One value, `None` if it exceeds the largest range.
async fn read(bus: &Bus, input: &mut Input) -> Result<Option<f64>> {
    // Every range at most once up and once down.
    for _ in 0..2 * input.range.len() {
        let params = [input.range.code()];
        let answer = bus
            .request(
                input.address,
                input.command,
                &params,
                escbus::INPUT_ANSWER_LEN,
            )
            .await?;
        let reading = escbus::parse_input(&answer)
            .ok_or_else(|| Error::Protocol("unerwartete Antwort auf Messwertabfrage".into()))?;
        match input.range.evaluate(reading) {
            Outcome::Value(v) => return Ok(Some(v)),
            Outcome::OutOfRange => return Ok(None),
            Outcome::Again => {
                // The first request only switches the range.
                let params = [input.range.code()];
                let _ = bus
                    .request(
                        input.address,
                        input.command,
                        &params,
                        escbus::INPUT_ANSWER_LEN,
                    )
                    .await?;
                tokio::time::sleep(SETTLE).await;
            }
        }
    }
    Ok(None)
}

async fn poll(bus: Arc<Bus>, mut inputs: Vec<Input>, period: Duration, tx: mpsc::Sender<Sample>) {
    // Find the ranges before time starts.
    for i in &mut inputs {
        let _ = read(&bus, i).await;
    }
    let mut index = vec![0u64; inputs.len()];
    let mut failures = 0;
    let mut ticks = tokio::time::interval(period);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let start = Instant::now();
    loop {
        ticks.tick().await;
        for (i, input) in inputs.iter_mut().enumerate() {
            match read(&bus, input).await {
                Ok(value) => {
                    failures = 0;
                    let sample = Sample {
                        channel: input.channel,
                        index: index[i],
                        time: start.elapsed().as_secs_f64(),
                        value: match value {
                            Some(v) => v,
                            None => continue,
                        },
                    };
                    index[i] += 1;
                    if let Err(mpsc::error::TrySendError::Closed(_)) = tx.try_send(sample) {
                        return;
                    }
                }
                Err(Error::Closed) => return,
                Err(e) => {
                    failures += 1;
                    tracing::debug!("Messwert fehlt: {e}");
                    if failures >= MAX_FAILURES {
                        tracing::warn!("Interface antwortet nicht mehr: {e}");
                        return;
                    }
                }
            }
        }
    }
}

#[async_trait]
impl Device for EscBusDevice {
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
        let selected = self.resolve_channels(config)?;
        let period = self.resolve_period(config, &selected);
        let inputs = self
            .inputs
            .iter()
            .filter(|i| selected.contains(&i.channel))
            .cloned()
            .collect();
        let (tx, rx) = mpsc::channel(SAMPLE_CHANNEL_CAPACITY);
        self.task = Some(tokio::spawn(poll(
            Arc::clone(&self.bus),
            inputs,
            period,
            tx,
        )));
        Ok(rx)
    }

    async fn stop(&mut self) -> Result<()> {
        if let Some(t) = self.task.take() {
            t.abort();
            let _ = t.await;
        }
        Ok(())
    }

    async fn close(&mut self) -> Result<()> {
        self.stop().await?;
        self.bus.link.close().await
    }
}

impl Drop for EscBusDevice {
    fn drop(&mut self) {
        if let Some(t) = &self.task {
            t.abort();
        }
    }
}

#[cfg(feature = "usb")]
pub use usb::EscBusUsbDriver;

#[cfg(feature = "usb")]
mod usb {
    use super::*;
    use crate::hid::{self, Framing};
    use messbar_core::{Driver, TransportKind};
    use messbar_proto::catalog;

    pub const DRIVER_ID: &str = "escbus-usb";

    #[derive(Debug, Default)]
    pub struct EscBusUsbDriver;

    #[async_trait]
    impl Driver for EscBusUsbDriver {
        fn id(&self) -> &'static str {
            DRIVER_ID
        }

        fn description(&self) -> &'static str {
            "Kaskadierbare Messmodule (USB)"
        }

        async fn scan(&self, _timeout: Duration) -> Result<Vec<DeviceDescriptor>> {
            let found = hid::list(escbus::USB_VID, escbus::USB_PIDS).await?;
            #[allow(unused_mut)]
            let mut entries: Vec<(u16, String)> =
                found.into_iter().map(|e| (e.product_id, e.path)).collect();
            #[cfg(target_os = "linux")]
            for e in crate::ldusb::list() {
                if e.vendor_id == escbus::USB_VID && escbus::report_len(e.product_id).is_some() {
                    entries.push((e.product_id, format!("ldusb:{}", e.node)));
                }
            }
            Ok(entries
                .into_iter()
                .filter_map(|(product_id, path)| {
                    Some(DeviceDescriptor {
                        id: format!("{DRIVER_ID}:{product_id:04x}@{path}"),
                        driver: DRIVER_ID,
                        name: catalog::find(escbus::USB_VID, product_id)?.name.into(),
                        transport: TransportKind::Usb,
                        rssi: None,
                    })
                })
                .collect())
        }

        async fn open(&self, d: &DeviceDescriptor) -> Result<Box<dyn Device>> {
            let (pid, path) = d
                .address()
                .split_once('@')
                .ok_or_else(|| Error::NotFound(d.id.clone()))?;
            let len = u16::from_str_radix(pid, 16)
                .ok()
                .and_then(escbus::report_len)
                .ok_or_else(|| Error::Unsupported(format!("Produkt-ID {pid}")))?;
            #[cfg(target_os = "linux")]
            if let Some(node) = path.strip_prefix("ldusb:") {
                let link = crate::ldusb::open(node, len)?;
                return Ok(Box::new(
                    EscBusDevice::open(d.clone(), Some(len), link).await?,
                ));
            }
            let link = hid::open(path, Framing::Fixed { len }).await?;
            Ok(Box::new(
                EscBusDevice::open(d.clone(), Some(len), link).await?,
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use messbar_core::TransportKind;
    use std::sync::Mutex as StdMutex;

    /// Simulated cascade. Follows the specification: only existing addresses
    /// answer, a doubled escape byte is data.
    struct FakeBus {
        to_host: StdMutex<Option<mpsc::Sender<Vec<u8>>>>,
        report_len: Option<usize>,
        /// Module type codes by position.
        modules: Vec<u8>,
        /// Sensor box at input A of the first module.
        sensor_box: i8,
        /// Volts at input A, volts at input B.
        volts: [f64; 2],
    }

    impl FakeBus {
        fn answer(&self, address: u8, c: u8, params: &[u8]) -> Option<Vec<u8>> {
            let at = escbus::ADDRESSES.iter().position(|&a| a == address)?;
            let module = *self.modules.get(at)?;
            Some(match c {
                cmd::GET_HARDWARE => vec![1, module, 3],
                cmd::GET_FIRMWARE => vec![1, 0, 123],
                cmd::READ_USER_DATA => vec![1, 0, 0, 0x12, 0x34],
                16 if module == 2 => vec![1, -2i8 as u8],
                16 | 126 => vec![1, if at == 0 { self.sensor_box as u8 } else { 0xFF }],
                17 | 127 => vec![1, 0xFF],
                18 | 19 => {
                    let all = [ranges::VOLTAGE_2, ranges::SENSOR, ranges::POWER_VOLTAGE];
                    let scale = all
                        .iter()
                        .flat_map(|r| r.iter())
                        .find(|r| r.0 == params[0])
                        .map(|r| r.1);
                    let Some(scale) = scale else {
                        return Some(vec![0]);
                    };
                    let digits = self.volts[(c - 18) as usize] / scale * 2000.0;
                    let code = match digits {
                        d if d > 2047.0 => 2,
                        d if d < -2048.0 => 3,
                        _ => 1,
                    };
                    let [hi, lo] = (digits.round().clamp(-2048.0, 2047.0) as i16).to_be_bytes();
                    vec![code, hi, lo]
                }
                _ => vec![0],
            })
        }
    }

    #[async_trait]
    impl PacketLink for FakeBus {
        async fn send(&self, p: &[u8]) -> Result<()> {
            let bytes = match self.report_len {
                Some(n) => {
                    assert_eq!(p.len(), n);
                    escbus::report_data(p, n)
                }
                None => p,
            };
            assert_eq!(bytes[0], 0x1B);
            let params: Vec<u8> = bytes[3..].to_vec();
            if let Some(a) = self.answer(bytes[1], bytes[2], &params) {
                let tx = self.to_host.lock().unwrap().clone().ok_or(Error::Closed)?;
                match self.report_len {
                    Some(n) => {
                        for r in escbus::reports(&a, n) {
                            tx.send(r).await.unwrap();
                        }
                    }
                    // Serial data arrives in arbitrary pieces.
                    None => {
                        for b in a {
                            tx.send(vec![b]).await.unwrap();
                        }
                    }
                }
            }
            Ok(())
        }
        async fn close(&self) -> Result<()> {
            self.to_host.lock().unwrap().take();
            Ok(())
        }
    }

    async fn open(
        modules: &[u8],
        sensor_box: i8,
        volts: [f64; 2],
        report_len: Option<usize>,
    ) -> Result<EscBusDevice> {
        let (tx, incoming) = mpsc::channel(64);
        let link = Arc::new(FakeBus {
            to_host: StdMutex::new(Some(tx)),
            report_len,
            modules: modules.to_vec(),
            sensor_box,
            volts,
        });
        let descriptor = DeviceDescriptor {
            id: "test:1".into(),
            driver: "test",
            name: "Test".into(),
            transport: TransportKind::Usb,
            rssi: None,
        };
        EscBusDevice::open(descriptor, report_len, OpenLink { link, incoming }).await
    }

    fn numbers(d: &EscBusDevice) -> Vec<u8> {
        d.channels().iter().map(|c| c.number).collect()
    }

    #[tokio::test(start_paused = true)]
    async fn measures_both_voltages_with_automatic_range() {
        for (module, len) in [(1, Some(8)), (3, Some(64)), (1, None)] {
            let mut dev = open(&[module], -1, [4.5, -0.25], len).await.unwrap();
            assert_eq!(dev.info().firmware.as_deref(), Some("1.23"));
            assert_eq!(dev.info().serial.as_deref(), Some("4660"));
            assert_eq!(numbers(&dev), [1, 2, 3]);
            let mut rx = dev.start(&AcquisitionConfig::default()).await.unwrap();
            for index in 0..3 {
                let (a, b) = (rx.recv().await.unwrap(), rx.recv().await.unwrap());
                assert_eq!((a.channel, a.index, a.value), (1, index, 4.5));
                assert_eq!((b.channel, b.index), (3, index));
                assert!((b.value + 0.25).abs() < 1e-3);
            }
            dev.stop().await.unwrap();
            assert!(rx.recv().await.is_none());
            dev.close().await.unwrap();
        }
    }

    #[tokio::test(start_paused = true)]
    async fn cascade_has_separate_channels() {
        let dev = open(&[1, 2, 3], -1, [1.0, 1.0], Some(8)).await.unwrap();
        assert_eq!(numbers(&dev), [1, 2, 3, 9, 11, 17, 18, 19]);
        assert_eq!(dev.channels()[3].name, "Modul 2: Ausgang: Spannung");
        assert_eq!(dev.channel(17).unwrap().exclusive_with, [18]);
    }

    #[tokio::test(start_paused = true)]
    async fn sensor_box_is_reported_and_preferred() {
        let mut dev = open(&[1], 12, [0.5, 0.0], Some(8)).await.unwrap();
        let c = dev.channel(4).unwrap();
        assert!(c.default_enabled && c.name.contains("042"), "{}", c.name);
        assert!(!dev.channel(1).unwrap().default_enabled);
        let mut rx = dev.start(&AcquisitionConfig::default()).await.unwrap();
        let mut seen = [rx.recv().await.unwrap(), rx.recv().await.unwrap()];
        seen.sort_by_key(|s| s.channel);
        assert_eq!((seen[1].channel, seen[1].value), (4, 0.5));
        let both = AcquisitionConfig {
            period: None,
            channels: vec![1, 4],
        };
        assert!(dev.start(&both).await.is_err());
    }

    #[tokio::test(start_paused = true)]
    async fn nothing_attached_is_an_error() {
        let e = open(&[], -1, [0.0; 2], None).await.err().unwrap();
        assert!(matches!(e, Error::Timeout(..)));
        let e = open(&[11], -1, [0.0; 2], Some(8)).await.err().unwrap();
        assert!(matches!(e, Error::Unsupported(_)));
    }

    #[tokio::test(start_paused = true)]
    async fn stream_ends_when_the_device_disappears() {
        let mut dev = open(&[1], -1, [1.0; 2], Some(8)).await.unwrap();
        let mut rx = dev.start(&AcquisitionConfig::default()).await.unwrap();
        rx.recv().await.unwrap();
        dev.bus.link.close().await.unwrap();
        while rx.recv().await.is_some() {}
    }
}
