//! Running things in WSL without showing a console.

use std::io::Write;
use std::process::{Command, Stdio};

/// The name of the only place on Linux
#[cfg(not(windows))]
const HERE: &str = "Linux";

pub fn hidden(program: &str) -> Command {
    let mut c = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(NO_WINDOW).env("WSL_UTF8", "1");
    }
    c.stdin(Stdio::null());
    c
}

#[cfg(not(windows))]
pub fn distributions(_running: bool) -> Vec<String> {
    vec![HERE.into()]
}

/// Installed distributions, or only those already running. Asking does not start any.
#[cfg(windows)]
pub fn distributions(running: bool) -> Vec<String> {
    let mut c = hidden("wsl.exe");
    c.args(["--list", "--quiet"]);
    if running {
        c.arg("--running");
    }
    let Ok(out) = c.output().map(|o| if o.status.success() { o.stdout } else { vec![] }) else { return vec![] };
    names(&String::from_utf8_lossy(&out))
}

#[cfg(any(windows, test))]
fn names(list: &str) -> Vec<String> {
    let text = list.replace(['\0', '\u{feff}'], "");
    let own = |n: &&str| !n.is_empty() && !n.starts_with("docker-desktop");
    text.lines().map(str::trim).filter(own).map(str::to_owned).collect()
}

/// Run a script with sh and return what it writes.
pub fn sh(distribution: &str, script: &str) -> Result<String, String> {
    let failed = |e: std::io::Error| format!("Cannot use {distribution}: {e}");
    #[cfg(windows)]
    let mut shell = hidden("wsl.exe");
    #[cfg(windows)]
    shell.args(["-d", distribution, "--exec", "sh", "-s"]);
    #[cfg(not(windows))]
    let mut shell = hidden("sh");
    #[cfg(not(windows))]
    shell.arg("-s");
    let mut child = shell
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(failed)?;
    if let Some(mut to) = child.stdin.take() {
        let _ = to.write_all(script.as_bytes());
    }
    let out = child.wait_with_output().map_err(failed)?;
    if !out.status.success() {
        return Err(format!("{distribution} did not answer."));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    #[test]
    fn leaves_out_docker() {
        assert_eq!(super::names("docker-desktop\r\nUbuntu-22.04\r\n\r\n"), ["Ubuntu-22.04"]);
    }
}
