//! Which program listens on which port, and stopping it.

use std::collections::HashMap;
use std::ffi::c_void;
use std::time::{Duration, Instant};

use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Threading::*;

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

/// Stopping these would stop much more than the port.
const SHARED: [&str; 5] = ["com.docker.backend", "wslrelay", "wslhost", "vmmem", "explorer"];

struct Process(HANDLE);

impl Process {
    fn open(access: PROCESS_ACCESS_RIGHTS, pid: u32) -> Option<Self> {
        unsafe { OpenProcess(access, false, pid) }.ok().map(Self)
    }

    fn file(&self) -> Option<String> {
        let (mut text, mut len) = ([0u16; 1024], 1024);
        let to = PWSTR(text.as_mut_ptr());
        unsafe { QueryFullProcessImageNameW(self.0, PROCESS_NAME_WIN32, to, &mut len) }.ok()?;
        Some(String::from_utf16_lossy(&text[..len as usize]))
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Port and process of every listener, for one kind of address.
fn listeners(family: u32) -> Vec<(u16, u32)> {
    unsafe {
        let mut size = 0;
        GetExtendedTcpTable(None, &mut size, false, family, TCP_TABLE_OWNER_PID_LISTENER, 0);
        for _ in 0..5 {
            // More may appear between the two calls.
            size += 4096;
            let mut table = vec![0u32; size as usize / 4 + 1];
            let to = Some(table.as_mut_ptr() as *mut c_void);
            if GetExtendedTcpTable(to, &mut size, false, family, TCP_TABLE_OWNER_PID_LISTENER, 0) != 0 {
                continue;
            }
            let (count, rows) = (table[0] as usize, table[1..].as_ptr());
            // The port is in network order in the lower half.
            let port = |p: u32| (p as u16).swap_bytes();
            return if family == AF_INET6.0 as u32 {
                let rows = std::slice::from_raw_parts(rows as *const MIB_TCP6ROW_OWNER_PID, count);
                rows.iter().map(|r| (port(r.dwLocalPort), r.dwOwningPid)).collect()
            } else {
                let rows = std::slice::from_raw_parts(rows as *const MIB_TCPROW_OWNER_PID, count);
                rows.iter().map(|r| (port(r.dwLocalPort), r.dwOwningPid)).collect()
            };
        }
        vec![]
    }
}

fn process_names() -> HashMap<u32, String> {
    let mut out = HashMap::new();
    unsafe {
        let Ok(list) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return out };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(list, &mut e).is_ok();
        while more {
            let end = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
            let name = String::from_utf16_lossy(&e.szExeFile[..end]);
            out.insert(e.th32ProcessID, name.strip_suffix(".exe").unwrap_or(&name).to_owned());
            more = Process32NextW(list, &mut e).is_ok();
        }
        let _ = CloseHandle(list);
    }
    out
}

/// Programs of Windows.
pub fn windows() -> Vec<Port> {
    let names = process_names();
    let mut found = [listeners(AF_INET.0 as u32), listeners(AF_INET6.0 as u32)].concat();
    found.sort();
    found.dedup();
    let system = std::env::var("SystemRoot").unwrap_or("C:\\Windows".into()).to_lowercase() + "\\";
    let port = |(number, pid): (u16, u32)| {
        let name = names.get(&pid).cloned().unwrap_or_else(|| "Unknown".into());
        let detail = Process::open(PROCESS_QUERY_LIMITED_INFORMATION, pid).and_then(|p| p.file()).unwrap_or_default();
        let can_stop = pid > 4
            && pid != std::process::id()
            && !detail.is_empty()
            && !detail.to_lowercase().starts_with(&system)
            && !SHARED.contains(&name.to_lowercase().as_str())
            && Process::open(PROCESS_TERMINATE, pid).is_some();
        Port { number, pid, name, detail, place: Place::Windows, can_stop }
    };
    found.into_iter().map(port).collect()
}

/// Programs in the distributions that are running.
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
        Place::Windows => {
            let p = Process::open(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, port.pid).ok_or_else(gone)?;
            // Checked while the process is held open, so its number cannot be given away.
            if !same(windows()) {
                return Err(gone());
            }
            unsafe {
                TerminateProcess(p.0, 1).map_err(|e| format!("Cannot stop {}: {}", port.name, e.message()))?;
                if WaitForSingleObject(p.0, 5000) != WAIT_OBJECT_0 {
                    return Err(format!("{} is still running.", port.name));
                }
            }
            Ok(())
        }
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
