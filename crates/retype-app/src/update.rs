//! Signed update manifests.
//!
//! A manifest is a small text file:
//!
//! ```text
//! version = 0.2.0
//! url = https://example.invalid/retype_0.2.0_amd64.deb
//! sha256 = <hex digest of the package>
//! signature = <hex Ed25519 signature of every line above>
//! ```
//!
//! The signature line is excluded from the signed bytes and must be last.

use std::path::Path;

use ring::digest::{digest, SHA256};
use ring::signature::{UnparsedPublicKey, ED25519};

/// A parsed and (optionally) verified update manifest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub version: String,
    pub url: String,
    pub sha256: String,
    pub signature: Vec<u8>,
    /// Exactly the bytes the signature covers.
    signed: Vec<u8>,
}

impl Manifest {
    /// Parse a manifest, rejecting unknown keys and malformed values.
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut version = None;
        let mut url = None;
        let mut sha256 = None;
        let mut signature = None;
        let mut signed = Vec::new();
        for (index, line) in text.split_inclusive('\n').enumerate() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                signed.extend_from_slice(line.as_bytes());
                continue;
            }
            let Some((key, value)) = trimmed.split_once('=') else {
                return Err(format!("line {}: expected `key = value`", index + 1));
            };
            let key = key.trim();
            let value = value.trim();
            if key == "signature" {
                if signature.is_some() {
                    return Err("duplicate `signature`".into());
                }
                signature = Some(decode_hex(value)?);
                continue;
            }
            if signature.is_some() {
                return Err(format!("line {}: `signature` must be last", index + 1));
            }
            signed.extend_from_slice(line.as_bytes());
            match key {
                "version" => version = Some(value.to_string()),
                "url" => url = Some(value.to_string()),
                "sha256" => sha256 = Some(value.to_lowercase()),
                other => return Err(format!("line {}: unknown key `{other}`", index + 1)),
            }
        }
        Ok(Self {
            version: version.ok_or("missing `version`")?,
            url: url.ok_or("missing `url`")?,
            sha256: sha256.ok_or("missing `sha256`")?,
            signature: signature.ok_or("missing `signature`")?,
            signed,
        })
    }

    /// Check the Ed25519 signature against a 32-byte public key.
    pub fn verify(&self, public_key: &[u8]) -> Result<(), String> {
        UnparsedPublicKey::new(&ED25519, public_key)
            .verify(&self.signed, &self.signature)
            .map_err(|_| "the manifest signature does not match".to_string())
    }
}

/// Whether `candidate` is a newer dotted version than `current`.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    let parse = |version: &str| -> Vec<u64> {
        version
            .trim()
            .trim_start_matches('v')
            .split(['.', '-'])
            .map(|part| part.parse().unwrap_or(0))
            .collect()
    };
    let candidate = parse(candidate);
    let current = parse(current);
    for index in 0..candidate.len().max(current.len()) {
        let left = candidate.get(index).copied().unwrap_or(0);
        let right = current.get(index).copied().unwrap_or(0);
        if left != right {
            return left > right;
        }
    }
    false
}

/// Lowercase hex digest of a file.
pub fn file_sha256(path: &Path) -> Result<String, String> {
    let bytes = std::fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
    Ok(encode_hex(digest(&SHA256, &bytes).as_ref()))
}

pub fn encode_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

pub fn decode_hex(text: &str) -> Result<Vec<u8>, String> {
    let text = text.trim();
    if text.len() % 2 != 0 {
        return Err("hex value has an odd length".into());
    }
    (0..text.len())
        .step_by(2)
        .map(|index| {
            u8::from_str_radix(&text[index..index + 2], 16)
                .map_err(|_| format!("invalid hex at byte {index}"))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};

    const SEED: [u8; 32] = [7u8; 32];

    fn keypair() -> Ed25519KeyPair {
        Ed25519KeyPair::from_seed_unchecked(&SEED).unwrap()
    }

    /// Sign every line before the signature.
    fn signed_manifest(payload: &str) -> String {
        let keypair = keypair();
        let signature = keypair.sign(payload.as_bytes());
        format!("{payload}signature = {}\n", encode_hex(signature.as_ref()))
    }

    const PAYLOAD: &str = "version = 0.2.0\nurl = /tmp/retype.deb\nsha256 = abcd\n";

    #[test]
    fn verifies_a_signed_manifest() {
        let manifest = Manifest::parse(&signed_manifest(PAYLOAD)).unwrap();
        assert_eq!(manifest.version, "0.2.0");
        assert_eq!(manifest.url, "/tmp/retype.deb");
        assert!(manifest.verify(keypair().public_key().as_ref()).is_ok());
    }

    #[test]
    fn rejects_tampering_and_wrong_keys() {
        let signed = signed_manifest(PAYLOAD);
        let manifest = Manifest::parse(&signed).unwrap();
        // Change signed content but keep the old signature.
        let tampered =
            Manifest::parse(&signed.replace("version = 0.2.0", "version = 9.9.9")).unwrap();
        let other = Ed25519KeyPair::from_seed_unchecked(&[9u8; 32]).unwrap();
        assert!(manifest.verify(other.public_key().as_ref()).is_err());
        assert!(tampered.verify(keypair().public_key().as_ref()).is_err());
    }

    #[test]
    fn signature_must_be_last_and_known() {
        assert!(Manifest::parse("version = 1\nsignature = 00\nurl = x\n").is_err());
        assert!(Manifest::parse("version = 1\nurl = x\nsha256 = a\nmystery = 1\n").is_err());
        assert!(Manifest::parse("version = 1\nurl = x\n").is_err());
    }

    #[test]
    fn versions_compare_numerically() {
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(is_newer("1.0.1", "1.0"));
        assert!(!is_newer("1.0", "1.0.0"));
        assert!(!is_newer("0.9", "0.10"));
        assert!(is_newer("v2.0", "1.9.9"));
    }

    #[test]
    fn hashes_a_file() {
        let path = std::env::temp_dir().join(format!("retype-hash-{}.bin", std::process::id()));
        std::fs::write(&path, b"abc").unwrap();
        let digest = file_sha256(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        // SHA-256 of "abc".
        assert_eq!(
            digest,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}
