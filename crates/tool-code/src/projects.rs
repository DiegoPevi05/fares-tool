//! Folders with a git repository, and the ways to open them.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
#[cfg(not(windows))]
use std::process::Stdio;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::{wsl, Place};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Project {
    pub place: Place,
    /// As written in that place: `C:\a\b` or `/a/b`.
    pub path: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Known {
    pub project: Project,
    /// Last opened from here, and last changed. Seconds since 1970.
    pub used: u64,
    pub changed: u64,
    /// Chosen by hand, so it stays although nothing finds it.
    pub added: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum App {
    Neovim,
    Claude,
    Antigravity,
    Terminal,
    Folder,
    Web,
}

impl App {
    pub const ALL: [Self; 6] =
        [Self::Neovim, Self::Claude, Self::Antigravity, Self::Terminal, Self::Folder, Self::Web];

    pub fn name(self) -> &'static str {
        match self {
            Self::Neovim => "Neovim",
            Self::Claude => "Claude",
            Self::Antigravity => "Antigravity",
            Self::Terminal => "Terminal",
            Self::Folder => "Folder",
            Self::Web => "GitHub",
        }
    }

    /// What to type in a terminal.
    fn typed(self) -> Option<&'static str> {
        match self {
            Self::Neovim => Some("nvim ."),
            Self::Claude => Some("claude"),
            Self::Antigravity => Some("agy"),
            _ => None,
        }
    }
}

impl Project {
    pub fn name(&self) -> &str {
        self.path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or(&self.path)
    }

    #[cfg(not(windows))]
    pub fn from_folder(folder: &Path) -> Option<Self> {
        Some(Self { place: Place::Wsl(wsl::distributions(true).pop()?), path: folder.to_str()?.into() })
    }

    /// A folder chosen in a window of Windows, which can be inside WSL.
    #[cfg(windows)]
    pub fn from_folder(folder: &Path) -> Option<Self> {
        let path = folder.to_str()?;
        let inside = ["\\\\wsl.localhost\\", "\\\\wsl$\\"].iter().find_map(|p| {
            path.get(..p.len()).filter(|s| s.eq_ignore_ascii_case(p)).map(|_| &path[p.len()..])
        });
        Some(match inside {
            Some(rest) => {
                let (name, path) = rest.split_once('\\').unwrap_or((rest, ""));
                Self { place: Place::Wsl(name.into()), path: format!("/{}", path.replace('\\', "/")) }
            }
            None => Self { place: Place::Windows, path: path.into() },
        })
    }

    /// The folder as Windows sees it.
    #[cfg(windows)]
    fn folder(&self) -> String {
        match &self.place {
            Place::Windows => self.path.clone(),
            Place::Wsl(name) => format!("\\\\wsl.localhost\\{name}{}", self.path.replace('/', "\\")),
        }
    }

    /// Arguments for Windows Terminal.
    #[cfg(windows)]
    fn terminal(&self, app: App, shell: &str) -> Vec<String> {
        let args: Vec<&str> = match &self.place {
            Place::Windows => {
                let mut a = vec!["-d", &self.path, shell, "-NoLogo"];
                if let Some(typed) = app.typed() {
                    a.extend(["-NoExit", "-Command", typed]);
                }
                a
            }
            Place::Wsl(name) => {
                let mut a = vec!["wsl.exe", "-d", name, "--cd", &self.path];
                // The user's own shell, for its PATH, and it stays open afterwards. Without
                // quotes, which Windows Terminal does not pass on.
                a.extend(["--exec", "sh", "-c", script(app)]);
                a
            }
        };
        // It would take ; as the start of another tab.
        args.into_iter().map(|a| a.replace(';', "\\;")).collect()
    }

    #[cfg(not(windows))]
    pub fn open(&self, app: App) -> Result<(), String> {
        if !Path::new(&self.path).is_dir() {
            return Err(format!("{} is not there any more.", self.path));
        }
        let start = |program: &str, args: &[&str]| {
            use std::os::unix::process::CommandExt;
            // On its own, as the ring that starts it ends right away.
            let mut c = Command::new(program);
            c.args(args).current_dir(&self.path).process_group(0);
            c.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            c.spawn().map(drop).map_err(|e| format!("Cannot open {}: {e}", app.name()))
        };
        match app {
            App::Folder => start("xdg-open", &[&self.path]),
            App::Web => start("xdg-open", &[&self.page()?]),
            _ => {
                let wanted = std::env::var("TERMINAL").unwrap_or_default();
                let known = TERMINALS.into_iter().filter(|t| on_path(t.0));
                // The one chosen by the user first
                let own = (!wanted.is_empty() && on_path(&wanted)).then_some((wanted.as_str(), "-e"));
                let (program, run) = own.into_iter().chain(known).next().ok_or("No terminal was found.")?;
                start(program, &[run, "sh", "-c", script(app)])
            }
        }
    }

    /// Open it. Takes a moment, above all when WSL has to start.
    #[cfg(windows)]
    pub fn open(&self, app: App) -> Result<(), String> {
        let failed = |e: std::io::Error| format!("Cannot open {}: {e}", app.name());
        if self.place == Place::Windows && !Path::new(&self.path).is_dir() {
            return Err(format!("{} is not there any more.", self.path));
        }
        match app {
            App::Folder => Command::new("explorer.exe").arg(self.folder()).spawn().map(drop).map_err(failed),
            App::Web => {
                let page = self.page()?;
                Command::new("explorer.exe").arg(page).spawn().map(drop).map_err(failed)
            }
            _ => {
                let shell = if on_path("pwsh.exe") { "pwsh.exe" } else { "powershell.exe" };
                Command::new("wt.exe").args(self.terminal(app, shell)).spawn().map(drop).map_err(|e| {
                    if e.kind() == std::io::ErrorKind::NotFound {
                        "Windows Terminal is not installed.".into()
                    } else {
                        failed(e)
                    }
                })
            }
        }
    }

    /// Its page on GitHub or a similar site.
    fn page(&self) -> Result<String, String> {
        let mut c = match &self.place {
            Place::Wsl(name) if cfg!(windows) => {
                let mut c = wsl::hidden("wsl.exe");
                c.args(["-d", name, "--cd", &self.path, "--exec", "git"]);
                c
            }
            _ => {
                let mut c = wsl::hidden("git");
                c.args(["-C", &self.path]);
                c
            }
        };
        let out = c.args(["remote", "get-url", "origin"]).output().map_err(|e| format!("Cannot start git: {e}"))?;
        web(String::from_utf8_lossy(&out.stdout).trim())
            .ok_or_else(|| format!("{} has no address on GitHub or a similar site.", self.name()))
    }
}

/// Path of a file to paste in code: the full one, and from the folder of its project if it
/// is in one. With / everywhere, which Windows takes too and needs no escaping.
pub fn paths(file: &Path, known: &[Known]) -> Option<(String, Option<String>)> {
    let file = std::path::absolute(file).ok()?;
    let own = Project::from_folder(&file)?;
    let slashes = |p: &str| p.replace('\\', "/");
    let full = if cfg!(windows) { slashes(&own.path) } else { own.path.clone() };
    let below = |root: &Path| {
        let rest = file.strip_prefix(root).ok()?.to_str()?;
        Some(if cfg!(windows) { slashes(rest) } else { rest.into() })
    };
    let repository = file.ancestors().skip(1).find(|a| a.join(".git").exists()).and_then(below);
    // A folder that was added without being a repository
    let added = || {
        let inside = |k: &&Known| k.project.place == own.place && Path::new(&own.path).starts_with(&k.project.path);
        let root = known.iter().filter(inside).max_by_key(|k| k.project.path.len())?;
        let rest = Path::new(&own.path).strip_prefix(&root.project.path).ok()?.to_str()?;
        Some(if cfg!(windows) { slashes(rest) } else { rest.into() })
    };
    Some((full, repository.or_else(added)))
}

/// Terminals of Linux and what goes before the program to run, the user's choice first.
#[cfg(not(windows))]
const TERMINALS: [(&str, &str); 10] = [
    ("x-terminal-emulator", "-e"),
    ("ptyxis", "--"),
    ("gnome-terminal", "--"),
    ("kgx", "-e"),
    ("konsole", "-e"),
    ("xfce4-terminal", "-x"),
    ("kitty", "-e"),
    ("alacritty", "-e"),
    ("foot", "-e"),
    ("xterm", "-e"),
];

/// For sh: starts it in the user's own shell and leaves that open. Without quotes, see `terminal`.
fn script(app: App) -> &'static str {
    match app {
        App::Neovim => "$SHELL -lic nvim\\ . || true && exec $SHELL -l",
        App::Claude => "$SHELL -lic claude || true && exec $SHELL -l",
        App::Antigravity => "$SHELL -lic agy || true && exec $SHELL -l",
        _ => "exec $SHELL -l",
    }
}

fn on_path(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(program).symlink_metadata().is_ok()))
}

/// Address for the browser, without names and passwords that may be in it.
fn web(remote: &str) -> Option<String> {
    let (host, path) = match remote.split_once("://") {
        Some(("https" | "http" | "ssh" | "git", rest)) => rest.split_once('/')?,
        Some(_) => return None,
        // git@github.com:me/it.git, but not C:\folder
        None => remote.split_once(':').filter(|(h, _)| h.contains('@') || h.contains('.'))?,
    };
    let host = host.rsplit('@').next()?.split(':').next()?;
    // Names for several accounts: github.com-work
    let host = if host.starts_with("github.com-") { "github.com" } else { host };
    let path = path.trim_matches('/').trim_end_matches(".git");
    let fine = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./~".contains(c));
    (fine(host) && fine(path)).then(|| format!("https://{host}/{path}"))
}

// -------------------------------------------------------------------- finding

#[cfg(windows)]
const DEPTH: usize = 5;
#[cfg(windows)]
const SKIP: [&str; 6] = ["AppData", "node_modules", "scoop", "target", "vendor", "venv"];

type Found = Vec<(String, u64)>;

fn seconds(t: std::io::Result<SystemTime>) -> u64 {
    t.ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs())
}

/// Repositories below `folder`, but not those inside others.
#[cfg(windows)]
fn find(folder: &Path, depth: usize, out: &mut Found) {
    use std::os::windows::fs::MetadataExt;
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    for e in entries.flatten() {
        let Ok(m) = e.metadata() else { continue };
        let name = e.file_name();
        let name = name.to_string_lossy();
        // Hidden, or a link that may lead back here (0x2, 0x400; files in the cloud are fine).
        if !m.is_dir() || m.file_attributes() & 0x2 != 0 || m.is_symlink() || name.starts_with('.') {
            continue;
        }
        if SKIP.iter().any(|s| s.eq_ignore_ascii_case(&name)) {
            continue;
        }
        let path = e.path();
        match path.join(".git").metadata() {
            Ok(git) => out.extend(path.to_str().map(|p| (p.to_owned(), seconds(git.modified())))),
            Err(_) if depth > 1 => find(&path, depth - 1, out),
            Err(_) => {}
        }
    }
}

const FIND: &str = "find ~ -maxdepth 6 -path \"$HOME/.git\" -prune -o \\( -name '.?*' ! -name .git -o -name node_modules -o -name vendor \\) -prune \
    -o -name .git -printf '%T@ %h\\n' -prune 2>/dev/null
exit 0
";

fn in_wsl(name: &str) -> Result<Found, String> {
    let text = wsl::sh(name, FIND)?;
    let mut all: Found = text
        .lines()
        .filter_map(|l| {
            let (time, path) = l.split_once(' ')?;
            Some((path.to_owned(), time.split('.').next()?.parse().ok()?))
        })
        .collect();
    all.sort();
    let mut out: Found = vec![];
    for (path, time) in all {
        if !out.iter().any(|(p, _)| path.strip_prefix(p.as_str()).is_some_and(|r| r.starts_with('/'))) {
            out.push((path, time));
        }
    }
    Ok(out)
}

/// Look everywhere. With `running` only in distributions of WSL that are already
/// running. What could not be looked at stays as it was.
pub fn refresh(list: &List, running: bool) -> Vec<Known> {
    let linux = std::thread::spawn(move || {
        let look = |d: String| in_wsl(&d).ok().map(|f| (Place::Wsl(d), f));
        wsl::distributions(running).into_iter().filter_map(look).collect::<Vec<_>>()
    });
    let mut found = vec![];
    #[cfg(windows)]
    if let Some(home) = std::env::var_os("USERPROFILE") {
        let mut f = vec![];
        find(Path::new(&home), DEPTH, &mut f);
        found.push((Place::Windows, f));
    }
    found.extend(linux.join().unwrap_or_default());
    list.change(|known| merge(known, found))
}

fn merge(known: &mut Vec<Known>, found: Vec<(Place, Found)>) {
    for (place, found) in found {
        let mut new: HashMap<String, u64> = found.into_iter().collect();
        known.retain_mut(|k| {
            if k.project.place != place {
                return true;
            }
            match new.remove(&k.project.path) {
                Some(changed) => k.changed = changed,
                None => return k.added,
            }
            true
        });
        known.extend(new.into_iter().map(|(path, changed)| Known {
            project: Project { place: place.clone(), path },
            used: 0,
            changed,
            added: false,
        }));
    }
}

// ------------------------------------------------------------------- the list

/// The projects found so far, kept in a file. Most recent first.
#[derive(Debug, Clone)]
pub struct List(PathBuf);

impl List {
    pub fn at(file: PathBuf) -> Self {
        Self(file)
    }

    pub fn of_user() -> Option<Self> {
        #[cfg(windows)]
        let base = PathBuf::from(std::env::var_os("LOCALAPPDATA")?);
        #[cfg(not(windows))]
        let base = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".local/share")))?;
        Some(Self(base.join("fares").join("projects.txt")))
    }

    pub fn load(&self) -> Vec<Known> {
        let text = std::fs::read_to_string(&self.0).unwrap_or_default();
        let mut out: Vec<Known> = text.lines().filter_map(line).collect();
        sort(&mut out);
        out
    }

    fn change(&self, how: impl FnOnce(&mut Vec<Known>)) -> Vec<Known> {
        let before = self.load();
        let mut list = before.clone();
        how(&mut list);
        sort(&mut list);
        if list != before {
            let text: String = list
                .iter()
                .filter(|k| !k.project.path.contains(['\n', '\r', '\t']))
                .map(|k| {
                    let place = match &k.project.place {
                        Place::Windows => "windows".into(),
                        Place::Wsl(n) => format!("wsl:{n}"),
                    };
                    format!("{}\t{}\t{}\t{place}\t{}\n", k.used, k.changed, u8::from(k.added), k.project.path)
                })
                .collect();
            // In one step, as another window may be reading.
            let temp = self.0.with_extension(format!("{}.tmp", std::process::id()));
            let _ = self.0.parent().map(std::fs::create_dir_all);
            let _ = std::fs::write(&temp, text).and_then(|()| std::fs::rename(&temp, &self.0));
        }
        list
    }

    pub fn used(&self, project: &Project) {
        let now = seconds(Ok(SystemTime::now()));
        self.change(|l| l.iter_mut().filter(|k| k.project == *project).for_each(|k| k.used = now));
    }

    pub fn add(&self, project: Project) -> Vec<Known> {
        let now = seconds(Ok(SystemTime::now()));
        self.change(|l| match l.iter_mut().find(|k| k.project == project) {
            Some(k) => k.used = now,
            None => l.push(Known { project, used: now, changed: 0, added: true }),
        })
    }

    pub fn remove(&self, project: &Project) -> Vec<Known> {
        self.change(|l| l.retain(|k| k.project != *project))
    }
}

fn sort(list: &mut [Known]) {
    list.sort_by(|a, b| {
        let last = |k: &Known| k.used.max(k.changed);
        last(b).cmp(&last(a)).then_with(|| a.project.path.cmp(&b.project.path))
    });
}

fn line(text: &str) -> Option<Known> {
    let mut parts = text.splitn(5, '\t');
    let mut next = || parts.next();
    let (used, changed, added) = (next()?.parse().ok()?, next()?.parse().ok()?, next()? == "1");
    let place = match next()? {
        "windows" => Place::Windows,
        other => Place::Wsl(other.strip_prefix("wsl:")?.into()),
    };
    Some(Known { project: Project { place, path: next()?.into() }, used, changed, added })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ubuntu(path: &str) -> Project {
        Project { place: Place::Wsl("U".into()), path: path.into() }
    }

    #[test]
    fn addresses_for_the_browser() {
        for (from, to) in [
            ("git@github.com:me/it.git", Some("https://github.com/me/it")),
            ("https://github.com/me/it", Some("https://github.com/me/it")),
            ("https://me:secret@github.com/me/it.git", Some("https://github.com/me/it")),
            ("ssh://git@host.org:22/me/it.git", Some("https://host.org/me/it")),
            ("git@github.com-work:me/it.git", Some("https://github.com/me/it")),
            ("C:\\repos\\it", None),
            ("/srv/it.git", None),
            ("file:///srv/it", None),
            ("", None),
            ("https://github.com/me/it&calc", None),
        ] {
            assert_eq!(web(from).as_deref(), to, "{from}");
        }
    }

    #[test]
    fn paths_for_code() {
        let dir = std::env::temp_dir().join(format!("fares-paths-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("shop/.git")).unwrap();
        std::fs::create_dir_all(dir.join("notes")).unwrap();
        let full = |f: &str| dir.join(f).to_str().unwrap().replace('\\', "/");
        let of = |f: &str, known: &[Known]| paths(&dir.join(f), known).unwrap();
        assert_eq!(of("shop/web/img/a b.png", &[]), (full("shop/web/img/a b.png"), Some("web/img/a b.png".into())));
        let added = Known { project: Project::from_folder(&dir.join("notes")).unwrap(), changed: 0, used: 0, added: true };
        assert_eq!(of("notes/img/a.png", &[added.clone()]).1.unwrap(), "img/a.png");
        // Not a folder whose name only starts the same
        assert_eq!(of("notes2/a.png", &[added]).1, None);
        std::fs::remove_dir_all(&dir).unwrap();
        #[cfg(windows)]
        assert_eq!(paths(Path::new("\\\\wsl.localhost\\None\\home\\me\\a.png"), &[]).unwrap().0, "/home/me/a.png");
    }

    #[test]
    #[cfg(windows)]
    fn folders_of_both_sides() {
        let p = Project::from_folder(Path::new(r"\\wsl.localhost\U\home\me\it")).unwrap();
        assert_eq!(p, ubuntu("/home/me/it"));
        assert_eq!((p.name(), p.folder().as_str()), ("it", r"\\wsl.localhost\U\home\me\it"));
        assert_eq!(Project::from_folder(Path::new(r"\\wsl$\U\srv")).unwrap(), ubuntu("/srv"));
        let p = Project::from_folder(Path::new(r"C:\dev\it")).unwrap();
        assert_eq!((p.place.clone(), p.name()), (Place::Windows, "it"));
        let p = Project { path: r"C:\a;b".into(), ..p };
        assert_eq!(p.terminal(App::Claude, "pwsh.exe"), ["-d", r"C:\a\;b", "pwsh.exe", "-NoLogo", "-NoExit", "-Command", "claude"]);
    }

    #[test]
    #[cfg(windows)]
    fn finds_and_remembers() {
        let dir = std::env::temp_dir().join(format!("fares-projects-{}", std::process::id()));
        for d in ["a/.git", "a/inside/.git", "b/c/.git", "node_modules/x/.git", ".hidden/y/.git", "1/2/3/4/5/.git", "1/2/3/4/5b/6/.git"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
        }
        let mut found = vec![];
        find(&dir, DEPTH, &mut found);
        let mut names: Vec<_> = found.iter().map(|(p, _)| p[dir.to_str().unwrap().len() + 1..].replace('\\', "/")).collect();
        names.sort();
        assert_eq!(names, ["1/2/3/4/5", "a", "b/c"]);

        let list = List::at(dir.join("list.txt"));
        let place = Place::Wsl("U".into());
        let paths = |l: &[Known]| l.iter().map(|k| k.project.path.clone()).collect::<Vec<_>>();
        list.change(|l| merge(l, vec![(place.clone(), vec![("/old".into(), 5), ("/new".into(), 9)])]));
        assert_eq!(paths(&list.load()), ["/new", "/old"]);
        list.used(&ubuntu("/old"));
        list.add(Project { place: Place::Windows, path: r"C:\mine".into() });
        assert_eq!(list.load().len(), 3);
        // Not there any more: it goes, but not the one added by hand.
        list.change(|l| merge(l, vec![(place, vec![("/old".into(), 6)]), (Place::Windows, vec![])]));
        let mut left = paths(&list.load());
        left.sort();
        assert_eq!(left, ["/old", r"C:\mine"]);
        assert_eq!(list.remove(&ubuntu("/old")).len(), 1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
