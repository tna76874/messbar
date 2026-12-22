//! The station's library: recordings, project files and catalogues on disk.
//!
//! Every entry is two files named after the SHA-256 of its content:
//! `<id>.bin` and `<id>.json` (name, kind, times). The folder is the only
//! state, so several programs may use it and one damaged file harms nothing
//! else. Deleted entries leave a marker (`deleted`), and `changed` tells which
//! of two versions of a name is newer: both are meant for exchanging libraries
//! between stations later.

use std::fs;
use std::io::{self, Write};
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

impl From<io::Error> for StoreError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

type Result<T> = std::result::Result<T, StoreError>;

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
        let mut out = Vec::new();
        for f in fs::read_dir(&self.dir)? {
            let name = f?.file_name();
            let Some(id) = name.to_str().and_then(|n| n.strip_suffix(".json")) else {
                continue;
            };
            match self.existing(id) {
                Ok(e) => out.push(e),
                Err(StoreError::NotFound) => {}
                Err(e) => tracing::warn!("Eintrag {id} nicht lesbar: {e:?}"),
            }
        }
        out.sort_by(|a, b| b.created.cmp(&a.created).then_with(|| a.id.cmp(&b.id)));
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
        let id: String = Sha256::digest(data)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let _guard = self.writing.lock().unwrap_or_else(|e| e.into_inner());
        let old = self.entry(&id).ok();
        if let Some(e) = old.as_ref().filter(|e| !e.deleted) {
            if self.path(&id, "bin").exists() {
                return Ok(e.clone());
            }
        }
        let used: u64 = self.list()?.iter().map(|e| e.size).sum();
        if used + data.len() as u64 > self.max_total {
            return Err(StoreError::Rejected(
                "Die Sammlung ist voll. Bitte zuerst etwas löschen.",
            ));
        }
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
