//! Authenticated encryption for the history and diary files.
//!
//! The key is derived from the user's password with Argon2id (memory-hard)
//! and the records are sealed with ChaCha20-Poly1305. The password itself is
//! never stored. Entries are hex-encoded so the file stays line-based.

use argon2::{Algorithm, Argon2, Params, Version};
use ring::aead::{Aad, LessSafeKey, Nonce, UnboundKey, CHACHA20_POLY1305};
use ring::rand::{SecureRandom, SystemRandom};

/// First line of an encrypted diary.
pub const DIARY_MAGIC: &str = "# retype diary v1 encrypted";
/// First line of an encrypted clipboard history.
pub const HISTORY_MAGIC: &str = "# retype clipboard history v1 encrypted";

const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 12;
const KEY_LEN: usize = 32;

/// Whether a diary file is encrypted.
pub fn is_encrypted(text: &str, magic: &str) -> bool {
    text.starts_with(magic)
}

/// Encrypt a plain diary text.
pub fn encrypt(password: &str, magic: &str, plaintext: &str) -> Result<String, String> {
    let random = SystemRandom::new();
    let mut salt = [0u8; SALT_LEN];
    random
        .fill(&mut salt)
        .map_err(|_| "diary: no randomness".to_string())?;
    let mut nonce_bytes = [0u8; NONCE_LEN];
    random
        .fill(&mut nonce_bytes)
        .map_err(|_| "diary: no randomness".to_string())?;

    let key = derive_key(password, &salt)?;
    let unbound =
        UnboundKey::new(&CHACHA20_POLY1305, &key).map_err(|_| "diary: bad key".to_string())?;
    let key = LessSafeKey::new(unbound);
    let nonce = Nonce::assume_unique_for_key(nonce_bytes);

    let mut sealed = plaintext.as_bytes().to_vec();
    key.seal_in_place_append_tag(nonce, Aad::empty(), &mut sealed)
        .map_err(|_| "diary: encryption failed".to_string())?;

    Ok(format!(
        "{magic}\n{}\n{}\n{}\n",
        hex(&salt),
        hex(&nonce_bytes),
        hex(&sealed)
    ))
}

/// Decrypt an encrypted diary text.
pub fn decrypt(password: &str, magic: &str, text: &str) -> Result<String, String> {
    let mut lines = text.lines();
    if lines.next() != Some(magic) {
        return Err("diary: not encrypted".into());
    }
    let salt = unhex(lines.next().ok_or("diary: missing salt")?).ok_or("diary: bad salt")?;
    let nonce_bytes =
        unhex(lines.next().ok_or("diary: missing nonce")?).ok_or("diary: bad nonce")?;
    let mut sealed = unhex(lines.next().ok_or("diary: missing data")?).ok_or("diary: bad data")?;
    if salt.len() != SALT_LEN || nonce_bytes.len() != NONCE_LEN {
        return Err("diary: damaged file".into());
    }

    let key = derive_key(password, &salt)?;
    let unbound =
        UnboundKey::new(&CHACHA20_POLY1305, &key).map_err(|_| "diary: bad key".to_string())?;
    let key = LessSafeKey::new(unbound);
    let nonce = Nonce::assume_unique_for_key(
        nonce_bytes
            .as_slice()
            .try_into()
            .map_err(|_| "diary: bad nonce")?,
    );
    let opened = key
        .open_in_place(nonce, Aad::empty(), &mut sealed)
        .map_err(|_| "diary: wrong password or damaged file".to_string())?;
    String::from_utf8(opened.to_vec()).map_err(|_| "diary: not UTF-8".to_string())
}

fn derive_key(password: &str, salt: &[u8]) -> Result<[u8; KEY_LEN], String> {
    // 19 MiB, 2 passes: memory-hard but acceptable for an interactive unlock.
    let params =
        Params::new(19 * 1024, 2, 1, Some(KEY_LEN)).map_err(|error| format!("diary: {error}"))?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = [0u8; KEY_LEN];
    argon
        .hash_password_into(password.as_bytes(), salt, &mut key)
        .map_err(|error| format!("diary: {error}"))?;
    Ok(key)
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    // Only ASCII is one byte per character, so only then are the byte
    // indexes below character boundaries.
    if !text.is_ascii() || !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|index| u8::from_str_radix(&text[index..index + 2], 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let sealed = encrypt(
            "secret",
            DIARY_MAGIC,
            "# retype diary v1\n1\tapp\twin\thello\n",
        )
        .unwrap();
        assert!(is_encrypted(&sealed, DIARY_MAGIC));
        let opened = decrypt("secret", DIARY_MAGIC, &sealed).unwrap();
        assert_eq!(opened, "# retype diary v1\n1\tapp\twin\thello\n");
    }

    #[test]
    fn wrong_password_fails() {
        let sealed = encrypt("secret", DIARY_MAGIC, "hello").unwrap();
        assert!(decrypt("other", DIARY_MAGIC, &sealed).is_err());
    }

    #[test]
    fn tampering_fails() {
        let sealed = encrypt("secret", DIARY_MAGIC, "hello").unwrap();
        let mut lines: Vec<String> = sealed.lines().map(str::to_string).collect();
        let last = lines.len() - 1;
        let mut data = lines[last].clone();
        // Flip the first byte to something it is not already.
        let replacement = if data.starts_with("00") { "11" } else { "00" };
        data.replace_range(0..2, replacement);
        lines[last] = data;
        assert!(decrypt("secret", DIARY_MAGIC, &lines.join("\n")).is_err());
    }

    #[test]
    fn magic_separates_the_file_kinds() {
        let sealed = encrypt("secret", HISTORY_MAGIC, "entry").unwrap();
        assert!(is_encrypted(&sealed, HISTORY_MAGIC));
        assert!(!is_encrypted(&sealed, DIARY_MAGIC));
        assert!(decrypt("secret", DIARY_MAGIC, &sealed).is_err());
        assert_eq!(decrypt("secret", HISTORY_MAGIC, &sealed).unwrap(), "entry");
    }

    #[test]
    fn non_ascii_hex_is_rejected_instead_of_panicking() {
        assert_eq!(unhex("€x"), None);
        assert_eq!(unhex("фф"), None);
        assert_eq!(unhex("00ff"), Some(vec![0, 255]));
    }

    #[test]
    fn plaintext_is_not_encrypted() {
        assert!(!is_encrypted("# retype diary v1\n", DIARY_MAGIC));
        assert_eq!(
            decrypt("x", DIARY_MAGIC, "# retype diary v1\n").unwrap_err(),
            "diary: not encrypted"
        );
    }

    #[test]
    fn every_encryption_uses_a_fresh_nonce() {
        let first = encrypt("secret", DIARY_MAGIC, "hello").unwrap();
        let second = encrypt("secret", DIARY_MAGIC, "hello").unwrap();
        assert_ne!(first, second);
        assert_eq!(decrypt("secret", DIARY_MAGIC, &first).unwrap(), "hello");
        assert_eq!(decrypt("secret", DIARY_MAGIC, &second).unwrap(), "hello");
    }
}
