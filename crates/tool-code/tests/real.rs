#![cfg(windows)]
//! With real programs, only ones started here.
use std::io::{BufRead, BufReader};
use std::net::TcpListener;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use tool_code::{ports, Place};

/// Not a test of its own: the program that gets stopped below.
#[test]
fn helper() {
    let Ok(file) = std::env::var("FARES_TEST_LISTEN") else { return };
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    std::fs::write(file, l.local_addr().unwrap().port().to_string()).unwrap();
    std::thread::sleep(Duration::from_secs(30));
}

struct Ends(Child);
impl Drop for Ends {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn finds_and_stops_a_program() {
    let file = std::env::temp_dir().join(format!("fares-port-{}", std::process::id()));
    let mut child = Ends(
        Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "helper"])
            .env("FARES_TEST_LISTEN", &file)
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let number: u16 = (0..100)
        .find_map(|_| {
            std::thread::sleep(Duration::from_millis(50));
            std::fs::read_to_string(&file).ok()?.parse().ok()
        })
        .expect("not listening");
    std::fs::remove_file(&file).unwrap();
    let port = ports::windows().into_iter().find(|p| p.number == number).expect("not in the list");
    assert_eq!((port.pid, &port.place, port.can_stop), (child.0.id(), &Place::Windows, true));
    let wrong = ports::Port { number: number ^ 1, ..port.clone() };
    assert!(ports::stop(&wrong, false).is_err());
    assert!(child.0.try_wait().unwrap().is_none(), "still running");
    ports::stop(&port, false).unwrap();
    assert!(child.0.try_wait().unwrap().is_some());
    assert!(ports::stop(&port, false).is_err(), "only once");
    // Ourselves and the system are never offered.
    let mine = TcpListener::bind("127.0.0.1:0").unwrap();
    let n = mine.local_addr().unwrap().port();
    let list = ports::windows();
    assert!(list.iter().any(|p| p.number == n && !p.can_stop));
    assert!(list.iter().filter(|p| p.pid <= 4).all(|p| !p.can_stop));
}

/// Only where a distribution with Python is already running.
#[test]
fn stops_a_program_in_wsl() {
    let all = ports::wsl().unwrap();
    let Some(Place::Wsl(name)) = all.first().map(|p| p.place.clone()) else { return };
    // Does not end when asked, so it has to be forced.
    let code = "import signal,socket,time
signal.signal(signal.SIGTERM, signal.SIG_IGN)
s=socket.socket(); s.bind(('127.0.0.1',0)); s.listen(); print(s.getsockname()[1],flush=True); time.sleep(40)";
    let mut child = Ends(
        Command::new("wsl.exe").args(["-d", &name, "--exec", "python3", "-c", code]).stdout(Stdio::piped()).spawn().unwrap(),
    );
    let mut line = String::new();
    BufReader::new(child.0.stdout.take().unwrap()).read_line(&mut line).unwrap();
    let Ok(number) = line.trim().parse::<u16>() else { return };
    let port = ports::wsl().unwrap().into_iter().find(|p| p.number == number).expect("not in the list");
    assert!(port.can_stop && port.name.starts_with("python"), "{port:?}");
    assert!(ports::stop(&port, false).unwrap_err().contains("still running"));
    ports::stop(&port, true).unwrap();
    assert!(!ports::wsl().unwrap().iter().any(|p| p.number == number));
}
