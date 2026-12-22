//! The station's library: recordings, project files and catalogues on disk.
//!
//! Every entry is two files named after the SHA-256 of its content:
//! `<id>.bin` and `<id>.json` (name, kind, times). The folder is the only
//! state, so several programs may use it and one damaged file harms nothing
//! else. Deleted entries leave a marker (`deleted`), and `changed` tells which
//! of two versions of a name is newer: stations of a group exchange their
//! libraries with both (see [`crate::mesh`]).

use std::fs;
use std::io::{self, Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Largest single file.
pub const MAX_FILE: usize = 200 << 20;
/// Largest library. The station may be open to a whole school network.
const MAX_TOTAL: u64 = 4 << 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Recording made with Messbar.
    Messung,
    /// Project file of another program.
    Projekt,
    /// Package of sample files.
    Katalog,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// SHA-256 of the content, lower-case hex.
    pub id: String,
    pub kind: Kind,
    pub name: String,
    /// Short description for lists.
    #[serde(default)]
    pub info: String,
    pub size: u64,
    /// Milliseconds since 1970.
    pub created: u64,
    pub changed: u64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub deleted: bool,
}

#[derive(Debug)]
pub enum StoreError {
    NotFound,
    /// The request cannot be fulfilled; German sentence for the user.
    Rejected(&'static str),
    Io(io::Error),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotFound => f.write_str("Dieser Eintrag ist nicht mehr vorhanden."),
            Self::Rejected(why) => f.write_str(why),
            Self::Io(e) => write!(f, "Speichern oder Lesen fehlgeschlagen: {e}"),
        }
    }
}

impl From<io::Error> for StoreError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

type Result<T> = std::result::Result<T, StoreError>;

/// Outcome of [`Store::merge`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Merge {
    /// Nothing new.
    Known,
    /// Name or deletion taken over.
    Applied,
    /// Newer or unknown entry: call [`Store::import`] with its content.
    NeedsContent,
}

pub struct Store {
    dir: PathBuf,
    max_total: u64,
    /// Serialises changes within this program.
    writing: Mutex<()>,
}

/// Where the library lives unless told otherwise.
pub fn default_dir() -> Option<PathBuf> {
    let var = |k| {
        std::env::var_os(k)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let base = if cfg!(windows) {
        var("APPDATA")
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|h| h.join("Library/Application Support"))
    } else {
        var("XDG_DATA_HOME").or_else(|| var("HOME").map(|h| h.join(".local/share")))
    };
    base.map(|b| b.join("messbar"))
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Ids become file names: exactly 64 lower-case hex digits.
fn valid_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn clean(text: &str, max: usize) -> String {
    let t: String = text.chars().filter(|c| !c.is_control()).collect();
    t.trim().chars().take(max).collect()
}

pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// An entry received from outside, brought into the form of an own one.
fn checked(e: &Entry) -> Result<Entry> {
    // Times beyond this are damage; they could never be topped by an edit.
    const FAR_FUTURE: u64 = 1 << 53;
    let name = clean(&e.name, 200);
    if !valid_id(&e.id)
        || e.changed > FAR_FUTURE
        || (!e.deleted && (name.is_empty() || e.size == 0 || e.size > MAX_FILE as u64))
    {
        return Err(StoreError::Rejected("Ungültiger Eintrag."));
    }
    Ok(Entry {
        name,
        info: clean(&e.info, 300),
        ..e.clone()
    })
}

impl Store {
    /// `dir`: the program's data folder; created if missing.
    pub fn open(dir: &Path) -> io::Result<Self> {
        let dir = dir.join("sammlung");
        fs::create_dir_all(&dir)?;
        Ok(Self {
            dir,
            max_total: MAX_TOTAL,
            writing: Mutex::new(()),
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn path(&self, id: &str, ext: &str) -> PathBuf {
        self.dir.join(format!("{id}.{ext}"))
    }

    /// Complete or not at all, even if the power fails.
    fn write(&self, id: &str, ext: &str, data: &[u8]) -> io::Result<()> {
        let tmp = self
            .dir
            .join(format!("{id}.{ext}.{}.tmp", std::process::id()));
        let result = (|| {
            let mut f = fs::File::create(&tmp)?;
            f.write_all(data)?;
            f.sync_all()?;
            fs::rename(&tmp, self.path(id, ext))
        })();
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result
    }

    fn write_entry(&self, e: &Entry) -> io::Result<()> {
        self.write(&e.id, "json", &serde_json::to_vec_pretty(e)?)
    }

    /// Entry including the marker of a deleted one.
    fn entry(&self, id: &str) -> Result<Entry> {
        if !valid_id(id) {
            return Err(StoreError::NotFound);
        }
        match fs::read(self.path(id, "json")) {
            Ok(b) => serde_json::from_slice::<Entry>(&b)
                .ok()
                .filter(|e| e.id == id)
                .ok_or(StoreError::NotFound),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Err(StoreError::NotFound),
            Err(e) => Err(e.into()),
        }
    }

    fn existing(&self, id: &str) -> Result<Entry> {
        self.entry(id).and_then(|e| {
            if e.deleted {
                Err(StoreError::NotFound)
            } else {
                Ok(e)
            }
        })
    }

    /// Newest first.
    pub fn list(&self) -> Result<Vec<Entry>> {
        let mut out = self.all()?;
        out.retain(|e| !e.deleted);
        out.sort_by(|a, b| b.created.cmp(&a.created).then_with(|| a.id.cmp(&b.id)));
        Ok(out)
    }

    /// Everything including the markers of deleted entries, in no order.
    pub fn all(&self) -> Result<Vec<Entry>> {
        let mut out = Vec::new();
        for f in fs::read_dir(&self.dir)? {
            let name = f?.file_name();
            let Some(id) = name.to_str().and_then(|n| n.strip_suffix(".json")) else {
                continue;
            };
            match self.entry(id) {
                Ok(e) => out.push(e),
                Err(StoreError::NotFound) => {}
                Err(e) => tracing::warn!("Eintrag {id} nicht lesbar: {e:?}"),
            }
        }
        Ok(out)
    }

    /// The same content is stored once; adding it again returns the entry.
    pub fn add(&self, kind: Kind, name: &str, info: &str, data: &[u8]) -> Result<Entry> {
        let name = clean(name, 200);
        if name.is_empty() {
            return Err(StoreError::Rejected("Der Name fehlt."));
        }
        if data.is_empty() {
            return Err(StoreError::Rejected("Die Datei ist leer."));
        }
        if data.len() > MAX_FILE {
            return Err(StoreError::Rejected("Die Datei ist zu groß."));
        }
        let id = hex(&Sha256::digest(data));
        let _guard = self.writing.lock().unwrap_or_else(|e| e.into_inner());
        let old = self.entry(&id).ok();
        if let Some(e) = old.as_ref().filter(|e| !e.deleted) {
            if self.path(&id, "bin").exists() {
                return Ok(e.clone());
            }
        }
        self.check_space(data.len() as u64)?;
        let t = now().max(old.map_or(0, |e| e.changed + 1));
        let entry = Entry {
            id,
            kind,
            name,
            info: clean(info, 300),
            size: data.len() as u64,
            created: t,
            changed: t,
            deleted: false,
        };
        self.write(&entry.id, "bin", data)?;
        self.write_entry(&entry)?;
        Ok(entry)
    }

    fn check_space(&self, more: u64) -> Result<()> {
        let used: u64 = self.list()?.iter().map(|e| e.size).sum();
        if used + more > self.max_total {
            return Err(StoreError::Rejected(
                "Die Sammlung ist voll. Bitte zuerst etwas löschen.",
            ));
        }
        Ok(())
    }

    /// Take over an entry of another station if it is newer than the own one.
    pub fn merge(&self, e: &Entry) -> Result<Merge> {
        let _guard = self.writing.lock().unwrap_or_else(|e| e.into_inner());
        self.merge_locked(&checked(e)?)
    }

    fn merge_locked(&self, e: &Entry) -> Result<Merge> {
        let has_content = self.path(&e.id, "bin").exists();
        if let Ok(own) = self.entry(&e.id) {
            // Any fixed order will do for equal times, as long as all
            // stations decide the same way.
            let rank = |x: &Entry| (x.changed, x.deleted, x.name.clone(), x.info.clone());
            if rank(e) <= rank(&own) && (own.deleted || has_content) {
                return Ok(Merge::Known);
            }
        }
        if !e.deleted && !has_content {
            return Ok(Merge::NeedsContent);
        }
        self.write_entry(e)?;
        if e.deleted && has_content {
            fs::remove_file(self.path(&e.id, "bin"))?;
        }
        Ok(Merge::Applied)
    }

    /// Where the content of an entry is collected before [`Self::import`].
    pub fn part(&self, id: &str) -> Result<PathBuf> {
        if !valid_id(id) {
            return Err(StoreError::NotFound);
        }
        Ok(self
            .dir
            .join(format!("{id}.teil.{}.tmp", std::process::id())))
    }

    /// Take over an entry whose content was collected in [`Self::part`].
    pub fn import(&self, e: &Entry) -> Result<()> {
        let e = checked(e)?;
        let part = self.part(&e.id)?;
        let result = (|| {
            let mut hash = Sha256::new();
            let mut f = fs::File::open(&part)?;
            let size = io::copy(&mut f, &mut hash)?;
            if size != e.size || hex(&hash.finalize()) != e.id {
                return Err(StoreError::Rejected("Die Datei kam beschädigt an."));
            }
            let _guard = self.writing.lock().unwrap_or_else(|e| e.into_inner());
            // Deleted or stored here in the meantime?
            if self.merge_locked(&e)? != Merge::NeedsContent {
                return Ok(());
            }
            self.check_space(size)?;
            // For writing: Windows cannot flush a file opened for reading.
            fs::File::options().append(true).open(&part)?.sync_all()?;
            fs::rename(&part, self.path(&e.id, "bin"))?;
            self.write_entry(&e)?;
            Ok(())
        })();
        let _ = fs::remove_file(&part);
        result
    }

    /// Part of the content; empty at the end.
    pub fn read_part(&self, id: &str, offset: u64, max: usize) -> Result<Vec<u8>> {
        self.existing(id)?;
        let mut f = match fs::File::open(self.path(id, "bin")) {
            Err(x) if x.kind() == io::ErrorKind::NotFound => return Err(StoreError::NotFound),
            r => r?,
        };
        f.seek(io::SeekFrom::Start(offset))?;
        let mut out = Vec::new();
        f.take(max as u64).read_to_end(&mut out)?;
        Ok(out)
    }

    pub fn read(&self, id: &str) -> Result<(Entry, Vec<u8>)> {
        let e = self.existing(id)?;
        match fs::read(self.path(id, "bin")) {
            Ok(data) => Ok((e, data)),
            Err(x) if x.kind() == io::ErrorKind::NotFound => Err(StoreError::NotFound),
            Err(x) => Err(x.into()),
        }
    }

    pub fn rename(&self, id: &str, name: &str) -> Result<Entry> {
        let name = clean(name, 200);
        if name.is_empty() {
            return Err(StoreError::Rejected("Der Name fehlt."));
        }
        let _guard = self.writing.lock().unwrap_or_else(|e| e.into_inner());
        let mut e = self.existing(id)?;
        e.name = name;
        e.changed = now().max(e.changed + 1);
        self.write_entry(&e)?;
        Ok(e)
    }

    /// Removes the content and keeps a marker without name.
    pub fn delete(&self, id: &str) -> Result<()> {
        let _guard = self.writing.lock().unwrap_or_else(|e| e.into_inner());
        let mut e = self.existing(id)?;
        e.deleted = true;
        e.name.clear();
        e.info.clear();
        e.changed = now().max(e.changed + 1);
        self.write_entry(&e)?;
        match fs::remove_file(self.path(id, "bin")) {
            Err(x) if x.kind() != io::ErrorKind::NotFound => Err(x.into()),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tmp(PathBuf);
    impl Tmp {
        fn new(name: &str) -> Self {
            let p = std::env::temp_dir().join(format!("messbar-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            Self(p)
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn survives_restart_and_keeps_content_once() {
        let tmp = Tmp::new("restart");
        let s = Store::open(&tmp.0).unwrap();
        let a = s
            .add(Kind::Messung, " Abkühlung\n", "2 Kanäle", b"abc")
            .unwrap();
        assert_eq!(a.name, "Abkühlung");
        assert_eq!(
            a.id,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(s.add(Kind::Messung, "anders", "", b"abc").unwrap(), a);
        let s = Store::open(&tmp.0).unwrap();
        assert_eq!(s.list().unwrap(), std::slice::from_ref(&a));
        let b = s.rename(&a.id, "Neu").unwrap();
        assert!(b.changed > a.changed && b.created == a.created);
        assert_eq!(s.read(&a.id).unwrap(), (b, b"abc".to_vec()));
    }

    #[test]
    fn deleting_leaves_a_marker_without_content() {
        let tmp = Tmp::new("delete");
        let s = Store::open(&tmp.0).unwrap();
        let a = s.add(Kind::Projekt, "geheim", "", b"abc").unwrap();
        s.delete(&a.id).unwrap();
        assert!(s.list().unwrap().is_empty());
        assert!(matches!(s.read(&a.id), Err(StoreError::NotFound)));
        assert!(matches!(s.delete(&a.id), Err(StoreError::NotFound)));
        let marker = s.entry(&a.id).unwrap();
        assert!(marker.deleted && marker.name.is_empty() && !s.path(&a.id, "bin").exists());
        // Added again it is back, and newer than the marker.
        assert!(s.add(Kind::Projekt, "wieder", "", b"abc").unwrap().changed > marker.changed);
        assert_eq!(s.list().unwrap().len(), 1);
    }

    #[test]
    fn libraries_of_two_stations_become_equal() {
        let (ta, tb) = (Tmp::new("merge-a"), Tmp::new("merge-b"));
        let (a, b) = (Store::open(&ta.0).unwrap(), Store::open(&tb.0).unwrap());
        let e = a.add(Kind::Messung, "eins", "", b"abc").unwrap();

        assert_eq!(b.merge(&e).unwrap(), Merge::NeedsContent);
        fs::write(b.part(&e.id).unwrap(), b"abX").unwrap();
        assert!(matches!(b.import(&e), Err(StoreError::Rejected(_))));
        assert!(b.list().unwrap().is_empty() && !b.part(&e.id).unwrap().exists());
        fs::write(b.part(&e.id).unwrap(), a.read_part(&e.id, 0, 99).unwrap()).unwrap();
        b.import(&e).unwrap();
        assert_eq!(b.read(&e.id).unwrap(), (e.clone(), b"abc".to_vec()));
        assert_eq!(b.merge(&e).unwrap(), Merge::Known);

        let renamed = b.rename(&e.id, "zwei").unwrap();
        assert_eq!(a.merge(&renamed).unwrap(), Merge::Applied);
        assert_eq!(b.merge(&e).unwrap(), Merge::Known, "älterer Name");
        a.delete(&e.id).unwrap();
        assert_eq!(b.merge(&a.entry(&e.id).unwrap()).unwrap(), Merge::Applied);
        assert!(b.list().unwrap().is_empty() && !b.path(&e.id, "bin").exists());
        assert_eq!(b.merge(&renamed).unwrap(), Merge::Known, "bleibt gelöscht");
        assert_eq!(a.all().unwrap(), b.all().unwrap());

        // Entries come from the network: ids are file names, times add up.
        for bad in [
            Entry {
                id: "../x".into(),
                ..e.clone()
            },
            Entry {
                changed: u64::MAX,
                ..e.clone()
            },
            Entry {
                size: u64::MAX,
                ..e.clone()
            },
        ] {
            assert!(matches!(b.merge(&bad), Err(StoreError::Rejected(_))));
        }
    }

    #[test]
    fn bad_input_and_damaged_files() {
        let tmp = Tmp::new("bad");
        let mut s = Store::open(&tmp.0).unwrap();
        for id in ["", "../../etc/passwd", &"A".repeat(64), &"0".repeat(64)] {
            assert!(matches!(s.read(id), Err(StoreError::NotFound)), "{id}");
            assert!(matches!(s.delete(id), Err(StoreError::NotFound)), "{id}");
        }
        assert!(matches!(
            s.add(Kind::Messung, " \n", "", b"x"),
            Err(StoreError::Rejected(_))
        ));
        let a = s.add(Kind::Messung, "gut", "", b"abc").unwrap();
        fs::write(s.path(&"1".repeat(64), "json"), b"{kaputt").unwrap();
        fs::write(s.dir.join("fremd.txt"), b"?").unwrap();
        assert_eq!(s.list().unwrap(), [a]);
        s.max_total = 5;
        assert!(matches!(
            s.add(Kind::Messung, "zu viel", "", b"defg"),
            Err(StoreError::Rejected(_))
        ));
        assert_eq!(s.add(Kind::Messung, "passt", "", b"de").unwrap().size, 2);
    }
}
