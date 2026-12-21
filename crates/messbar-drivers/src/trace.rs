//! Diagnostic recording of the raw bytes between Messbar and a device.
//!
//! When a device misbehaves on site, a recording of every chunk sent to and
//! received from it lets the problem be analysed (and turned into a test)
//! without the hardware. The recording is off by default and costs one atomic
//! load per chunk while off.
//!
//! Every opened device link is wrapped by [`wrap`] (the driver logic does that
//! in its `open`), so all transports are covered: HID, Bluetooth, the Linux
//! `ldusb` nodes and links that the Android app provides.
//!
//! Text format, one chunk per line:
//!
//! ```text
//! # comment (header, device, errors)
//!     12.345 > 01 0a ff
//!     13.020 < 81 0a 00 12
//! ```
//!
//! Time in milliseconds since the recording started, `>` to the device,
//! `<` from the device, bytes in hex. [`parse`] reads it back.

use std::fs::File;
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use async_trait::async_trait;
use messbar_core::{DeviceDescriptor, Result};
use tokio::sync::mpsc;

use crate::link::{OpenLink, PacketLink, INCOMING_CAPACITY};

/// Upper limit of the in-memory copy. A file given to [`start`] gets everything.
pub const MAX_MEMORY: usize = 16 << 20;

static ACTIVE: AtomicBool = AtomicBool::new(false);
/// Incremented by every [`start`], so that each device writes its header once
/// per recording.
static GENERATION: AtomicU64 = AtomicU64::new(0);

struct State {
    start: Instant,
    text: String,
    truncated: bool,
    file: Option<File>,
}

fn state() -> &'static Mutex<State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(|| {
        Mutex::new(State {
            start: Instant::now(),
            text: String::new(),
            truncated: false,
            file: None,
        })
    })
}

/// Start a new recording (discarding the previous one). With `file`, every
/// line is also written there immediately, so nothing is lost on a crash.
pub fn start(file: Option<&Path>) -> io::Result<()> {
    let file = file.map(File::create).transpose()?;
    {
        let mut s = state().lock().unwrap();
        s.start = Instant::now();
        s.text.clear();
        s.truncated = false;
        s.file = file;
        GENERATION.fetch_add(1, Ordering::SeqCst);
        ACTIVE.store(true, Ordering::SeqCst);
    }
    note("Messbar-Diagnose: Rohdaten der Geräteverbindung");
    note(&format!(
        "Version {}, {}/{}, Beginn {} UTC",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        utc_now()
    ));
    note("Zeit in ms seit Beginn, > an das Gerät, < vom Gerät, Bytes hexadezimal");
    Ok(())
}

/// End the recording. Its text stays available through [`text`].
pub fn stop() {
    if is_active() {
        note("Ende der Aufzeichnung");
    }
    ACTIVE.store(false, Ordering::SeqCst);
    state().lock().unwrap().file = None;
}

pub fn is_active() -> bool {
    ACTIVE.load(Ordering::Relaxed)
}

/// The recording so far (or the last one, after [`stop`]).
pub fn text() -> String {
    state().lock().unwrap().text.clone()
}

/// Add a comment line, e.g. an error that is not visible in the bytes.
pub fn note(msg: &str) {
    if is_active() {
        push(&format!("# {msg}"));
    }
}

fn chunk(dir: Direction, bytes: &[u8]) {
    if !is_active() {
        return;
    }
    let t = state().lock().unwrap().start.elapsed().as_secs_f64() * 1000.0;
    push(&format_line(t, dir, bytes));
}

fn format_line(t_ms: f64, dir: Direction, bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut line = format!("{t_ms:10.3} {}", dir.symbol());
    for b in bytes {
        let _ = write!(line, " {b:02x}");
    }
    line
}

fn push(line: &str) {
    let mut s = state().lock().unwrap();
    if let Some(f) = s.file.as_mut() {
        if writeln!(f, "{line}").is_err() {
            s.file = None;
        }
    }
    if s.text.len() + line.len() < MAX_MEMORY {
        s.text.push_str(line);
        s.text.push('\n');
    } else if !s.truncated {
        s.truncated = true;
        s.text
            .push_str("# Speicher voll: weitere Daten nur in der Datei (--trace)\n");
    }
}

/// Direction of a recorded chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    ToDevice,
    FromDevice,
}

impl Direction {
    fn symbol(self) -> char {
        match self {
            Direction::ToDevice => '>',
            Direction::FromDevice => '<',
        }
    }
}

/// One recorded chunk, as read back by [`parse`].
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub t_ms: f64,
    pub dir: Direction,
    pub bytes: Vec<u8>,
}

/// Read a recording back. Comment and empty lines are skipped; a malformed
/// line is an error with its (1-based) line number.
pub fn parse(text: &str) -> std::result::Result<Vec<Entry>, String> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let bad = |what: &str| format!("Zeile {}: {what}", n + 1);
        let mut parts = line.split_whitespace();
        let t_ms = parts
            .next()
            .and_then(|t| t.parse().ok())
            .ok_or_else(|| bad("Zeit fehlt"))?;
        let dir = match parts.next() {
            Some(">") => Direction::ToDevice,
            Some("<") => Direction::FromDevice,
            _ => return Err(bad("Richtung > oder < fehlt")),
        };
        let bytes = parts
            .map(|h| u8::from_str_radix(h, 16).map_err(|_| bad("ungültiges Byte")))
            .collect::<std::result::Result<_, _>>()?;
        out.push(Entry { t_ms, dir, bytes });
    }
    Ok(out)
}

/// Per-device bookkeeping of the wrapper.
struct Tag {
    header: String,
    generation: AtomicU64,
}

impl Tag {
    /// Write the device header once per recording, before its first line.
    fn announce(&self) {
        let g = GENERATION.load(Ordering::SeqCst);
        if is_active() && self.generation.swap(g, Ordering::SeqCst) != g {
            note(&self.header);
        }
    }
}

/// Wrap a freshly opened link so that its traffic is recorded while a
/// recording is active. Without an active recording it only forwards.
pub fn wrap(descriptor: &DeviceDescriptor, opened: OpenLink) -> OpenLink {
    let tag = Arc::new(Tag {
        header: format!(
            "Gerät {} ({}, Treiber {}, {:?})",
            descriptor.id, descriptor.name, descriptor.driver, descriptor.transport
        ),
        generation: AtomicU64::new(0),
    });
    tag.announce();
    note("Verbindung geöffnet");

    let (tx, rx) = mpsc::channel(INCOMING_CAPACITY);
    let mut incoming = opened.incoming;
    let reader_tag = Arc::clone(&tag);
    tokio::spawn(async move {
        while let Some(c) = incoming.recv().await {
            reader_tag.announce();
            chunk(Direction::FromDevice, &c);
            if tx.send(c).await.is_err() {
                break;
            }
        }
        note("Gerät hat die Verbindung beendet");
    });

    OpenLink {
        link: Arc::new(TracedLink {
            inner: opened.link,
            tag,
        }),
        incoming: rx,
    }
}

struct TracedLink {
    inner: Arc<dyn PacketLink>,
    tag: Arc<Tag>,
}

#[async_trait]
impl PacketLink for TracedLink {
    async fn send(&self, packet: &[u8]) -> Result<()> {
        self.tag.announce();
        chunk(Direction::ToDevice, packet);
        let r = self.inner.send(packet).await;
        if let Err(e) = &r {
            note(&format!("Senden fehlgeschlagen: {e}"));
        }
        r
    }

    async fn close(&self) -> Result<()> {
        self.tag.announce();
        note("Verbindung wird geschlossen");
        self.inner.close().await
    }
}

/// `YYYY-MM-DD HH:MM:SS` in UTC, without a date library.
fn utc_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let (days, rem) = (secs / 86_400, secs % 86_400);
    // Civil date from days since 1970-01-01 (H. Hinnant's algorithm).
    let z = days as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_round_trip() {
        let line = format_line(12.3456, Direction::ToDevice, &[0x01, 0xab, 0x00]);
        assert_eq!(line, "    12.346 > 01 ab 00");
        let text = format!("# Kopf\n\n{line}\n     1.000 <\n");
        let entries = parse(&text).unwrap();
        assert_eq!(
            entries,
            vec![
                Entry {
                    t_ms: 12.346,
                    dir: Direction::ToDevice,
                    bytes: vec![1, 0xab, 0]
                },
                Entry {
                    t_ms: 1.0,
                    dir: Direction::FromDevice,
                    bytes: vec![]
                },
            ]
        );
    }

    #[test]
    fn parse_reports_line_numbers() {
        assert_eq!(
            parse("# a\n1.0 ? 00").unwrap_err(),
            "Zeile 2: Richtung > oder < fehlt"
        );
        assert_eq!(parse("1.0 > zz").unwrap_err(), "Zeile 1: ungültiges Byte");
    }

    #[test]
    fn utc_format() {
        let s = utc_now();
        assert_eq!(s.len(), 19);
        assert!(s.starts_with("20"), "{s}");
    }
}
