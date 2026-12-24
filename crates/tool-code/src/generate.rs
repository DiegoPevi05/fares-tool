//! Values that are often needed.

use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
use windows::Win32::System::SystemInformation::GetSystemTime;

/// Without characters that look alike, such as 0 and O.
const SETS: [&[u8]; 4] =
    [b"abcdefghijkmnopqrstuvwxyz", b"ABCDEFGHJKLMNPQRSTUVWXYZ", b"23456789", b"!@#$%&*-_=+?"];
const LENGTH: usize = 20;

fn random<const N: usize>() -> [u8; N] {
    let mut out = [0; N];
    let status = unsafe { BCryptGenRandom(None, &mut out, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    assert!(status.is_ok(), "Windows gives no random numbers");
    out
}

/// Version 4 (random)
pub fn uuid() -> String {
    let mut b: [u8; 16] = random();
    b[6] = b[6] & 0x0F | 0x40;
    b[8] = b[8] & 0x3F | 0x80;
    let hex: String = b.iter().map(|b| format!("{b:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..])
}

/// 20 characters, with at least one of each kind.
pub fn password() -> String {
    let all = SETS.concat();
    loop {
        let mut out = Vec::with_capacity(LENGTH);
        while out.len() < LENGTH {
            let [n] = random::<1>();
            // Leaving out the last few numbers keeps every character equally likely.
            if (n as usize) < 256 / all.len() * all.len() {
                out.push(all[n as usize % all.len()]);
            }
        }
        if SETS.iter().all(|s| out.iter().any(|c| s.contains(c))) {
            return out.into_iter().map(char::from).collect();
        }
    }
}

/// Seconds since 1970
pub fn unix_time() -> String {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()).to_string()
}

/// ISO 8601, in UTC
pub fn date() -> String {
    let t = unsafe { GetSystemTime() };
    format!("{}-{:02}-{:02}T{:02}:{:02}:{:02}Z", t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_look_right() {
        for _ in 0..200 {
            let u = uuid();
            let parts: Vec<_> = u.split('-').map(str::len).collect();
            assert_eq!(parts, [8, 4, 4, 4, 12]);
            assert_eq!(&u[14..15], "4");
            assert!("89ab".contains(&u[19..20]));
            let p = password();
            assert_eq!(p.len(), LENGTH);
            assert!(SETS.iter().all(|s| p.bytes().any(|c| s.contains(&c))), "{p}");
        }
        assert_ne!(uuid(), uuid());
        assert_ne!(password(), password());
        assert_eq!(date().len(), 20);
        assert_eq!(unix_time().len(), 10);
    }
}
