//! A folder of .txt files.

use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Deleted notes go to this folder inside.
const DELETED: &str = "Deleted";
const TOO_LARGE: u64 = 2_000_000;

pub struct Note {
    pub path: PathBuf,
    pub name: String,
    pub text: String,
    changed: SystemTime,
}

/// What was read from a file, to know later whether another program changed it.
#[derive(Clone, Debug)]
pub struct Content {
    /// With \n at the end of lines
    pub text: String,
    windows_lines: bool,
}

#[derive(Debug)]
pub enum Error {
    /// Another program wrote to the file in the meantime.
    Changed,
    Io(io::Error),
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

pub struct Store(PathBuf);

impl Store {
    pub fn new(folder: PathBuf) -> Self {
        Self(folder)
    }

    pub fn folder(&self) -> &Path {
        &self.0
    }

    /// All notes, the one changed last first.
    pub fn list(&self) -> Vec<Note> {
        let Ok(entries) = std::fs::read_dir(&self.0) else { return vec![] };
        let note = |e: std::fs::DirEntry| {
            let path = e.path();
            let is_text = path.extension().is_some_and(|x| x.eq_ignore_ascii_case("txt"));
            let name = path.file_stem()?.to_str()?.to_owned();
            let meta = e.metadata().ok().filter(|m| m.is_file() && is_text && !name.starts_with('.'))?;
            // One that cannot be read is listed too. Opening it tells why.
            let text = read(&path).map(|c| c.text).unwrap_or_default();
            Some(Note { path, name, text, changed: meta.modified().ok()? })
        };
        let mut all: Vec<Note> = entries.flatten().filter_map(note).collect();
        all.sort_by(|a, b| b.changed.cmp(&a.changed).then_with(|| a.name.cmp(&b.name)));
        all
    }

    /// Write a new note. Another name is found if it is taken.
    pub fn create(&self, name: &str, text: &str) -> io::Result<(PathBuf, Content)> {
        std::fs::create_dir_all(&self.0)?;
        let path = free(&self.0, &clean(name));
        let content = Content { text: text.into(), windows_lines: cfg!(windows) };
        replace(&path, &content)?;
        Ok((path, content))
    }

    /// Save, unless the file is not any more as it was `known`.
    pub fn save(&self, path: &Path, text: &str, known: &Content) -> Result<Content, Error> {
        match read(path) {
            Ok(now) if now.text != known.text => return Err(Error::Changed),
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e.into()),
            _ => {}
        }
        let content = Content { text: text.into(), windows_lines: known.windows_lines };
        std::fs::create_dir_all(&self.0)?;
        replace(path, &content)?;
        Ok(content)
    }

    /// Give a note another name. Returns its new place.
    pub fn rename(&self, path: &Path, name: &str) -> io::Result<PathBuf> {
        let name = clean(name);
        if path.file_stem().is_some_and(|s| s == name.as_str()) {
            return Ok(path.into());
        }
        // Only other capital letters: the file in the way is the same one.
        let same = path.file_stem().is_some_and(|s| s.to_string_lossy().to_lowercase() == name.to_lowercase());
        let to = if same { self.0.join(format!("{name}.txt")) } else { free(&self.0, &name) };
        std::fs::rename(path, &to)?;
        Ok(to)
    }

    pub fn delete(&self, path: &Path) -> io::Result<()> {
        let folder = self.0.join(DELETED);
        std::fs::create_dir_all(&folder)?;
        let name = path.file_stem().unwrap_or_default().to_string_lossy();
        std::fs::rename(path, free(&folder, &name))
    }
}

pub fn read(path: &Path) -> io::Result<Content> {
    let fail = |what| io::Error::new(io::ErrorKind::InvalidData, what);
    if std::fs::metadata(path)?.len() > TOO_LARGE {
        return Err(fail("it is too large for a note"));
    }
    let bytes = std::fs::read(path)?;
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    let text = std::str::from_utf8(bytes).map_err(|_| fail("it is not saved as UTF-8 text"))?;
    let windows_lines = if text.contains('\n') { text.contains("\r\n") } else { cfg!(windows) };
    Ok(Content { windows_lines, text: text.replace("\r\n", "\n") })
}

/// Written next to it first, so that there is never half a note.
fn replace(path: &Path, content: &Content) -> io::Result<()> {
    let text = if content.windows_lines { content.text.replace('\n', "\r\n") } else { content.text.clone() };
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let new = path.with_file_name(format!(".{name}.{}.new", std::process::id()));
    let result = std::fs::write(&new, text).and_then(|()| std::fs::rename(&new, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&new);
    }
    result
}

fn free(folder: &Path, name: &str) -> PathBuf {
    let names = std::iter::once(name.to_owned()).chain((2..).map(|n| format!("{name} ({n})")));
    let mut paths = names.map(|n| folder.join(format!("{n}.txt")));
    paths.find(|p| !p.exists()).expect("there is always another number")
}

/// `name` without what files cannot have in theirs.
pub fn clean(name: &str) -> String {
    let fine = |c: char| if c.is_control() || "\\/:*?\"<>|".contains(c) { ' ' } else { c };
    let name: String = name.chars().map(fine).collect();
    let name: String = name.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect();
    let name = name.trim_matches(['.', ' ']);
    let base = name.split('.').next().unwrap_or_default().trim().to_uppercase();
    let device = ["CON", "PRN", "AUX", "NUL"].contains(&base.as_str())
        || base.len() == 4 && (base.starts_with("COM") || base.starts_with("LPT")) && base.ends_with(|c: char| c.is_ascii_digit());
    match name {
        "" => "Note".into(),
        _ if device => format!("{name}_"),
        _ => name.into(),
    }
}

/// A name for a note from its first line with words.
pub fn title(text: &str) -> Option<String> {
    let line = text.lines().find(|l| l.chars().any(char::is_alphanumeric))?;
    let line: String = line.chars().filter(|c| !('\u{2500}'..='\u{25FF}').contains(c)).collect();
    Some(clean(line.trim_start_matches(['#', '-', ' '])))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(name: &str) -> Store {
        let dir = std::env::temp_dir().join(format!("fares-notes-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        Store::new(dir)
    }

    #[test]
    fn keeps_notes_as_text_files() {
        let s = store("files");
        assert!(s.list().is_empty());
        let (a, known) = s.create("Trip: Lima/Cusco?", "one\ntwo").unwrap();
        assert_eq!(a.file_name().unwrap(), "Trip Lima Cusco.txt");
        let raw = std::fs::read(&a).unwrap();
        assert_eq!(raw, if cfg!(windows) { &b"one\r\ntwo"[..] } else { b"one\ntwo" });
        let known = s.save(&a, "one", &known).unwrap();
        let known = s.save(&a, "three", &known).unwrap();
        let (b, _) = s.create("Trip Lima Cusco", "other").unwrap();
        assert_eq!(b.file_name().unwrap(), "Trip Lima Cusco (2).txt");
        assert_eq!(s.list().len(), 2);
        // Changed by somebody else
        std::fs::write(&a, "theirs").unwrap();
        assert!(matches!(s.save(&a, "mine", &known), Err(Error::Changed)));
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "theirs");
        // Another name, only other capitals, and one that is taken
        let a = s.rename(&a, "plan").unwrap();
        let a = s.rename(&a, "Plan").unwrap();
        assert_eq!(s.rename(&a, "Plan").unwrap(), a);
        assert_eq!(s.rename(&b, "Plan").unwrap().file_name().unwrap(), "Plan (2).txt");
        s.delete(&a).unwrap();
        assert!(!a.exists() && s.folder().join("Deleted/Plan.txt").exists() && s.list().len() == 1);
        std::fs::remove_dir_all(s.folder()).unwrap();
    }

    #[test]
    fn refuses_what_it_would_damage() {
        let s = store("other");
        std::fs::create_dir_all(s.folder()).unwrap();
        let path = s.folder().join("old.txt");
        std::fs::write(&path, b"ma\xF1ana").unwrap();
        assert!(read(&path).is_err() && s.list().len() == 1);
        std::fs::write(&path, b"\xEF\xBB\xBFa\nb").unwrap();
        let known = read(&path).unwrap();
        assert_eq!(known.text, "a\nb");
        s.save(&path, "a\nc", &known).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"a\nc");
        std::fs::remove_dir_all(s.folder()).unwrap();
    }

    #[test]
    fn names_for_files() {
        for (name, file) in [("con", "con_"), ("COM1.x", "COM1.x_"), ("...", "Note"), ("  a  b. ", "a b"), ("Año", "Año")] {
            assert_eq!(clean(name), file);
        }
        assert_eq!(title("\n┌───┐\n│ Shop │\n# x").unwrap(), "Shop");
        assert_eq!(title("\n---\n"), None);
    }
}
