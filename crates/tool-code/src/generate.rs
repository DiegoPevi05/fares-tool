//! Values that are often needed.

use std::time::{SystemTime, UNIX_EPOCH};

/// Without characters that look alike, such as 0 and O.
const SETS: [&[u8]; 4] =
    [b"abcdefghijkmnopqrstuvwxyz", b"ABCDEFGHJKLMNPQRSTUVWXYZ", b"23456789", b"!@#$%&*-_=+?"];
const LENGTH: usize = 20;

#[cfg(not(windows))]
fn random<const N: usize>() -> [u8; N] {
    use std::io::Read;
    let mut out = [0; N];
    let read = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut out));
    assert!(read.is_ok(), "the system gives no random numbers");
    out
}

#[cfg(windows)]
fn random<const N: usize>() -> [u8; N] {
    use windows::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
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
    date_of(SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()))
}

fn date_of(seconds: u64) -> String {
    let (mut days, time) = (seconds / 86400, seconds % 86400);
    let leap = |y: u64| y % 4 == 0 && y % 100 != 0 || y % 400 == 0;
    let mut year = 1970;
    while days >= 365 + u64::from(leap(year)) {
        days -= 365 + u64::from(leap(year));
        year += 1;
    }
    let mut month = 1;
    for length in [31, 28 + u64::from(leap(year)), 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
        if days < length {
            break;
        }
        days -= length;
        month += 1;
    }
    let (h, m, s) = (time / 3600, time / 60 % 60, time % 60);
    format!("{year}-{month:02}-{:02}T{h:02}:{m:02}:{s:02}Z", days + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_right() {
        for (t, text) in [
            (0, "1970-01-01T00:00:00Z"),
            (951_782_399, "2000-02-28T23:59:59Z"),
            (951_782_400, "2000-02-29T00:00:00Z"),
            (1_709_251_199, "2024-02-29T23:59:59Z"),
            (1_735_689_599, "2024-12-31T23:59:59Z"),
            (1_798_502_400, "2026-12-29T00:00:00Z"),
        ] {
            assert_eq!(date_of(t), text);
        }
    }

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
