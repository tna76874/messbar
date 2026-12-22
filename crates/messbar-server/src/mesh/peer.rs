//! Connections to the other members: finding and keeping them, exchanging
//! devices, values and library entries.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, Semaphore};
use tokio::task::JoinSet;

use super::channel::{self, Accepted, Receiver, Sender};
use super::run::RunInfo;
use super::{
    clean_name, now_us, random, stamp, Group, Link, Member, Mesh, RemoteDevice, MAX_ADDRS,
};
use crate::store::{Entry, Merge, StoreError};

const VERSION: u32 = 1;
const HANDSHAKE: Duration = Duration::from_secs(8);
const PING_EVERY: Duration = Duration::from_secs(2);
/// Without any message for this long the connection counts as lost.
const SILENCE: Duration = Duration::from_secs(9);
const COLLECT_EVERY: Duration = Duration::from_millis(50);
const DIAL_EVERY: Duration = Duration::from_secs(2);
const SEARCH_EVERY: Duration = Duration::from_secs(15);
const QUEUE: usize = 1024;
const FILE_PART: usize = 256 << 10;

/// Messages between members. Values and file contents follow the JSON as
/// bytes.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "art", rename_all = "lowercase")]
pub enum Msg {
    /// First message of both sides.
    Hello {
        version: u32,
        id: String,
        name: String,
        port: Option<u16>,
    },
    /// Answer to a station that joins with the pairing code.
    Welcome {
        gruppe: String,
        key: String,
        members: Vec<Member>,
    },
    Ping {
        t: i64,
    },
    Pong {
        t: i64,
        now: i64,
    },
    Members {
        list: Vec<Member>,
    },
    Device {
        device: Option<RemoteDevice>,
        /// The measurement it took part in last.
        run: Option<String>,
        running: bool,
    },
    Run {
        info: RunInfo,
        fresh: bool,
    },
    /// A start failed at another station.
    Abort {
        run: String,
    },
    /// Send the values of a measurement, now and as they arrive.
    Pull {
        run: String,
        have: Vec<(u8, u64)>,
    },
    Samples {
        run: String,
        channel: u8,
        from: u64,
    },
    /// Library entries that are new or changed.
    Index {
        entries: Vec<Entry>,
    },
    Call {
        nr: u64,
        what: Call,
    },
    Reply {
        nr: u64,
        value: Value,
        error: Option<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "was", rename_all = "lowercase")]
pub enum Call {
    Scan {
        secs: f64,
    },
    Connect {
        id: String,
    },
    Disconnect,
    Start {
        run: String,
        /// On the clock of the receiver.
        at: i64,
        period: f64,
        channels: Vec<u8>,
    },
    /// Part of a library file.
    File {
        id: String,
        offset: u64,
    },
}

pub struct Out {
    msg: Msg,
    bytes: Vec<u8>,
}

impl Out {
    pub fn msg(msg: Msg) -> Self {
        Self {
            msg,
            bytes: Vec::new(),
        }
    }
}

fn encode(o: &Out) -> Vec<u8> {
    let head = serde_json::to_vec(&o.msg).unwrap_or_default();
    let mut out = (head.len() as u32).to_be_bytes().to_vec();
    out.extend(head);
    out.extend_from_slice(&o.bytes);
    out
}

/// `None` inside: a message this version does not know.
fn decode(data: &[u8]) -> io::Result<(Option<Msg>, &[u8])> {
    let bad = || io::Error::new(io::ErrorKind::InvalidData, "unlesbare Nachricht");
    let (n, rest) = data.split_first_chunk::<4>().ok_or_else(bad)?;
    let n = u32::from_be_bytes(*n) as usize;
    let head = rest.get(..n).ok_or_else(bad)?;
    let msg = serde_json::from_slice(head)
        .map_err(|e| tracing::debug!("Nachricht übergangen: {e}"))
        .ok();
    Ok((msg, &rest[n..]))
}

async fn recv(rx: &mut Receiver) -> io::Result<(Option<Msg>, Vec<u8>)> {
    let data = rx.recv().await?;
    let (msg, bytes) = decode(&data)?;
    Ok((msg, bytes.to_vec()))
}

async fn send(tx: &mut Sender, msg: Msg) -> io::Result<()> {
    tx.send(&encode(&Out::msg(msg))).await
}

/// First of the addresses that answers.
async fn connect(addrs: &[String]) -> Result<TcpStream, String> {
    let mut error = "Adresse fehlt".to_string();
    for addr in addrs {
        // A lone address may take its time, several must not add up.
        let wait = Duration::from_secs(if addrs.len() > 1 { 2 } else { 10 });
        error = match tokio::time::timeout(wait, TcpStream::connect(addr)).await {
            Ok(Ok(s)) => return Ok(s),
            Ok(Err(e)) => format!("Station {addr} nicht erreichbar: {e}"),
            Err(_) => format!("Station {addr} antwortet nicht"),
        };
    }
    Err(error)
}

/// Ask the station at one of `addrs` for membership.
pub async fn join(addrs: &[String], code: &str, id: String, name: String) -> Result<Group, String> {
    let stream = connect(addrs).await?;
    let refused = |e: io::Error| {
        tracing::info!("Beitritt abgelehnt: {e}");
        "Beitritt abgelehnt. Stimmt der Code, und wird er dort noch angezeigt?".to_string()
    };
    let (mut tx, mut rx) = channel::join(stream, code).await.map_err(refused)?;
    let hello = Msg::Hello {
        version: VERSION,
        id,
        name,
        port: None,
    };
    send(&mut tx, hello).await.map_err(refused)?;
    match recv(&mut rx).await.map_err(refused)?.0 {
        Some(Msg::Welcome {
            gruppe,
            key,
            members,
        }) => Ok(Group {
            id: gruppe,
            key,
            members: members.into_iter().map(|m| (m.id.clone(), m)).collect(),
        }),
        _ => Err("Die Stationen haben unterschiedliche Messbar-Versionen".into()),
    }
}

/// Everything that runs while the station belongs to a group. Aborting it
/// ends all connections.
pub async fn supervise(mesh: Mesh) {
    let opt = mesh.0.opt.clone();
    let any = |p| SocketAddr::from(([0, 0, 0, 0], p));
    let listener = match TcpListener::bind(any(opt.port)).await {
        Ok(l) => Ok(l),
        Err(_) => TcpListener::bind(any(0)).await,
    };
    let listener = match listener {
        Ok(l) => Some(l),
        Err(e) => {
            // Connections to others are still possible.
            tracing::warn!("Kein Port für andere Stationen: {e}");
            None
        }
    };
    let port = listener
        .as_ref()
        .and_then(|l| l.local_addr().ok())
        .map(|a| a.port());
    mesh.state().port = port;
    if let Some(p) = port {
        tracing::info!("Verbund: Port {p} für andere Stationen");
    }

    let mut tasks: JoinSet<()> = JoinSet::new();
    if let (Some(d), Some(_)) = (opt.discovery, port) {
        match super::discovery::listen(d) {
            Ok(s) => {
                let m = mesh.clone();
                tasks.spawn(super::discovery::answer(s, move || me(&m)));
            }
            Err(e) => tracing::warn!("Station nicht auffindbar: {e}"),
        }
    }
    tasks.spawn(collect(mesh.clone()));
    tasks.spawn(fetch(mesh.clone()));

    // Unproven connections cost memory: only some at a time.
    let unproven = Arc::new(Semaphore::new(32));
    let mut tick = tokio::time::interval(DIAL_EVERY);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut waiting: HashMap<String, Instant> = HashMap::new();
    let mut searched = Instant::now();
    let mut first = true;
    let dialing: Arc<Mutex<HashSet<String>>> = Arc::default();
    loop {
        let accept = async {
            match &listener {
                Some(l) => l.accept().await,
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            r = accept => match r {
                Ok((stream, from)) => {
                    let Ok(permit) = Arc::clone(&unproven).try_acquire_owned() else { continue };
                    tasks.spawn(serve(mesh.clone(), stream, from, permit));
                }
                Err(e) => {
                    tracing::warn!("Verbindung nicht angenommen: {e}");
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            },
            _ = tick.tick() => {
                let missing = missing(&mesh);
                waiting.retain(|id, _| missing.iter().any(|m| m.id == *id));
                let my_id = mesh.state().id.clone();
                for m in &missing {
                    let since = *waiting.entry(m.id.clone()).or_insert_with(Instant::now);
                    // One side begins, else both would connect at the same
                    // time and close each other's connection again.
                    let my_turn = first || my_id < m.id || since.elapsed() > Duration::from_secs(5);
                    if my_turn && !m.addrs.is_empty() && dialing.lock().unwrap().insert(m.id.clone()) {
                        tasks.spawn(dial(mesh.clone(), m.clone(), Arc::clone(&dialing)));
                    }
                }
                if let Some(d) = opt.discovery {
                    if !missing.is_empty() && (first || searched.elapsed() > SEARCH_EVERY) {
                        searched = Instant::now();
                        tasks.spawn(search(mesh.clone(), d));
                    }
                }
                first = false;
            }
            Some(_) = tasks.join_next() => {}
        }
    }
}

fn me(mesh: &Mesh) -> Option<super::discovery::Me> {
    let st = mesh.state();
    Some(super::discovery::Me {
        id: st.id.clone(),
        name: st.name.clone(),
        gruppe: st.group.as_ref()?.id.clone(),
        port: st.port?,
        offen: st
            .code
            .as_ref()
            .is_some_and(|c| c.tries > 0 && c.until > Instant::now()),
    })
}

/// Members without a connection.
fn missing(mesh: &Mesh) -> Vec<Member> {
    let st = mesh.state();
    let members = st.group.iter().flat_map(|g| g.members.values());
    members
        .filter(|m| !m.gone && m.id != st.id && !st.links.contains_key(&m.id))
        .cloned()
        .collect()
}

/// Members may have got a new address.
async fn search(mesh: Mesh, port: u16) {
    let Some(group) = mesh.state().group.as_ref().map(|g| g.id.clone()) else {
        return;
    };
    for (addr, a) in super::discovery::ask(port, Some(group), Duration::from_secs(1)).await {
        let mut st = mesh.state();
        if let Some(m) = st.group.as_mut().and_then(|g| g.members.get_mut(&a.id)) {
            // Unproven, so only tried and not passed on.
            if !m.addrs.contains(&addr) {
                m.addrs.insert(0, addr);
                m.addrs.truncate(MAX_ADDRS);
            }
        }
    }
}

fn group_keys(mesh: &Mesh) -> Option<(channel::GroupId, channel::Key)> {
    let st = mesh.state();
    let g = st.group.as_ref()?;
    Some((g.id_bytes(), g.key_bytes()))
}

async fn dial(mesh: Mesh, m: Member, dialing: Arc<Mutex<HashSet<String>>>) {
    let mut open = None;
    if let Some((group, key)) = group_keys(&mesh) {
        for addr in &m.addrs {
            let attempt = async {
                let stream = TcpStream::connect(addr).await?;
                let (mut tx, mut rx) = channel::connect(stream, &group, &key).await?;
                let hello = greet(&mesh, &mut tx, &mut rx).await?;
                io::Result::Ok((tx, rx, hello))
            };
            match tokio::time::timeout(Duration::from_secs(4), attempt).await {
                Ok(Ok(c)) => {
                    open = Some((c, *addr));
                    break;
                }
                Ok(Err(e)) => tracing::debug!("{} unter {addr}: {e}", m.name),
                Err(_) => tracing::debug!("{} unter {addr}: keine Antwort", m.name),
            }
        }
    }
    dialing.lock().unwrap().remove(&m.id);
    if let Some(((tx, rx, hello), addr)) = open {
        run_link(mesh, tx, rx, hello, addr).await;
    }
}

struct Hello {
    id: String,
    name: String,
    port: Option<u16>,
}

async fn greet(mesh: &Mesh, tx: &mut Sender, rx: &mut Receiver) -> io::Result<Hello> {
    let mine = {
        let st = mesh.state();
        Msg::Hello {
            version: VERSION,
            id: st.id.clone(),
            name: st.name.clone(),
            port: st.port,
        }
    };
    send(tx, mine).await?;
    read_hello(mesh, rx).await
}

async fn read_hello(mesh: &Mesh, rx: &mut Receiver) -> io::Result<Hello> {
    match recv(rx).await?.0 {
        Some(Msg::Hello {
            version: VERSION,
            id,
            name,
            port,
        }) if id != mesh.state().id && id.len() <= 64 => Ok(Hello {
            id,
            name: clean_name(&name),
            port,
        }),
        Some(Msg::Hello { version, name, .. }) if version != VERSION => {
            tracing::warn!("{name} hat eine andere Messbar-Version und kann nicht mitmachen");
            Err(io::ErrorKind::Unsupported.into())
        }
        _ => Err(io::ErrorKind::InvalidData.into()),
    }
}

async fn serve(
    mesh: Mesh,
    stream: TcpStream,
    from: SocketAddr,
    permit: tokio::sync::OwnedSemaphorePermit,
) {
    let Some((group, key)) = group_keys(&mesh) else {
        return;
    };
    // Every attempt counts, also one that is broken off.
    let code = || {
        let mut st = mesh.state();
        let c = st.code.as_mut()?;
        if c.tries == 0 || c.until < Instant::now() {
            return None;
        }
        c.tries -= 1;
        Some(c.digits.clone())
    };
    let greeting = async {
        match channel::accept(stream, &group, &key, code).await? {
            Accepted::Member(mut tx, mut rx) => {
                let hello = greet(&mesh, &mut tx, &mut rx).await?;
                io::Result::Ok(Some((tx, rx, hello)))
            }
            Accepted::Joining(mut tx, mut rx) => {
                if let Some(c) = &mut mesh.state().code {
                    c.tries = super::CODE_TRIES;
                }
                let hello = read_hello(&mesh, &mut rx).await?;
                tracing::info!("{} ist dem Verbund beigetreten", hello.name);
                note_member(&mesh, &hello, None);
                let welcome = {
                    let st = mesh.state();
                    let g = st.group.as_ref().ok_or(io::ErrorKind::NotConnected)?;
                    let mut members: Vec<Member> = g.members.values().cloned().collect();
                    // The joining station sees which address reaches this one.
                    if let (Some(m), Some(port)) =
                        (members.iter_mut().find(|m| m.id == st.id), st.port)
                    {
                        if let Ok(a) = tx.local_addr() {
                            m.addrs = vec![SocketAddr::new(a.ip(), port)];
                        }
                    }
                    Msg::Welcome {
                        gruppe: g.id.clone(),
                        key: g.key.clone(),
                        members,
                    }
                };
                send(&mut tx, welcome).await?;
                // Wait for the other side to read it and close.
                let _ = rx.recv().await;
                Ok(None)
            }
        }
    };
    let r = tokio::time::timeout(HANDSHAKE, greeting).await;
    drop(permit);
    match r {
        Ok(Ok(Some((tx, rx, hello)))) => {
            let addr = SocketAddr::new(from.ip(), hello.port.unwrap_or(0));
            run_link(mesh, tx, rx, hello, addr).await;
        }
        Ok(Ok(None)) => {}
        Ok(Err(e)) => tracing::info!("Verbindung von {from} abgelehnt: {e}"),
        Err(_) => tracing::debug!("Verbindung von {from}: keine Antwort"),
    }
}

/// Enter what a station said about itself, and the address that worked.
fn note_member(mesh: &Mesh, hello: &Hello, addr: Option<SocketAddr>) {
    let changed = {
        let mut st = mesh.state();
        let Some(g) = &mut st.group else { return };
        let old = g.members.get(&hello.id).cloned();
        let mut m = old.clone().unwrap_or(Member {
            id: hello.id.clone(),
            name: String::new(),
            addrs: Vec::new(),
            changed: 0,
            gone: false,
        });
        m.name = hello.name.clone();
        m.gone = false;
        if let Some(a) = addr.filter(|a| a.port() != 0) {
            m.addrs.retain(|x| *x != a);
            m.addrs.insert(0, a);
            m.addrs.truncate(MAX_ADDRS);
        }
        if old.as_ref() == Some(&m) {
            false
        } else {
            m.changed = stamp(m.changed);
            g.members.insert(m.id.clone(), m);
            mesh.persist_or_warn(&st);
            true
        }
    };
    if changed {
        mesh.members_changed();
    }
}

/// Exchange everything with a member until the connection ends.
async fn run_link(mesh: Mesh, mut tx: Sender, mut rx: Receiver, hello: Hello, addr: SocketAddr) {
    let peer = hello.id.clone();
    let nr = u64::from_le_bytes(random());
    let (out, mut queue) = mpsc::channel::<Out>(QUEUE);
    {
        let mut st = mesh.state();
        if st.group.is_none() {
            return;
        }
        // Replaces an old connection, which ends with its queue.
        let old = st.links.insert(
            peer.clone(),
            Link {
                nr,
                tx: out.clone(),
                offset: 0,
                rtt: None,
                device: None,
                measuring: false,
                files: HashSet::new(),
            },
        );
        if old.is_some() {
            tracing::debug!("{} hat sich neu verbunden", hello.name);
        }
    }
    let _guard = LinkGuard {
        mesh: mesh.clone(),
        peer: peer.clone(),
        nr,
    };
    note_member(&mesh, &hello, Some(addr));
    {
        let st = mesh.state();
        let mut hellos = Vec::new();
        if let Some(g) = &st.group {
            hellos.push(Msg::Members {
                list: g.members.values().cloned().collect(),
            });
        }
        if let Some(v) = &st.view {
            hellos.push(Msg::Run {
                info: v.info.clone(),
                fresh: false,
            });
            if v.has_source(&peer) {
                hellos.push(Msg::Pull {
                    run: v.info.id.clone(),
                    have: v.have(&peer),
                });
            }
        }
        for m in hellos {
            let _ = out.try_send(Out::msg(m));
        }
    }
    let _ = out.try_send(Out::msg(mesh.device_msg()));
    mesh.refresh();

    // What the other side wants to have of the own recording.
    let pull: Mutex<Option<(String, BTreeMap<u8, u64>)>> = Mutex::new(None);
    let reader = async {
        let mut clock = Clock::default();
        let mut fresh = true;
        loop {
            let (msg, bytes) = tokio::time::timeout(SILENCE, recv(&mut rx))
                .await
                .map_err(|_| io::Error::from(io::ErrorKind::TimedOut))??;
            let Some(msg) = msg else { continue };
            match msg {
                Msg::Pong { t, now } => {
                    let (offset, rtt) = clock.add(t, now, now_us());
                    let first = {
                        let mut st = mesh.state();
                        match st.links.get_mut(&peer).filter(|l| l.nr == nr) {
                            Some(l) => {
                                let first = l.rtt.is_none();
                                l.offset = offset;
                                l.rtt = Some(rtt);
                                first
                            }
                            None => false,
                        }
                    };
                    if first {
                        mesh.refresh();
                    }
                }
                Msg::Pull { run, have } => {
                    *pull.lock().unwrap() = Some((run, have.into_iter().collect()));
                }
                Msg::Device {
                    device,
                    run,
                    running,
                } => {
                    on_device(&mesh, &peer, nr, device, run, running, fresh);
                    fresh = false;
                }
                other => handle(&mesh, &peer, nr, &out, other, bytes),
            }
        }
        #[allow(unreachable_code)]
        io::Result::Ok(())
    };
    let writer = async {
        while let Some(o) = queue.recv().await {
            tx.send(&encode(&o)).await?;
        }
        io::Result::Ok(())
    };
    let pinger = async {
        for i in 0u32.. {
            if out.send(Out::msg(Msg::Ping { t: now_us() })).await.is_err() {
                break;
            }
            // A good estimate of the clock soon after connecting.
            let pause = if i < 8 {
                Duration::from_millis(60)
            } else {
                PING_EVERY
            };
            tokio::time::sleep(pause).await;
        }
    };
    let values = async {
        let mut tick = tokio::time::interval(COLLECT_EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            // The other side reads too slowly: wait, nothing gets lost.
            if out.capacity() < QUEUE / 2 {
                continue;
            }
            send_values(&mesh, &out, &pull);
        }
    };
    // Ends when a newer connection takes the place of this one.
    let replaced = async {
        loop {
            tokio::time::sleep(Duration::from_millis(500)).await;
            if mesh.state().links.get(&peer).is_none_or(|l| l.nr != nr) {
                break;
            }
        }
    };
    let index = send_index(&mesh, &out);
    let why = tokio::select! {
        r = reader => r.err(),
        r = writer => r.err(),
        _ = pinger => None,
        _ = values => None,
        _ = index => None,
        _ = replaced => None,
    };
    tracing::info!(
        "Verbindung zu {} beendet{}",
        hello.name,
        why.map(|e| format!(": {e}")).unwrap_or_default()
    );
}

/// Removes the connection however it ends.
struct LinkGuard {
    mesh: Mesh,
    peer: String,
    nr: u64,
}

impl Drop for LinkGuard {
    fn drop(&mut self) {
        self.mesh
            .0
            .calls
            .lock()
            .unwrap()
            .retain(|_, (nr, _)| *nr != self.nr);
        let mine = {
            let mut st = self.mesh.state();
            let mine = st.links.get(&self.peer).is_some_and(|l| l.nr == self.nr);
            if mine {
                st.links.remove(&self.peer);
            }
            mine
        };
        if mine {
            self.mesh.refresh();
        }
    }
}

/// Difference between two clocks. The answer that was fastest among the last
/// ones is the least disturbed by the network.
#[derive(Default)]
struct Clock(VecDeque<(i64, i64)>);

impl Clock {
    fn add(&mut self, sent: i64, theirs: i64, now: i64) -> (i64, Duration) {
        let rtt = (now - sent).max(0);
        self.0.push_back((rtt, theirs - sent - rtt / 2));
        if self.0.len() > 16 {
            self.0.pop_front();
        }
        let &(rtt, offset) = self.0.iter().min().expect("eben eingetragen");
        (offset, Duration::from_micros(rtt as u64))
    }
}

fn on_device(
    mesh: &Mesh,
    peer: &str,
    nr: u64,
    device: Option<RemoteDevice>,
    run: Option<String>,
    running: bool,
    fresh: bool,
) {
    {
        let mut st = mesh.state();
        let Some(l) = st.links.get_mut(peer).filter(|l| l.nr == nr) else {
            return;
        };
        l.device = device;
        l.measuring = running;
        if let Some(v) = &mut st.view {
            v.report(peer, run.as_deref(), running, fresh);
        }
    }
    mesh.refresh();
}

fn send_values(
    mesh: &Mesh,
    out: &mpsc::Sender<Out>,
    pull: &Mutex<Option<(String, BTreeMap<u8, u64>)>>,
) {
    const MAX: usize = 8000;
    let mut pull = pull.lock().unwrap();
    let Some((run, have)) = &mut *pull else {
        return;
    };
    // Held while reading: a new start must not slip in between.
    let st = mesh.state();
    if st.own_run.as_ref() != Some(run) {
        return;
    }
    for (channel, from) in have {
        let values = mesh.0.station.values(*channel, *from as usize, MAX);
        if values.is_empty() {
            continue;
        }
        let o = Out {
            msg: Msg::Samples {
                run: run.clone(),
                channel: *channel,
                from: *from,
            },
            bytes: values.iter().flat_map(|v| v.to_le_bytes()).collect(),
        };
        if out.try_send(o).is_ok() {
            *from += values.len() as u64;
        }
    }
}

fn handle(mesh: &Mesh, peer: &str, nr: u64, out: &mpsc::Sender<Out>, msg: Msg, bytes: Vec<u8>) {
    match msg {
        Msg::Ping { t } => {
            let _ = out.try_send(Out::msg(Msg::Pong { t, now: now_us() }));
        }
        Msg::Members { list } => {
            let changed = {
                let mut st = mesh.state();
                let id = st.id.clone();
                let changed = st.group.as_mut().is_some_and(|g| g.merge(&id, list));
                if changed {
                    mesh.persist_or_warn(&st);
                }
                changed
            };
            if changed {
                mesh.members_changed();
            }
        }
        Msg::Run { info, fresh } => mesh.adopt(info, fresh),
        Msg::Abort { run } => {
            let mesh = mesh.clone();
            tokio::spawn(async move { mesh.stop_run(&run).await });
        }
        Msg::Samples { run, channel, from } => {
            let values: Vec<f64> = bytes
                .chunks_exact(8)
                .map(|b| f64::from_le_bytes(b.try_into().expect("8 Bytes")))
                .collect();
            let mut st = mesh.state();
            if let Some(v) = st.view.as_mut().filter(|v| v.info.id == run) {
                let data = v.add(peer, channel, from, &values);
                if !data.is_empty() {
                    mesh.emit(crate::station::Event::Samples { data });
                }
            }
        }
        Msg::Index { entries } => {
            let mesh = mesh.clone();
            let peer = peer.to_string();
            tokio::spawn(async move { take_index(&mesh, &peer, nr, entries).await });
        }
        Msg::Call { nr, what } => {
            let (mesh, out) = (mesh.clone(), out.clone());
            tokio::spawn(async move {
                let (value, bytes, error) = match answer(&mesh, what).await {
                    Ok((v, b)) => (v, b, None),
                    Err(e) => (Value::Null, Vec::new(), Some(e)),
                };
                let msg = Msg::Reply { nr, value, error };
                let _ = out.send(Out { msg, bytes }).await;
            });
        }
        Msg::Reply {
            nr: call,
            value,
            error,
        } => {
            let mut calls = mesh.0.calls.lock().unwrap();
            // Only the asked station may answer.
            if calls.get(&call).is_some_and(|(link, _)| *link == nr) {
                let (_, tx) = calls.remove(&call).expect("eben gefunden");
                let _ = tx.send(match error {
                    Some(e) => Err(e),
                    None => Ok((value, bytes)),
                });
            }
        }
        Msg::Hello { .. }
        | Msg::Welcome { .. }
        | Msg::Pong { .. }
        | Msg::Pull { .. }
        | Msg::Device { .. } => {}
    }
}

async fn answer(mesh: &Mesh, what: Call) -> super::Answer {
    let text = |e: messbar_core::Error| e.to_string();
    let station = &mesh.0.station;
    let none = Vec::new;
    match what {
        Call::Scan { secs } => {
            let t = Duration::from_secs_f64(if secs.is_finite() {
                secs.clamp(0.0, 30.0)
            } else {
                3.0
            });
            Ok((json!(station.scan(t).await), none()))
        }
        Call::Connect { id } => station
            .connect(id)
            .await
            .map(|()| (Value::Null, none()))
            .map_err(text),
        Call::Disconnect => station
            .disconnect()
            .await
            .map(|()| (Value::Null, none()))
            .map_err(text),
        Call::Start {
            run,
            at,
            period,
            channels,
        } => mesh
            .start_own(run, at, period, channels)
            .await
            .map(|d| (json!(d), none()))
            .map_err(text),
        Call::File { id, offset } => {
            let part = blocking(mesh, move |s| s.read_part(&id, offset, FILE_PART)).await;
            part.map(|b| (Value::Null, b)).map_err(|e| e.to_string())
        }
    }
}

// ------------------------------------------------------------------ library

/// Run a library operation outside the async threads.
async fn blocking<T: Send + 'static>(
    mesh: &Mesh,
    f: impl FnOnce(&crate::Store) -> Result<T, StoreError> + Send + 'static,
) -> Result<T, StoreError> {
    let store = mesh.0.store.clone().ok_or(StoreError::NotFound)?;
    tokio::task::spawn_blocking(move || f(&store))
        .await
        .unwrap_or_else(|e| Err(StoreError::Io(io::Error::other(e))))
}

/// Tell the other side about all entries, later about each change.
async fn send_index(mesh: &Mesh, out: &mpsc::Sender<Out>) {
    if mesh.0.store.is_none() {
        std::future::pending::<()>().await;
    }
    let mut changes = mesh.0.library.subscribe();
    let mut sent: HashMap<String, Entry> = HashMap::new();
    loop {
        changes.mark_unchanged();
        match blocking(mesh, |s| s.all()).await {
            Ok(all) => {
                let new: Vec<Entry> = all
                    .into_iter()
                    .filter(|e| sent.get(&e.id) != Some(e))
                    .collect();
                for part in new.chunks(500) {
                    let msg = Msg::Index {
                        entries: part.to_vec(),
                    };
                    if out.send(Out::msg(msg)).await.is_err() {
                        return;
                    }
                }
                sent.extend(new.into_iter().map(|e| (e.id.clone(), e)));
            }
            Err(e) => tracing::warn!("Sammlung nicht lesbar: {e}"),
        }
        if changes.changed().await.is_err() {
            return;
        }
    }
}

async fn take_index(mesh: &Mesh, peer: &str, nr: u64, entries: Vec<Entry>) {
    if mesh.0.store.is_none() {
        return;
    }
    let checked = blocking(mesh, move |s| {
        Ok(entries
            .into_iter()
            .map(|e| (s.merge(&e), e))
            .collect::<Vec<_>>())
    })
    .await;
    let Ok(checked) = checked else { return };
    let mut applied = false;
    {
        let mut st = mesh.state();
        let st = &mut *st;
        let Some(l) = st.links.get_mut(peer).filter(|l| l.nr == nr) else {
            return;
        };
        for (r, e) in checked {
            if e.deleted {
                l.files.remove(&e.id);
            } else {
                l.files.insert(e.id.clone());
            }
            match r {
                Ok(Merge::Known) => {}
                Ok(Merge::Applied) => {
                    applied = true;
                    st.wanted.remove(&e.id);
                }
                Ok(Merge::NeedsContent) => {
                    let newer = st.wanted.get(&e.id).is_none_or(|w| w.changed < e.changed);
                    if newer {
                        st.wanted.insert(e.id.clone(), e);
                    }
                }
                Err(e) => tracing::warn!("Eintrag von anderer Station: {e}"),
            }
        }
    }
    if applied {
        mesh.library_changed();
    }
    mesh.refresh();
    mesh.0.fetch.notify_one();
}

/// Fetch missing files one after the other in the background.
async fn fetch(mesh: Mesh) {
    loop {
        // Smallest first: recordings should not wait for a large catalogue.
        let next = {
            let st = mesh.state();
            let source = |id: &String| {
                st.links
                    .iter()
                    .find(|(_, l)| l.files.contains(id))
                    .map(|(p, _)| p.clone())
            };
            st.wanted
                .values()
                .filter_map(|e| Some((e.size, e.clone(), source(&e.id)?)))
                .min_by_key(|(size, ..)| *size)
        };
        let Some((_, entry, peer)) = next else {
            mesh.0.fetch.notified().await;
            continue;
        };
        match fetch_one(&mesh, &entry, &peer).await {
            Ok(()) => {
                {
                    let mut st = mesh.state();
                    // A newer name may have arrived meanwhile.
                    if st.wanted.get(&entry.id).is_some_and(|w| *w == entry) {
                        st.wanted.remove(&entry.id);
                    }
                    st.sync_error = None;
                }
                mesh.library_changed();
                mesh.refresh();
            }
            Err(FetchError::Source(e)) => {
                tracing::info!("{} nicht erhalten: {e}", entry.name);
                // Try another station; this one tells when it has it again.
                if let Some(l) = mesh.state().links.get_mut(&peer) {
                    l.files.remove(&entry.id);
                }
            }
            Err(FetchError::Own(e)) => {
                tracing::warn!("{} nicht gespeichert: {e}", entry.name);
                mesh.state().sync_error = Some(e);
                mesh.refresh();
                // Until there is room again.
                tokio::time::sleep(Duration::from_secs(60)).await;
            }
        }
    }
}

enum FetchError {
    Source(String),
    Own(String),
}

async fn fetch_one(mesh: &Mesh, entry: &Entry, peer: &str) -> Result<(), FetchError> {
    let own = |e: StoreError| FetchError::Own(e.to_string());
    let id = entry.id.clone();
    let path = blocking(mesh, move |s| {
        let p = s.part(&id)?;
        std::fs::File::create(&p)?;
        Ok(p)
    })
    .await
    .map_err(own)?;
    let mut offset = 0;
    let result = async {
        while offset < entry.size {
            let call = Call::File {
                id: entry.id.clone(),
                offset,
            };
            let (_, part) = mesh
                .call(peer, call, Duration::from_secs(30))
                .await
                .map_err(FetchError::Source)?;
            offset += part.len() as u64;
            if part.is_empty() || offset > entry.size {
                return Err(FetchError::Source("falsche Länge".into()));
            }
            let p = path.clone();
            blocking(mesh, move |_| {
                use std::io::Write;
                let mut f = std::fs::File::options().append(true).open(p)?;
                Ok(f.write_all(&part)?)
            })
            .await
            .map_err(own)?;
        }
        let e = entry.clone();
        blocking(mesh, move |s| s.import(&e))
            .await
            .map_err(|e| match e {
                StoreError::Rejected(r) if r.contains("beschädigt") => {
                    FetchError::Source(r.into())
                }
                e => own(e),
            })
    }
    .await;
    if result.is_err() {
        let _ = std::fs::remove_file(&path);
    }
    result
}

/// Copy the values of the own device into the common recording.
async fn collect(mesh: Mesh) {
    let mut tick = tokio::time::interval(COLLECT_EVERY);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        mesh.collect_own();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clock_uses_the_fastest_answer() {
        let mut c = Clock::default();
        // Their clock is 1000 ahead; the way back takes long once.
        assert_eq!(c.add(0, 1050, 900).0, 600);
        assert_eq!(c.add(1000, 2010, 1020), (1000, Duration::from_micros(20)));
        assert_eq!(c.add(2000, 3400, 2500).0, 1000);
    }

    #[test]
    fn unknown_messages_are_skipped() {
        let mut data = encode(&Out {
            msg: Msg::Abort { run: "x".into() },
            bytes: vec![1, 2],
        });
        let (m, b) = decode(&data).unwrap();
        assert!(matches!(m, Some(Msg::Abort { .. })) && b == [1, 2]);
        data[10] = b'?';
        assert!(decode(&data).unwrap().0.is_none());
        assert!(decode(&data[..3]).is_err());
        assert!(decode(&[0, 0, 1, 0, b'{']).is_err());
    }
}
