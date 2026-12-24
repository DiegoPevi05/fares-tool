//! The history: one file per entry, readable only by this Windows user.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use fares_core::{Result, ToolError};
use windows::Win32::Foundation::{LocalFree, HLOCAL};
use windows::Win32::Security::Cryptography::{
    CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
};

use crate::Content;

/// Entries that are not pinned are kept up to this number and age.
pub const KEEP: usize = 50;
const DAYS: u64 = 7;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    /// When it was copied, in milliseconds since 1970
    pub id: u64,
    pub image: bool,
    pub pinned: bool,
}

impl Entry {
    fn file(&self) -> String {
        let kind = if self.image { "png" } else { "txt" };
        format!("{}.{kind}{}", self.id, if self.pinned { ".pinned" } else { "" })
    }

    fn from_file(name: &str) -> Option<Self> {
        let mut parts = name.split('.');
        let id = parts.next()?.parse().ok()?;
        let image = match parts.next()? {
            "png" => true,
            "txt" => false,
            _ => return None,
        };
        let pinned = match parts.next() {
            None => false,
            Some("pinned") => true,
            _ => return None,
        };
        Some(Self { id, image, pinned })
    }
}

#[derive(Clone)]
pub struct Store(PathBuf);

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

impl Store {
    pub fn open(folder: &Path) -> Result<Self> {
        std::fs::create_dir_all(folder)?;
        Ok(Self(folder.to_owned()))
    }

    /// The history of this user.
    pub fn of_user() -> Result<Self> {
        let local = std::env::var_os("LOCALAPPDATA").ok_or_else(|| ToolError::Other("No folder for data".into()))?;
        Self::open(&Path::new(&local).join("fares").join("clipboard"))
    }

    /// Pinned entries first, then the newest.
    pub fn list(&self) -> Vec<Entry> {
        let files = std::fs::read_dir(&self.0).into_iter().flatten().flatten();
        let mut all: Vec<Entry> = files.filter_map(|f| Entry::from_file(f.file_name().to_str()?)).collect();
        all.sort_by_key(|e| (!e.pinned, std::cmp::Reverse(e.id)));
        all
    }

    pub fn read(&self, entry: &Entry) -> Option<Content> {
        let bytes = unprotect(&std::fs::read(self.0.join(entry.file())).ok()?)?;
        Some(if entry.image { Content::Image(bytes) } else { Content::Text(String::from_utf8(bytes).ok()?) })
    }

    /// Add as the newest entry. If it is already there it moves up.
    pub fn add(&self, content: &Content) -> Result<Entry> {
        let (image, bytes) = match content {
            Content::Text(t) => (false, t.as_bytes()),
            Content::Image(png) => (true, png.as_slice()),
        };
        let file = protect(bytes).ok_or_else(|| ToolError::Other("Cannot protect the clipboard".into()))?;
        let all = self.list();
        let same = all.iter().find(|e| {
            let length = std::fs::metadata(self.0.join(e.file())).map_or(0, |m| m.len());
            e.image == image && length.abs_diff(file.len() as u64) < 64 && self.read(e).as_ref() == Some(content)
        });
        let id = all.iter().map(|e| e.id + 1).fold(now(), u64::max);
        let entry = Entry { id, image, pinned: same.is_some_and(|e| e.pinned) };
        let part = self.0.join(format!("{id}.part"));
        std::fs::write(&part, file)?;
        std::fs::rename(&part, self.0.join(entry.file()))?;
        if let Some(same) = same {
            self.remove(same);
        }
        self.tidy();
        Ok(entry)
    }

    /// Remove what is too old or too much.
    pub fn tidy(&self) {
        let oldest = now().saturating_sub(DAYS * 24 * 3600 * 1000);
        for (i, e) in self.list().iter().filter(|e| !e.pinned).enumerate() {
            if i >= KEEP || e.id < oldest {
                self.remove(e);
            }
        }
    }

    /// Pinned entries stay until they are removed.
    pub fn pin(&self, entry: &Entry, pinned: bool) {
        let new = Entry { pinned, ..*entry };
        let _ = std::fs::rename(self.0.join(entry.file()), self.0.join(new.file()));
    }

    pub fn remove(&self, entry: &Entry) {
        let _ = std::fs::remove_file(self.0.join(entry.file()));
    }

    /// Everything but the pinned entries.
    pub fn clear(&self) {
        self.list().iter().filter(|e| !e.pinned).for_each(|e| self.remove(e));
    }
}

/// Encrypted for the Windows user who is signed in.
fn protect(bytes: &[u8]) -> Option<Vec<u8>> {
    crypt(bytes, |from, to| unsafe {
        CryptProtectData(from, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, to)
    })
}

fn unprotect(bytes: &[u8]) -> Option<Vec<u8>> {
    crypt(bytes, |from, to| unsafe {
        CryptUnprotectData(from, None, None, None, None, CRYPTPROTECT_UI_FORBIDDEN, to)
    })
}

fn crypt(
    bytes: &[u8],
    run: impl FnOnce(*const CRYPT_INTEGER_BLOB, *mut CRYPT_INTEGER_BLOB) -> windows::core::Result<()>,
) -> Option<Vec<u8>> {
    let from = CRYPT_INTEGER_BLOB { cbData: bytes.len().try_into().ok()?, pbData: bytes.as_ptr() as *mut u8 };
    let mut to = CRYPT_INTEGER_BLOB::default();
    run(&from, &mut to).ok()?;
    unsafe {
        let out = std::slice::from_raw_parts(to.pbData, to.cbData as usize).to_vec();
        let _ = LocalFree(HLOCAL(to.pbData.cast()));
        Some(out)
    }
}
