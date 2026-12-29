//! Local application passcode.
//!
//! The passcode only guards the window of this installation: it is never sent
//! to Telegram and it does not encrypt the TDLib database. What is stored (in
//! the `passcode-hash` GSettings key) is `v1$<iterations>$<salt>$<hash>`, where
//! the hash is SHA-256 iterated over the salt and the passcode.
//!
//! Limitation: the project has no password-hashing dependency, so this is
//! plain iterated SHA-256 from GLib, not a memory-hard function such as
//! Argon2. It stops a casual look at dconf, not an offline brute force of a
//! short numeric passcode by somebody who can already read the user's files
//! (and such a reader can open the TDLib database directly anyway).

use std::io::Read;

use gtk::glib;
use gtk::prelude::*;

use crate::utils;

const HASH_KEY: &str = "passcode-hash";
const AUTO_LOCK_KEY: &str = "passcode-auto-lock";

const VERSION: &str = "v1";
const ITERATIONS: u32 = 60_000;
const SALT_LEN: usize = 16;

/// The auto-lock delays offered in the settings, in seconds; 0 turns it off.
pub(crate) const AUTO_LOCK_CHOICES: [i32; 5] = [0, 60, 5 * 60, 60 * 60, 5 * 60 * 60];

fn sha256(parts: &[&[u8]]) -> Vec<u8> {
    let mut checksum =
        glib::Checksum::new(glib::ChecksumType::Sha256).expect("GLib always has SHA-256");
    for part in parts {
        checksum.update(part);
    }
    checksum.digest()
}

fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn from_hex(hex: &str) -> Option<Vec<u8>> {
    if hex.len() % 2 != 0 || !hex.is_ascii() {
        return None;
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
        .collect()
}

fn derive(passcode: &str, salt: &[u8], iterations: u32) -> Vec<u8> {
    let passcode = passcode.as_bytes();
    let mut hash = sha256(&[salt, passcode]);
    for _ in 1..iterations.max(1) {
        hash = sha256(&[&hash, salt, passcode]);
    }
    hash
}

/// Compares without stopping at the first different byte.
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

fn random_salt() -> Vec<u8> {
    let mut salt = vec![0u8; SALT_LEN];
    let from_os = std::fs::File::open("/dev/urandom")
        .and_then(|mut file| file.read_exact(&mut salt))
        .is_ok();
    if !from_os {
        // No OS source: GLib's generator is not cryptographic, but a salt only
        // has to be unique.
        for chunk in salt.chunks_mut(4) {
            let random = glib::random_int().to_le_bytes();
            chunk.copy_from_slice(&random[..chunk.len()]);
        }
    }
    salt
}

/// The string to store for `passcode` with the given salt and iteration count.
pub(crate) fn hash_with_salt(passcode: &str, salt: &[u8], iterations: u32) -> String {
    format!(
        "{VERSION}${iterations}${}${}",
        to_hex(salt),
        to_hex(&derive(passcode, salt, iterations))
    )
}

/// The string to store for `passcode`, with a fresh random salt.
pub(crate) fn hash(passcode: &str) -> String {
    hash_with_salt(passcode, &random_salt(), ITERATIONS)
}

/// Whether `passcode` matches a string made by [`hash`]. Malformed input never
/// matches.
pub(crate) fn verify(passcode: &str, stored: &str) -> bool {
    let mut parts = stored.split('$');
    let (Some(version), Some(iterations), Some(salt), Some(expected), None) = (
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
        parts.next(),
    ) else {
        return false;
    };
    if version != VERSION {
        return false;
    }
    let (Ok(iterations), Some(salt), Some(expected)) = (
        iterations.parse::<u32>(),
        from_hex(salt),
        from_hex(expected),
    ) else {
        return false;
    };
    if iterations == 0 || iterations > 10_000_000 || expected.is_empty() {
        return false;
    }

    constant_time_eq(&derive(passcode, &salt, iterations), &expected)
}

/// Whether a passcode is set.
pub(crate) fn is_set() -> bool {
    !utils::PaperPlaneSettings::default()
        .string(HASH_KEY)
        .is_empty()
}

/// Whether `passcode` is the stored passcode. False when none is set.
pub(crate) fn check(passcode: &str) -> bool {
    let stored = utils::PaperPlaneSettings::default().string(HASH_KEY);
    !stored.is_empty() && verify(passcode, &stored)
}

/// Stores a new passcode.
pub(crate) fn set(passcode: &str) -> Result<(), glib::BoolError> {
    utils::PaperPlaneSettings::default().set_string(HASH_KEY, &hash(passcode))
}

/// Removes the passcode.
pub(crate) fn clear() -> Result<(), glib::BoolError> {
    utils::PaperPlaneSettings::default().set_string(HASH_KEY, "")
}

/// Seconds without window focus after which the application locks; 0 is off.
pub(crate) fn auto_lock_seconds() -> i32 {
    utils::PaperPlaneSettings::default()
        .int(AUTO_LOCK_KEY)
        .max(0)
}

pub(crate) fn set_auto_lock_seconds(seconds: i32) -> Result<(), glib::BoolError> {
    utils::PaperPlaneSettings::default().set_int(AUTO_LOCK_KEY, seconds.max(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    // A small iteration count keeps the tests fast; the format is the same.
    const TEST_ITERATIONS: u32 = 3;

    #[test]
    fn sha256_matches_the_known_vector() {
        assert_eq!(
            to_hex(&sha256(&[b"abc"])),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        // Parts are concatenated.
        assert_eq!(sha256(&[b"a", b"bc"]), sha256(&[b"abc"]));
    }

    #[test]
    fn hash_then_verify() {
        let stored = hash_with_salt("1234", b"salt", TEST_ITERATIONS);
        assert!(stored.starts_with("v1$3$73616c74$"));
        assert!(verify("1234", &stored));
        assert!(!verify("1235", &stored));
        assert!(!verify("", &stored));
        assert!(!verify("12345", &stored));
    }

    #[test]
    fn the_salt_changes_the_hash() {
        let a = hash_with_salt("1234", b"salt-a", TEST_ITERATIONS);
        let b = hash_with_salt("1234", b"salt-b", TEST_ITERATIONS);
        assert_ne!(a, b);
        assert!(verify("1234", &a));
        assert!(verify("1234", &b));
    }

    #[test]
    fn the_iteration_count_changes_the_hash() {
        let a = hash_with_salt("1234", b"salt", 1);
        let b = hash_with_salt("1234", b"salt", 2);
        assert_ne!(a.rsplit('$').next(), b.rsplit('$').next());
    }

    #[test]
    fn random_salts_differ() {
        let a = hash("secret");
        let b = hash("secret");
        assert_ne!(a, b);
        assert!(verify("secret", &a));
        assert!(verify("secret", &b));
        assert_eq!(a.split('$').nth(2).map(str::len), Some(SALT_LEN * 2));
    }

    #[test]
    fn malformed_strings_never_match() {
        let good = hash_with_salt("1234", b"salt", TEST_ITERATIONS);
        let digest = good.rsplit('$').next().unwrap();
        for stored in [
            String::new(),
            "1234".to_string(),
            "v1$3$73616c74".to_string(),
            format!("v2$3$73616c74${digest}"),
            format!("v1$0$73616c74${digest}"),
            format!("v1$x$73616c74${digest}"),
            format!("v1$3$zz${digest}"),
            "v1$3$73616c74$".to_string(),
            format!("{good}$extra"),
        ] {
            assert!(!verify("1234", &stored), "{stored:?} must not verify");
        }
    }

    #[test]
    fn unicode_passcodes_work() {
        let stored = hash_with_salt("пароль 🔒", b"salt", TEST_ITERATIONS);
        assert!(verify("пароль 🔒", &stored));
        assert!(!verify("пароль", &stored));
    }

    #[test]
    fn hex_round_trip() {
        assert_eq!(
            from_hex(&to_hex(&[0, 1, 0xab, 0xff])),
            Some(vec![0, 1, 0xab, 0xff])
        );
        assert_eq!(from_hex("abc"), None);
        assert_eq!(from_hex("zz"), None);
        assert_eq!(from_hex("éé"), None);
    }
}
