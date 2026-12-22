//! Group of stations ("Verbund"): several stations work like one.
//!
//! All members are equal. Every station shows the devices of all, can start
//! and stop, and puts the common recording together itself ([`run`]). The
//! libraries are kept equal in the background ([`peer`]).
//!
//! Without a group everything here passes straight on to the [`Station`].

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write as _;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use messbar_core::{
    AcquisitionConfig, ChannelInfo, CsvOptions, DeviceDescriptor, DeviceInfo, Error, Result,
    TransportKind,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::sync::{broadcast, mpsc, oneshot, watch};

use crate::station::{ConnectedDevice, Event, Status};
use crate::store::{hex, Store};
use crate::Station;

mod channel;
mod discovery;
mod peer;
mod run;

use run::{Row, RunInfo, Source, View};

/// TCP port for other stations and UDP port for finding them.
pub const PORT: u16 = 47810;
const CODE_VALID: Duration = Duration::from_secs(600);
const CODE_TRIES: u8 = 5;
/// Remote channels get numbers from here on; devices use low ones.
const FIRST_REMOTE: u8 = 100;
const START_LEAD: Duration = Duration::from_millis(150);
const START_TIMEOUT: Duration = Duration::from_secs(15);
const CALL_TIMEOUT: Duration = Duration::from_secs(45);

#[derive(Debug, Clone)]
pub struct Options {
    /// Port for other stations; if taken, any free one is used.
    pub port: u16,
    /// UDP port for finding stations, `None` to switch it off.
    pub discovery: Option<u16>,
    /// Name for a station that has none yet.
    pub name: Option<String>,
    /// File for identity and membership; `None`: forgotten at the end.
    pub file: Option<PathBuf>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            port: PORT,
            discovery: Some(PORT),
            name: None,
            file: None,
        }
    }
}

/// A station of the group. The version with the higher `changed` counts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Member {
    id: String,
    name: String,
    /// Last known addresses, the most recent first.
    addrs: Vec<SocketAddr>,
    changed: u64,
    #[serde(default)]
    gone: bool,
}

#[derive(Clone, Serialize, Deserialize)]
struct Group {
    id: String,
    key: String,
    members: BTreeMap<String, Member>,
}

impl Group {
    fn id_bytes(&self) -> channel::GroupId {
        unhex(&self.id).unwrap_or_default()
    }
    fn key_bytes(&self) -> channel::Key {
        unhex(&self.key).unwrap_or_default()
    }
    fn valid(&self) -> bool {
        unhex::<16>(&self.id).is_some() && unhex::<32>(&self.key).is_some()
    }

    /// Take over newer versions. Returns whether anything changed.
    fn merge(&mut self, me: &str, members: Vec<Member>) -> bool {
        let mut changed = false;
        for mut m in members {
            m.name = clean_name(&m.name);
            m.addrs.truncate(MAX_ADDRS);
            let known = self.members.get(&m.id);
            if m.id.len() > 64 || (known.is_none() && self.members.len() >= MAX_MEMBERS) {
                continue;
            }
            if known.is_some_and(|k| (k.changed, k.gone) >= (m.changed, m.gone)) {
                continue;
            }
            // Others know the addresses that reach this station. But whether
            // it takes part, and its name, it knows best.
            if let Some(own) = known.filter(|k| k.id == me) {
                if m.gone != own.gone || m.name != own.name {
                    m.name = own.name.clone();
                    m.gone = own.gone;
                    m.changed = stamp(m.changed);
                }
            }
            self.members.insert(m.id.clone(), m);
            changed = true;
        }
        changed
    }
}

const MAX_ADDRS: usize = 6;
const MAX_MEMBERS: usize = 100;

#[derive(Serialize, Deserialize)]
struct Saved {
    id: String,
    name: String,
    gruppe: Option<Group>,
}

struct Code {
    digits: String,
    until: Instant,
    tries: u8,
}

/// The device of a member as announced by it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct RemoteDevice {
    id: String,
    name: String,
    channels: Vec<ChannelInfo>,
}

/// Open connection to another member.
struct Link {
    /// Tells a new connection to the same station from the old one.
    nr: u64,
    tx: mpsc::Sender<peer::Out>,
    /// Its clock minus the own one, microseconds.
    offset: i64,
    rtt: Option<Duration>,
    device: Option<RemoteDevice>,
    measuring: bool,
    /// Library entries it can deliver.
    files: HashSet<String>,
}

struct State {
    id: String,
    name: String,
    group: Option<Group>,
    code: Option<Code>,
    port: Option<u16>,
    links: BTreeMap<String, Link>,
    /// Common numbers of remote channels.
    numbers: HashMap<(String, u8), u8>,
    view: Option<View>,
    /// Measurement the own device recorded last.
    own_run: Option<String>,
    seq: u64,
    supervisor: Option<tokio::task::JoinHandle<()>>,
    /// Entries of the library still to be fetched.
    wanted: BTreeMap<String, crate::store::Entry>,
    sync_error: Option<String>,
}

type Answer = std::result::Result<(Value, Vec<u8>), String>;

struct Inner {
    station: Station,
    store: Option<Arc<Store>>,
    opt: Options,
    events: broadcast::Sender<Event>,
    state: Mutex<State>,
    /// Open questions to members: number → (connection, answer).
    calls: Mutex<HashMap<u64, (u64, oneshot::Sender<Answer>)>>,
    /// Counts changes of the library.
    library: watch::Sender<u64>,
    fetch: tokio::sync::Notify,
    /// One start, joining or leaving at a time.
    busy: tokio::sync::Mutex<()>,
}

#[derive(Clone)]
pub struct Mesh(Arc<Inner>);

/// What the UI shows about the group.
#[derive(Debug, Clone, Serialize)]
pub struct Overview {
    pub aktiv: bool,
    pub id: String,
    pub name: String,
    pub mitglieder: Vec<OverviewMember>,
    /// Files still to be fetched from other stations.
    pub dateien_offen: usize,
    pub fehler: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct OverviewMember {
    pub id: String,
    pub name: String,
    pub ich: bool,
    pub online: bool,
    pub laufzeit_ms: Option<f64>,
    pub geraet: Option<String>,
    pub misst: bool,
}

// ------------------------------------------------------------------ helpers

fn random<const N: usize>() -> [u8; N] {
    let mut b = [0; N];
    getrandom::fill(&mut b).expect("Zufallszahlen des Betriebssystems");
    b
}

pub(crate) fn random_hex<const N: usize>() -> String {
    hex(&random::<N>())
}

fn unhex<const N: usize>(s: &str) -> Option<[u8; N]> {
    let mut out = [0; N];
    if s.len() != 2 * N || !s.is_ascii() {
        return None;
    }
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
    }
    Some(out)
}

/// Six decimal digits, all equally likely.
pub(crate) fn new_code() -> String {
    loop {
        let n = u32::from_le_bytes(random());
        if n < u32::MAX / 1_000_000 * 1_000_000 {
            return format!("{:06}", n % 1_000_000);
        }
    }
}

/// Wall clock time that is later than `old` in any case.
fn stamp(old: u64) -> u64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    now.max(old.saturating_add(1))
}

/// Microseconds on a clock that never jumps.
fn now_us() -> i64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_micros() as i64
}

fn clean_name(name: &str) -> String {
    let t: String = name.chars().filter(|c| !c.is_control()).collect();
    let t: String = t.trim().chars().take(40).collect();
    if t.is_empty() {
        "Station".into()
    } else {
        t
    }
}

fn default_name() -> String {
    let host = gethostname::gethostname().to_string_lossy().into_owned();
    let host = host.split('.').next().unwrap_or_default();
    clean_name(if host == "localhost" { "" } else { host })
}

fn save(path: &std::path::Path, saved: &Saved) -> std::io::Result<()> {
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        // Contains the group key.
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o.open(&tmp)?;
    f.write_all(&serde_json::to_vec_pretty(saved)?)?;
    f.sync_all()?;
    std::fs::rename(&tmp, path)
}

fn config(e: impl Into<String>) -> Error {
    Error::Config(e.into())
}

// ------------------------------------------------------------------ station-like interface

impl Mesh {
    /// Must be called within a Tokio runtime. Resumes a saved membership.
    pub fn new(station: Station, store: Option<Arc<Store>>, opt: Options) -> Self {
        let saved = opt
            .file
            .as_ref()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|b| {
                serde_json::from_slice::<Saved>(&b)
                    .map_err(|e| tracing::warn!("Verbunddatei nicht lesbar: {e}"))
                    .ok()
            });
        let (id, name, group) = match saved {
            Some(s) => (s.id, s.name, s.gruppe.filter(Group::valid)),
            None => (random_hex::<8>(), default_name(), None),
        };
        let name = opt.name.as_deref().map_or(name, clean_name);
        let mesh = Self(Arc::new(Inner {
            station,
            store,
            opt,
            events: broadcast::channel(512).0,
            state: Mutex::new(State {
                id,
                name,
                group: None,
                code: None,
                port: None,
                links: BTreeMap::new(),
                numbers: HashMap::new(),
                view: None,
                own_run: None,
                seq: 0,
                supervisor: None,
                wanted: BTreeMap::new(),
                sync_error: None,
            }),
            calls: Mutex::default(),
            library: watch::channel(0).0,
            fetch: tokio::sync::Notify::new(),
            busy: tokio::sync::Mutex::new(()),
        }));
        tokio::spawn(forward(mesh.clone(), mesh.0.station.subscribe()));
        if let Some(g) = group {
            mesh.enter(g);
        }
        mesh
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn emit(&self, e: Event) {
        let _ = self.0.events.send(e);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.0.events.subscribe()
    }

    pub fn status(&self) -> Status {
        self.status_of(&mut self.state())
    }

    fn status_of(&self, st: &mut State) -> Status {
        let mut s = self.0.station.status();
        if st.group.is_none() {
            return s;
        }
        s.device = merged_device(st, s.device);
        // A recording from before the group stays visible until the next one.
        if let Some(v) = &st.view {
            s.running = v.running();
            s.recorded = v.recording.channels().to_vec();
            s.active_channels = s.recorded.iter().map(|c| c.number).collect();
            s.period = Some(v.info.period);
            s.rows = v.recording.len();
        }
        s
    }

    /// Everything recorded so far, for clients joining late.
    pub fn snapshot(&self) -> Vec<Row> {
        let st = self.state();
        let Some(v) = &st.view else {
            return self.0.station.snapshot();
        };
        let mut out = Vec::new();
        for c in v.recording.channels() {
            for (i, &(t, x)) in v.recording.series(c.number).iter().enumerate() {
                out.push((c.number, i as u64, t, x));
            }
        }
        out
    }

    pub fn csv(&self, opt: CsvOptions) -> Vec<u8> {
        let st = self.state();
        let Some(v) = &st.view else {
            return self.0.station.csv(opt);
        };
        let mut out = Vec::new();
        let _ = v.recording.write_csv(&mut out, opt);
        out
    }

    fn refresh(&self) {
        let mut st = self.state();
        let s = self.status_of(&mut st);
        self.emit(Event::Status(Box::new(s)));
        self.emit(Event::Verbund(Box::new(self.overview_of(&st))));
    }

    /// After entering or leaving a group: clients start from scratch.
    fn refresh_all(&self) {
        self.emit(Event::Cleared);
        self.refresh();
        let data = self.snapshot();
        self.emit(Event::Samples { data });
    }

    /// Devices of all stations. Remote ones have ids `verbund/<station>/<id>`.
    pub async fn scan(&self, timeout: Duration) -> Vec<Value> {
        let peers: Vec<(String, String)> = {
            let st = self.state();
            let name = |id: &String| st.member_name(id);
            st.links.keys().map(|id| (id.clone(), name(id))).collect()
        };
        let me = self.state().name.clone();
        let own = self.0.station.scan(timeout);
        let remote = futures::future::join_all(peers.iter().map(|(id, name)| async move {
            let secs = timeout.as_secs_f64();
            let r = self
                .call(id, peer::Call::Scan { secs }, timeout + CALL_TIMEOUT)
                .await;
            let list = match r {
                Ok((Value::Array(l), _)) => l,
                Ok(_) => Vec::new(),
                Err(e) => {
                    tracing::warn!("Gerätesuche an {name}: {e}");
                    Vec::new()
                }
            };
            list.into_iter().filter_map(move |mut d| {
                let own_id = d["id"].as_str()?.to_string();
                d["id"] = format!("verbund/{id}/{own_id}").into();
                d["station"] = name.as_str().into();
                Some(d)
            })
        }));
        let (own, remote) = tokio::join!(own, remote);
        let mut out: Vec<Value> = own.iter().map(|d| json!(d)).collect();
        if !peers.is_empty() {
            for d in &mut out {
                d["station"] = me.as_str().into();
            }
        }
        out.extend(remote.into_iter().flatten());
        out
    }

    pub async fn connect(&self, id: String) -> Result<()> {
        match id.strip_prefix("verbund/").and_then(|r| r.split_once('/')) {
            Some((station, id)) => self
                .call(station, peer::Call::Connect { id: id.into() }, CALL_TIMEOUT)
                .await
                .map(drop)
                .map_err(Error::Transport),
            None => self.0.station.connect(id).await,
        }
    }

    /// `station`: a member, `None` for the own device.
    pub async fn disconnect(&self, station: Option<String>) -> Result<()> {
        match station.filter(|s| *s != self.state().id) {
            Some(s) => self
                .call(&s, peer::Call::Disconnect, CALL_TIMEOUT)
                .await
                .map(drop)
                .map_err(Error::Transport),
            None => self.0.station.disconnect().await,
        }
    }

    pub async fn start(&self, cfg: AcquisitionConfig) -> Result<()> {
        let _busy = self.0.busy.lock().await;
        if self.state().group.is_none() {
            return self.0.station.start(cfg).await;
        }
        let run = random_hex::<8>();
        let plan = self.plan(&cfg)?;
        let period = plan.period.as_secs_f64();
        let lead = {
            let st = self.state();
            let slowest = st.links.values().filter_map(|l| l.rtt).max();
            START_LEAD + slowest.unwrap_or_default().min(Duration::from_secs(1))
        };
        let at = now_us() + lead.as_micros() as i64;
        let started = futures::future::join_all(plan.parts.iter().map(|p| {
            let run = run.clone();
            let channels: Vec<u8> = p.channels.iter().map(|c| c.number).collect();
            async move {
                match p.offset {
                    None => self.start_own(run, at, period, channels).await,
                    Some(offset) => {
                        let call = peer::Call::Start {
                            run,
                            at: at + offset,
                            period,
                            channels,
                        };
                        let r = self.call(&p.station, call, START_TIMEOUT).await;
                        r.and_then(|(v, _)| v.as_f64().ok_or("unklare Antwort".into()))
                            .map_err(Error::Transport)
                    }
                }
            }
        }))
        .await;

        let mut delays = Vec::new();
        for (p, r) in plan.parts.iter().zip(started) {
            match r {
                Ok(d) => delays.push(d),
                Err(e) => {
                    // All or none: a missing device would go unnoticed.
                    self.stop_run(&run).await;
                    self.broadcast(peer::Msg::Abort { run });
                    return Err(if p.offset.is_none() {
                        e
                    } else {
                        Error::Transport(format!("{}: {e}", p.name))
                    });
                }
            }
        }
        let info = RunInfo {
            id: run,
            seq: self.state().seq + 1,
            period,
            sources: plan
                .parts
                .into_iter()
                .zip(run::skips(&delays, period))
                .map(|(p, skip)| Source {
                    station: p.station,
                    name: p.name,
                    channels: p.channels,
                    skip,
                })
                .collect(),
            stopped: false,
        };
        self.adopt(info.clone(), true);
        self.broadcast(peer::Msg::Run { info, fresh: true });
        Ok(())
    }

    pub async fn stop(&self) -> Result<()> {
        let info = {
            let mut st = self.state();
            if st.group.is_none() {
                None
            } else {
                st.view.as_mut().map(|v| {
                    v.info.stopped = true;
                    v.info.clone()
                })
            }
        };
        let Some(info) = info else {
            return self.0.station.stop().await;
        };
        let run = info.id.clone();
        self.broadcast(peer::Msg::Run { info, fresh: false });
        self.stop_run(&run).await;
        self.refresh();
        Ok(())
    }

    /// The own library changed.
    pub fn library_changed(&self) {
        self.0.station.library_changed();
    }
}

struct Part {
    station: String,
    name: String,
    channels: Vec<ChannelInfo>,
    /// Clock offset of the station, `None` for the own one.
    offset: Option<i64>,
}

struct Plan {
    parts: Vec<Part>,
    period: Duration,
}

impl Mesh {
    /// Which station measures which channels.
    fn plan(&self, cfg: &AcquisitionConfig) -> Result<Plan> {
        let own = self.0.station.status().device;
        let mut st = self.state();
        if st.view.as_ref().is_some_and(View::running) {
            return Err(config("Es läuft bereits eine Messung"));
        }
        let mut sources = Vec::new();
        if let Some(d) = own {
            sources.push((st.id.clone(), st.name.clone(), d.channels, None));
        }
        for (id, l) in &st.links {
            if let Some(d) = &l.device {
                sources.push((
                    id.clone(),
                    st.member_name(id),
                    d.channels.clone(),
                    Some(l.offset),
                ));
            }
        }
        if sources.is_empty() {
            return Err(config("kein Gerät verbunden"));
        }
        // The same order of columns, whoever starts.
        sources.sort_by_key(|(id, name, ..)| (name.to_lowercase(), id.clone()));
        let mut open: HashSet<u8> = cfg.channels.iter().copied().collect();
        let mut parts = Vec::new();
        for (station, name, channels, offset) in sources {
            let chosen: Vec<ChannelInfo> = channels
                .into_iter()
                .filter(|c| match st.number(&station, c.number) {
                    Some(_) if cfg.channels.is_empty() => c.default_enabled,
                    Some(n) => open.remove(&n),
                    None => false,
                })
                .collect();
            for c in &chosen {
                if let Some(o) = chosen.iter().find(|o| c.exclusive_with.contains(&o.number)) {
                    return Err(config(format!(
                        "{} kann nicht gleichzeitig mit {} gemessen werden",
                        c.name, o.name
                    )));
                }
            }
            if !chosen.is_empty() {
                parts.push(Part {
                    station,
                    name,
                    channels: chosen,
                    offset,
                });
            }
        }
        if let Some(n) = open.into_iter().next() {
            return Err(config(format!("Kanal {n} existiert nicht")));
        }
        if parts.is_empty() {
            return Err(config("kein Messkanal ausgewählt"));
        }
        // The same for all, so that the values form common rows.
        let all = || parts.iter().flat_map(|p| &p.channels);
        let typical = all().map(|c| c.typical_period).max().unwrap_or_default();
        let min = all().map(|c| c.min_period).max().unwrap_or_default();
        let period = cfg
            .period
            .unwrap_or(typical)
            .max(min)
            .max(Duration::from_micros(10));
        Ok(Plan { parts, period })
    }

    /// Start the own device at the moment `at`. Returns how much later (in
    /// seconds) it really started.
    async fn start_own(&self, run: String, at: i64, period: f64, channels: Vec<u8>) -> Result<f64> {
        if self.0.station.status().running {
            return Err(config("misst bereits"));
        }
        let period =
            Duration::try_from_secs_f64(period).map_err(|_| config("ungültiges Messintervall"))?;
        let wait = (at - now_us()).clamp(0, 3_000_000) as u64;
        tokio::time::sleep(Duration::from_micros(wait)).await;
        self.0
            .station
            .start(AcquisitionConfig {
                period: Some(period),
                channels,
            })
            .await?;
        let delay = (now_us() - at) as f64 / 1e6;
        self.state().own_run = Some(run.clone());
        self.announce_device();
        // If the station that started everything vanished in between, nobody
        // would ever show or stop this measurement.
        let mesh = Arc::downgrade(&self.0);
        tokio::spawn(async move {
            tokio::time::sleep(START_TIMEOUT + Duration::from_secs(5)).await;
            let Some(mesh) = mesh.upgrade().map(Mesh) else {
                return;
            };
            let known = {
                let st = mesh.state();
                st.view.as_ref().is_some_and(|v| v.info.id == run)
            };
            if !known {
                mesh.stop_run(&run).await;
            }
        });
        Ok(delay)
    }

    /// Stop the own device if it works for this measurement.
    async fn stop_run(&self, run: &str) {
        if self.state().own_run.as_deref() == Some(run) && self.0.station.status().running {
            let _ = self.0.station.stop().await;
        }
    }

    /// Take over the description of a measurement from this or another
    /// station. `fresh`: it was started just now; otherwise it comes from a
    /// station that connected or stopped it.
    fn adopt(&self, info: RunInfo, fresh: bool) {
        // From the network: the period divides, channels are looked up.
        if !(info.period > 0.0 && info.period.is_finite()) {
            return;
        }
        let mut stop = None;
        {
            let mut st = self.state();
            let st = &mut *st;
            if st.group.is_none() {
                return;
            }
            st.seq = st.seq.max(info.seq.min(1 << 53));
            let own_part = st.own_run.as_deref() == Some(info.id.as_str());
            if let Some(v) = &mut st.view {
                if v.info.id == info.id {
                    if info.stopped && !v.info.stopped {
                        v.info.stopped = true;
                        stop = Some(info.id.clone());
                    }
                } else {
                    let newer = info.seq > v.info.seq;
                    let measuring = v.running()
                        && st.own_run.as_ref() == Some(&v.info.id)
                        && self.0.station.status().running;
                    let take = own_part
                        || (newer && fresh && !measuring)
                        || (newer && !info.stopped && !v.running());
                    if !take {
                        return;
                    }
                    st.view = None;
                }
            }
            if stop.is_none() && st.view.is_none() {
                let mut v = View::new(info.clone(), |s, c| number(&st.id, &mut st.numbers, s, c));
                for (id, l) in &st.links {
                    if v.has_source(id) {
                        let _ = l.tx.try_send(peer::Out::msg(peer::Msg::Pull {
                            run: info.id.clone(),
                            have: v.have(id),
                        }));
                    }
                }
                if v.has_source(&st.id) {
                    let running = self.0.station.status().running;
                    v.report(&st.id, st.own_run.as_deref(), running, true);
                }
                if info.stopped {
                    stop = Some(info.id.clone());
                }
                st.view = Some(v);
                self.emit(Event::Cleared);
            }
        }
        self.refresh();
        if let Some(run) = stop {
            let mesh = self.clone();
            tokio::spawn(async move { mesh.stop_run(&run).await });
        }
    }

    /// Copy new values of the own device into the common recording.
    fn collect_own(&self) {
        const MAX: usize = 20_000;
        let mut st = self.state();
        let State {
            view: Some(v),
            id,
            own_run,
            ..
        } = &mut *st
        else {
            return;
        };
        if own_run.as_ref() != Some(&v.info.id) {
            return;
        }
        for (c, got) in v.have(id) {
            let values = self.0.station.values(c, got as usize, MAX);
            let data = v.add(id, c, got, &values);
            if !data.is_empty() {
                self.emit(Event::Samples { data });
            }
        }
    }

    /// Tell all members which device is connected here and what it does.
    fn announce_device(&self) {
        let msg = self.device_msg();
        self.broadcast(msg);
    }

    fn device_msg(&self) -> peer::Msg {
        let s = self.0.station.status();
        peer::Msg::Device {
            device: s.device.map(|d| RemoteDevice {
                id: d.descriptor.id,
                name: d.info.name,
                channels: d.channels,
            }),
            run: self.state().own_run.clone(),
            running: s.running,
        }
    }

    fn broadcast(&self, msg: peer::Msg) {
        for l in self.state().links.values() {
            let _ = l.tx.try_send(peer::Out::msg(msg.clone()));
        }
    }

    /// Ask a member and wait for the answer.
    async fn call(&self, station: &str, what: peer::Call, timeout: Duration) -> Answer {
        let nr = u64::from_le_bytes(random());
        let (tx, rx) = oneshot::channel();
        {
            let st = self.state();
            let l = st
                .links
                .get(station)
                .ok_or("Diese Station ist gerade nicht erreichbar")?;
            self.0.calls.lock().unwrap().insert(nr, (l.nr, tx));
            if l.tx
                .try_send(peer::Out::msg(peer::Msg::Call { nr, what }))
                .is_err()
            {
                self.0.calls.lock().unwrap().remove(&nr);
                return Err("Verbindung überlastet".into());
            }
        }
        let r = tokio::time::timeout(timeout, rx).await;
        self.0.calls.lock().unwrap().remove(&nr);
        match r {
            Ok(Ok(a)) => a,
            Ok(Err(_)) => Err("Verbindung zur Station verloren".into()),
            Err(_) => Err("Keine Antwort von der Station".into()),
        }
    }
}

impl State {
    fn member_name(&self, id: &str) -> String {
        self.group
            .as_ref()
            .and_then(|g| g.members.get(id))
            .map_or_else(|| "Station".into(), |m| m.name.clone())
    }

    fn number(&mut self, station: &str, channel: u8) -> Option<u8> {
        number(&self.id, &mut self.numbers, station, channel)
    }
}

/// Number of a channel in the common view: own channels keep theirs, remote
/// ones get a free one and keep it while the group exists.
fn number(
    me: &str,
    numbers: &mut HashMap<(String, u8), u8>,
    station: &str,
    channel: u8,
) -> Option<u8> {
    if station == me {
        return (channel < FIRST_REMOTE).then_some(channel);
    }
    let key = (station.to_string(), channel);
    if let Some(n) = numbers.get(&key) {
        return Some(*n);
    }
    let used: HashSet<u8> = numbers.values().copied().collect();
    let n = (FIRST_REMOTE..=u8::MAX).find(|n| !used.contains(n))?;
    numbers.insert(key, n);
    Some(n)
}

/// The devices of all stations as one.
fn merged_device(st: &mut State, own: Option<ConnectedDevice>) -> Option<ConnectedDevice> {
    let remote: Vec<(String, String, RemoteDevice)> = st
        .links
        .iter()
        .filter_map(|(id, l)| Some((id.clone(), st.member_name(id), l.device.clone()?)))
        .collect();
    if remote.is_empty() {
        return own;
    }
    let several = remote.len() + usize::from(own.is_some()) > 1;
    let mut ids = Vec::new();
    let mut names = Vec::new();
    let mut channels = Vec::new();
    let mut parts: Vec<_> = own
        .map(|d| {
            (
                st.id.clone(),
                st.name.clone(),
                RemoteDevice {
                    id: d.descriptor.id,
                    name: d.info.name,
                    channels: d.channels,
                },
            )
        })
        .into_iter()
        .chain(remote)
        .collect();
    parts.sort_by_key(|(id, name, _)| (name.to_lowercase(), id.clone()));
    for (station, name, d) in parts {
        ids.push(format!("{station}/{}", d.id));
        names.push(format!("{} ({name})", d.name));
        for c in d.channels {
            let Some(number) = st.number(&station, c.number) else {
                continue;
            };
            channels.push(ChannelInfo {
                number,
                name: run::channel_name(&c.name, &name, several),
                exclusive_with: c
                    .exclusive_with
                    .iter()
                    .filter_map(|o| st.number(&station, *o))
                    .collect(),
                ..c
            });
        }
    }
    let name = names.join(" + ");
    Some(ConnectedDevice {
        descriptor: DeviceDescriptor {
            id: format!("verbund:{}", ids.join("+")),
            driver: "verbund",
            name: name.clone(),
            transport: TransportKind::Network,
            rssi: None,
        },
        info: DeviceInfo {
            name,
            ..Default::default()
        },
        channels,
    })
}

/// Pass events of the own station on, adapted to the group.
async fn forward(mesh: Mesh, mut rx: broadcast::Receiver<Event>) {
    loop {
        let event = match rx.recv().await {
            Ok(e) => e,
            Err(broadcast::error::RecvError::Lagged(_)) => {
                Event::Status(Box::new(mesh.0.station.status()))
            }
            Err(_) => return,
        };
        if matches!(event, Event::Library) {
            mesh.0.library.send_modify(|n| *n += 1);
            mesh.emit(event);
            continue;
        }
        if mesh.state().group.is_none() {
            mesh.emit(event);
            continue;
        }
        // Values and "cleared" come from the common recording instead.
        if let Event::Status(_) = event {
            let s = mesh.0.station.status();
            // The last values first: a stopped recording should be complete.
            mesh.collect_own();
            {
                let mut st = mesh.state();
                let State {
                    view, id, own_run, ..
                } = &mut *st;
                if let Some(v) = view {
                    v.report(id, own_run.as_deref(), s.running, false);
                }
            }
            mesh.announce_device();
            mesh.refresh();
        }
    }
}

// ------------------------------------------------------------------ membership

impl Mesh {
    pub fn overview(&self) -> Overview {
        self.overview_of(&self.state())
    }

    fn overview_of(&self, st: &State) -> Overview {
        let own = self.0.station.status();
        let member = |m: &Member| {
            let ich = m.id == st.id;
            let link = st.links.get(&m.id);
            OverviewMember {
                id: m.id.clone(),
                name: m.name.clone(),
                ich,
                online: ich || link.is_some(),
                laufzeit_ms: link.and_then(|l| l.rtt).map(|r| r.as_secs_f64() * 1e3),
                geraet: if ich {
                    own.device.as_ref().map(|d| d.info.name.clone())
                } else {
                    link.and_then(|l| l.device.as_ref()).map(|d| d.name.clone())
                },
                misst: if ich {
                    own.running
                } else {
                    link.is_some_and(|l| l.measuring)
                },
            }
        };
        let mut mitglieder: Vec<OverviewMember> = st
            .group
            .iter()
            .flat_map(|g| g.members.values())
            .filter(|m| !m.gone)
            .map(member)
            .collect();
        mitglieder.sort_by(|a, b| {
            (!a.ich, a.name.to_lowercase(), &a.id).cmp(&(!b.ich, b.name.to_lowercase(), &b.id))
        });
        Overview {
            aktiv: st.group.is_some(),
            id: st.id.clone(),
            name: st.name.clone(),
            mitglieder,
            dateien_offen: st.wanted.len(),
            fehler: st.sync_error.clone(),
        }
    }

    fn persist(&self, st: &State) -> std::io::Result<()> {
        let Some(path) = &self.0.opt.file else {
            return Ok(());
        };
        save(
            path,
            &Saved {
                id: st.id.clone(),
                name: st.name.clone(),
                gruppe: st.group.clone(),
            },
        )
    }

    fn persist_or_warn(&self, st: &State) {
        if let Err(e) = self.persist(st) {
            tracing::warn!("Verbund nicht gespeichert: {e}");
        }
    }

    /// Become a member of `group` and connect to the others.
    fn enter(&self, mut group: Group) {
        let mut st = self.state();
        let me = group.members.get(&st.id);
        let me = Member {
            id: st.id.clone(),
            name: st.name.clone(),
            addrs: Vec::new(),
            changed: stamp(me.map_or(0, |m| m.changed)),
            gone: false,
        };
        group.members.insert(me.id.clone(), me);
        st.group = Some(group);
        st.supervisor = Some(tokio::spawn(peer::supervise(self.clone())));
        self.persist_or_warn(&st);
    }

    fn check_idle(&self) -> Result<()> {
        if self.status().running {
            return Err(config("Bitte zuerst die laufende Messung stoppen"));
        }
        Ok(())
    }

    fn check_alone(&self) -> Result<()> {
        if self.state().group.is_some() {
            return Err(config("Diese Station gehört schon zu einem Verbund"));
        }
        self.check_idle()
    }

    /// Found a new group with this station as only member.
    pub async fn create(&self) -> Result<()> {
        let _busy = self.0.busy.lock().await;
        self.check_alone()?;
        self.enter(Group {
            id: random_hex::<16>(),
            key: random_hex::<32>(),
            members: BTreeMap::new(),
        });
        self.refresh_all();
        Ok(())
    }

    /// Allow other stations to join: a new code and how long it is valid.
    pub fn invite(&self) -> Result<(String, Duration)> {
        let mut st = self.state();
        if st.group.is_none() {
            return Err(config("Diese Station gehört zu keinem Verbund"));
        }
        let digits = new_code();
        st.code = Some(Code {
            digits: digits.clone(),
            until: Instant::now() + CODE_VALID,
            tries: CODE_TRIES,
        });
        Ok((digits, CODE_VALID))
    }

    /// Groups in the local network that are open for joining.
    pub async fn find(&self) -> Vec<Value> {
        let Some(port) = self.0.opt.discovery else {
            return Vec::new();
        };
        let me = self.state().id.clone();
        discovery::ask(port, None, Duration::from_millis(1500))
            .await
            .into_iter()
            .filter(|(_, a)| a.offen && a.id != me)
            .map(|(addr, a)| json!({ "name": a.name, "adresse": addr }))
            .collect()
    }

    /// Join the group of the station at `addr` (`host` or `host:port`). A
    /// station with several addresses: separated by commas, the first one that
    /// answers counts.
    pub async fn join(&self, addr: &str, code: &str) -> Result<()> {
        let _busy = self.0.busy.lock().await;
        self.check_alone()?;
        let code: String = code.chars().filter(char::is_ascii_digit).collect();
        if code.len() != 6 {
            return Err(config("Der Code hat sechs Ziffern"));
        }
        let addrs: Vec<String> = addr
            .split(',')
            .map(str::trim)
            .filter(|a| !a.is_empty())
            .take(8)
            .map(|a| match a.contains(':') {
                true => a.to_string(),
                false => format!("{a}:{PORT}"),
            })
            .collect();
        let (id, name) = {
            let st = self.state();
            (st.id.clone(), st.name.clone())
        };
        let group =
            tokio::time::timeout(Duration::from_secs(20), peer::join(&addrs, &code, id, name))
                .await
                .map_err(|_| Error::Transport("Die Station antwortet nicht".into()))?
                .map_err(Error::Transport)?;
        if !group.valid() {
            return Err(Error::Transport("Unklare Antwort der Station".into()));
        }
        self.enter(group);
        self.refresh_all();
        Ok(())
    }

    /// Leave the group. The library stays on this station.
    pub async fn leave(&self) -> Result<()> {
        let _busy = self.0.busy.lock().await;
        self.check_idle()?;
        {
            let mut st = self.state();
            let id = st.id.clone();
            let Some(g) = &mut st.group else {
                return Ok(());
            };
            // Also in the own list: otherwise it would contradict the others.
            let me = g.members.get_mut(&id).expect("eigener Eintrag");
            me.gone = true;
            me.changed = stamp(me.changed);
            let msg = peer::Msg::Members {
                list: vec![me.clone()],
            };
            for l in st.links.values() {
                let _ = l.tx.try_send(peer::Out::msg(msg.clone()));
            }
        }
        // Let the farewell arrive.
        tokio::time::sleep(Duration::from_millis(300)).await;
        {
            let mut st = self.state();
            if let Some(s) = st.supervisor.take() {
                s.abort();
            }
            st.group = None;
            st.code = None;
            st.port = None;
            st.links.clear();
            st.numbers.clear();
            st.view = None;
            st.wanted.clear();
            st.sync_error = None;
            self.persist_or_warn(&st);
        }
        self.0.calls.lock().unwrap().clear();
        self.refresh_all();
        Ok(())
    }

    pub fn rename(&self, name: &str) -> Result<()> {
        if name.trim().is_empty() {
            return Err(config("Der Name fehlt"));
        }
        {
            let mut st = self.state();
            let st = &mut *st;
            st.name = clean_name(name);
            if let Some(m) = st.group.as_mut().and_then(|g| g.members.get_mut(&st.id)) {
                m.name = st.name.clone();
                m.changed = stamp(m.changed);
            }
            self.persist_or_warn(st);
        }
        self.members_changed();
        Ok(())
    }

    /// Take a station that is no longer there off the list.
    pub fn forget(&self, id: &str) -> Result<()> {
        {
            let mut st = self.state();
            if st.id == id || st.links.contains_key(id) {
                return Err(config("Diese Station ist gerade verbunden"));
            }
            if let Some(m) = st.group.as_mut().and_then(|g| g.members.get_mut(id)) {
                m.gone = true;
                m.changed = stamp(m.changed);
            }
            self.persist_or_warn(&st);
        }
        self.members_changed();
        Ok(())
    }

    /// Tell members and clients about the new list.
    fn members_changed(&self) {
        let list = {
            let st = self.state();
            match &st.group {
                Some(g) => g.members.values().cloned().collect(),
                None => Vec::new(),
            }
        };
        if !list.is_empty() {
            self.broadcast(peer::Msg::Members { list });
        }
        self.refresh();
    }

    /// End everything at once, like a power cut. Only for tests.
    #[doc(hidden)]
    pub fn cut_for_test(&self) {
        let mut st = self.state();
        if let Some(s) = st.supervisor.take() {
            s.abort();
        }
    }

    /// Port for other stations while the group exists.
    pub fn port(&self) -> Option<u16> {
        self.state().port
    }
}
