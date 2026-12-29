//! Which program listens on which port, and stopping it.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::{wsl, Place};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Port {
    pub number: u16,
    /// 0 = belongs to somebody else in WSL
    pub pid: u32,
    pub name: String,
    /// Folder it runs in (WSL) or its file (Windows). Can be empty.
    pub detail: String,
    pub place: Place,
    /// False for parts of the system and programs of other users.
    pub can_stop: bool,
}

#[cfg(windows)]
pub use crate::ports_windows::windows;

/// Windows is somewhere else.
#[cfg(not(windows))]
pub fn windows() -> Vec<Port> {
    vec![]
}

/// Programs in the distributions that are running, or in this Linux.
pub fn wsl() -> Result<Vec<Port>, String> {
    let mut out = vec![];
    for d in wsl::distributions(true) {
        out.extend(in_distribution(&d)?);
    }
    Ok(out)
}

const LIST: &str = "ss -Hltnp || exit 1
echo ==
echo \"$HOME\"
for p in $(ss -Hltnp | grep -o 'pid=[0-9]*' | cut -d= -f2 | sort -u); do echo \"$p $(readlink /proc/$p/cwd)\"; done
exit 0
";

fn in_distribution(name: &str) -> Result<Vec<Port>, String> {
    Ok(parse(&wsl::sh(name, LIST)?, name))
}

fn parse(text: &str, distribution: &str) -> Vec<Port> {
    let (sockets, rest) = text.split_once("==\n").unwrap_or((text, ""));
    let mut rest = rest.lines();
    let home = rest.next().unwrap_or("").to_owned();
    let folders: HashMap<u32, String> = rest
        .filter_map(|l| {
            let (pid, folder) = l.split_once(' ')?;
            let short = folder.strip_prefix(&home).filter(|_| !home.is_empty()).map(|f| format!("~{f}"));
            Some((pid.parse().ok()?, short.unwrap_or_else(|| folder.to_owned())))
        })
        .collect();
    let mut out: Vec<Port> = sockets
        .lines()
        .filter_map(|line| {
            let number = line.split_whitespace().nth(3)?.rsplit(':').next()?.parse().ok()?;
            // users:(("node",pid=1849,fd=26),("node",pid=1850,fd=26)): the first one started.
            let pid = line.split("pid=").skip(1).filter_map(|p| p.split(',').next()?.parse().ok()).min();
            let name = line.split("((\"").nth(1).and_then(|n| n.split('"').next());
            Some(Port {
                number,
                pid: pid.unwrap_or(0),
                name: name.unwrap_or("Service of the system").to_owned(),
                detail: pid.and_then(|p| folders.get(&p).cloned()).unwrap_or_default(),
                place: Place::Wsl(distribution.to_owned()),
                can_stop: pid.is_some_and(|p| p > 1),
            })
        })
        .collect();
    out.sort_by_key(|p| (p.number, p.pid));
    out.dedup();
    out
}

/// Ends the program. In WSL it is asked to end, or with `force` ended at once;
/// Windows only knows the second.
pub fn stop(port: &Port, force: bool) -> Result<(), String> {
    // The list may be old, and the number belong to another program by now.
    let same = |list: Vec<Port>| list.iter().any(|p| (p.number, p.pid, &p.name) == (port.number, port.pid, &port.name) && p.can_stop);
    let gone = || format!("{} is no longer using port {}.", port.name, port.number);
    match &port.place {
        #[cfg(windows)]
        Place::Windows => crate::ports_windows::stop(port, same, gone),
        #[cfg(not(windows))]
        Place::Windows => Err(gone()),
        Place::Wsl(d) => {
            if !same(in_distribution(d)?) {
                return Err(gone());
            }
            let signal = if force { "KILL" } else { "TERM" };
            wsl::sh(d, &format!("kill -{signal} {}\n", port.pid)).map_err(|_| format!("Cannot stop {}.", port.name))?;
            let until = Instant::now() + Duration::from_secs(3);
            while same(in_distribution(d)?) {
                if Instant::now() > until {
                    return Err(format!("{} is still running. Force ends it at once.", port.name));
                }
                std::thread::sleep(Duration::from_millis(150));
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_list_of_linux() {
        let text = "LISTEN 0 511 *:5173 *:* users:((\"node\",pid=1850,fd=26),(\"node\",pid=1849,fd=26))\n\
            LISTEN 0 5 127.0.0.1:8083 0.0.0.0:* users:((\"a server\",pid=70,fd=3))\n\
            LISTEN 0 80 [::]:3306 [::]:*\nLISTEN 0 4096 127.0.0.53%lo:53 0.0.0.0:*\n\
            LISTEN 0 5 [::1]:8083 [::]:* users:((\"a server\",pid=70,fd=4))\n\
            ==\n/home/me\n1849 /home/me/web app\n70 /srv\n";
        let got = parse(text, "U");
        let short: Vec<_> = got.iter().map(|p| (p.number, p.pid, p.name.as_str(), p.detail.as_str(), p.can_stop)).collect();
        assert_eq!(short, [
            (53, 0, "Service of the system", "", false),
            (3306, 0, "Service of the system", "", false),
            (5173, 1849, "node", "~/web app", true),
            (8083, 70, "a server", "/srv", true),
        ]);
    }
}
