//! Ports used by programs of Windows.

use std::collections::HashMap;
use std::ffi::c_void;

use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, MIB_TCP6ROW_OWNER_PID, MIB_TCPROW_OWNER_PID, TCP_TABLE_OWNER_PID_LISTENER,
};
use windows::Win32::Networking::WinSock::{AF_INET, AF_INET6};
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Threading::*;

use crate::ports::Port;
use crate::Place;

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

/// `same` tells whether a list still has the port with that program.
pub fn stop(port: &Port, same: impl Fn(Vec<Port>) -> bool, gone: impl Fn() -> String) -> Result<(), String> {
    let p = Process::open(PROCESS_TERMINATE | PROCESS_SYNCHRONIZE, port.pid).ok_or_else(&gone)?;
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
