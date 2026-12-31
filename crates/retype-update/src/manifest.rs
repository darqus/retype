//! Signed update manifests and Ed25519 / SHA-256 primitives.

use std::io::Read as _;
use std::path::Path;

use ed25519_dalek::pkcs8::{DecodePrivateKey, EncodePrivateKey};
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use retype_config::Config;
use sha2::{Digest, Sha256};

/// Public key that signs Retype's update manifests.
///
/// The matching private key is kept by the maintainer, never in this
/// repository. A user can override it with the `update-key` setting; release
/// builds can embed a key with the `RETYPE_UPDATE_KEY` build-time variable.
pub const PUBLIC_KEY: &str = "020b2f1c604ba714a57370b2cbc8a33a3d5e983b1f54fe592938add959b7077b";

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
        let key: [u8; 32] = public_key
            .try_into()
            .map_err(|_| "the update key must be 32 bytes".to_string())?;
        let verifying_key = VerifyingKey::from_bytes(&key)
            .map_err(|_| "the update key is not a valid Ed25519 key".to_string())?;
        let signature = Signature::from_slice(&self.signature)
            .map_err(|_| "the manifest signature must be 64 bytes".to_string())?;
        verifying_key
            .verify_strict(&self.signed, &signature)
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

/// Lowercase hex digest of a file, streamed in chunks.
pub fn file_sha256(path: &Path) -> Result<String, String> {
    let mut file =
        std::fs::File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|error| format!("{}: {error}", path.display()))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(encode_hex(&hasher.finalize()))
}

pub fn encode_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

pub fn decode_hex(text: &str) -> Result<Vec<u8>, String> {
    let text = text.trim();
    // Byte slicing below is only safe on ASCII.
    if !text.is_ascii() {
        return Err("hex value has non-ASCII characters".into());
    }
    if !text.len().is_multiple_of(2) {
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

/// Generate a signing key pair.
///
/// Returns the public key as hex (for `RETYPE_UPDATE_KEY` or `update-key`) and
/// the private key as a hex-encoded PKCS#8 document (compatible with OpenSSL
/// and previous `ring`-based builds).
pub fn generate_keypair() -> Result<(String, String), String> {
    let seed = random_seed()?;
    let key = SigningKey::from_bytes(&seed);
    let document = key
        .to_pkcs8_der()
        .map_err(|_| "cannot encode the Ed25519 private key".to_string())?;
    Ok((
        encode_hex(key.verifying_key().as_bytes()),
        encode_hex(document.as_bytes()),
    ))
}

/// Sign a manifest that does not have a signature line yet.
///
/// Accepts a hex-encoded PKCS#8 private key or a hex-encoded 32-byte seed.
/// The signature covers every byte before the `signature` line, exactly as
/// [`Manifest::parse`] accumulates them.
pub fn sign_manifest(text: &str, key_hex: &str) -> Result<String, String> {
    if text
        .lines()
        .any(|line| line.trim_start().starts_with("signature"))
    {
        return Err("the manifest is already signed".into());
    }
    let key = signing_key_from_hex(key_hex)?;
    let mut payload = text.to_string();
    if !payload.ends_with('\n') {
        payload.push('\n');
    }
    let signature = key.sign(payload.as_bytes());
    Ok(format!(
        "{payload}signature = {}\n",
        encode_hex(&signature.to_bytes())
    ))
}

fn signing_key_from_hex(key_hex: &str) -> Result<SigningKey, String> {
    let document = decode_hex(key_hex)?;
    if document.len() == 32 {
        let seed: [u8; 32] = document
            .try_into()
            .map_err(|_| "the key seed must be 32 bytes".to_string())?;
        return Ok(SigningKey::from_bytes(&seed));
    }
    SigningKey::from_pkcs8_der(&document)
        .map_err(|_| "the key is not a PKCS#8 Ed25519 private key".to_string())
}

#[cfg(unix)]
fn random_seed() -> Result<[u8; 32], String> {
    let mut seed = [0u8; 32];
    let mut file = std::fs::File::open("/dev/urandom")
        .map_err(|error| format!("cannot open /dev/urandom: {error}"))?;
    file.read_exact(&mut seed)
        .map_err(|error| format!("cannot read /dev/urandom: {error}"))?;
    Ok(seed)
}

#[cfg(windows)]
fn random_seed() -> Result<[u8; 32], String> {
    use windows_sys::Win32::Security::Cryptography::{
        BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG,
    };
    let mut seed = [0u8; 32];
    // SAFETY: `seed` is a valid 32-byte buffer and null handle with
    // BCRYPT_USE_SYSTEM_PREFERRED_RNG selects the OS system RNG.
    let status = unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            seed.as_mut_ptr(),
            seed.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status != 0 {
        return Err(format!("BCryptGenRandom failed with NTSTATUS {status:#x}"));
    }
    Ok(seed)
}

#[cfg(not(any(unix, windows)))]
fn random_seed() -> Result<[u8; 32], String> {
    Err("key generation is unsupported on this platform".into())
}

/// The 32-byte update public key.
///
/// Priority: the `update-key` setting, then the build-time `RETYPE_UPDATE_KEY`,
/// then the built-in project key.
pub fn update_key(config: &Config) -> Result<Vec<u8>, String> {
    let text = resolve_key_text(&config.update_key, option_env!("RETYPE_UPDATE_KEY"));
    let key = decode_hex(text)?;
    if key.len() != 32 {
        return Err("the update key must be 32 bytes of hex (Ed25519 public key)".into());
    }
    Ok(key)
}

fn resolve_key_text<'a>(configured: &'a str, build_key: Option<&'a str>) -> &'a str {
    let configured = configured.trim();
    if !configured.is_empty() {
        return configured;
    }
    if let Some(key) = build_key.map(str::trim).filter(|key| !key.is_empty()) {
        return key;
    }
    PUBLIC_KEY
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEED: [u8; 32] = [7u8; 32];

    fn keypair() -> SigningKey {
        SigningKey::from_bytes(&SEED)
    }

    fn signed_manifest(payload: &str) -> String {
        sign_manifest(payload, &encode_hex(&keypair().to_bytes())).unwrap()
    }

    const PAYLOAD: &str = "version = 0.2.0\nurl = /tmp/retype.deb\nsha256 = abcd\n";

    #[test]
    fn verifies_a_signed_manifest() {
        let manifest = Manifest::parse(&signed_manifest(PAYLOAD)).unwrap();
        assert_eq!(manifest.version, "0.2.0");
        assert_eq!(manifest.url, "/tmp/retype.deb");
        assert!(manifest
            .verify(keypair().verifying_key().as_bytes())
            .is_ok());
    }

    #[test]
    fn matches_rfc8032_test_vector() {
        // RFC 8032 section 7.1, TEST 1 (empty message).
        let seed =
            decode_hex("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60").unwrap();
        let public = "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a";
        let expected_sig = concat!(
            "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e06522490155",
            "5fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b"
        );
        let key = signing_key_from_hex(&encode_hex(&seed)).unwrap();
        assert_eq!(encode_hex(key.verifying_key().as_bytes()), public);
        let sig = key.sign(b"");
        assert_eq!(encode_hex(&sig.to_bytes()), expected_sig);
        let verifying =
            VerifyingKey::from_bytes(&decode_hex(public).unwrap().try_into().unwrap()).unwrap();
        verifying
            .verify_strict(
                b"",
                &Signature::from_slice(&decode_hex(expected_sig).unwrap()).unwrap(),
            )
            .unwrap();
    }

    #[test]
    fn rejects_tampering_and_wrong_keys() {
        let signed = signed_manifest(PAYLOAD);
        let manifest = Manifest::parse(&signed).unwrap();
        // Change signed content but keep the old signature.
        let tampered =
            Manifest::parse(&signed.replace("version = 0.2.0", "version = 9.9.9")).unwrap();
        let other = SigningKey::from_bytes(&[9u8; 32]);
        assert!(manifest.verify(other.verifying_key().as_bytes()).is_err());
        assert!(tampered
            .verify(keypair().verifying_key().as_bytes())
            .is_err());
        // A short or malformed key/signature is an error, never a panic.
        assert!(manifest.verify(&[1, 2, 3]).is_err());
        let last_line = signed.lines().last().unwrap().to_string();
        let bad_sig = signed.replace(&last_line, "signature = 00");
        assert!(Manifest::parse(&bad_sig)
            .unwrap()
            .verify(keypair().verifying_key().as_bytes())
            .is_err());
    }

    #[test]
    fn signature_must_be_last_and_known() {
        assert!(Manifest::parse("version = 1\nsignature = 00\nurl = x\n").is_err());
        assert!(Manifest::parse("version = 1\nurl = x\nsha256 = a\nmystery = 1\n").is_err());
        assert!(Manifest::parse("version = 1\nurl = x\n").is_err());
    }

    #[test]
    fn generated_keys_sign_and_verify() {
        let (public, private) = generate_keypair().unwrap();
        assert_eq!(decode_hex(&public).unwrap().len(), 32);
        assert!(signing_key_from_hex(&private).is_ok());
        let signed = sign_manifest(PAYLOAD, &private).unwrap();
        let manifest = Manifest::parse(&signed).unwrap();
        let key = decode_hex(&public).unwrap();
        assert!(manifest.verify(&key).is_ok());
        // A different key does not accept it.
        let (other, _) = generate_keypair().unwrap();
        assert!(manifest.verify(&decode_hex(&other).unwrap()).is_err());
        // Signing twice is refused.
        assert!(sign_manifest(&signed, &private).is_err());
        // A manifest without a trailing newline is normalized first.
        let signed = sign_manifest("version = 1\nurl = x\nsha256 = a", &private).unwrap();
        assert!(Manifest::parse(&signed).unwrap().verify(&key).is_ok());
    }

    #[test]
    fn accepts_ring_style_pkcs8_and_raw_seed() {
        // Real key generated by the previous ring-based `retype update keygen`.
        let seed_hex = "77e987caac16fcdd5ab3d5a31c10a89e37c1e275b41ac69f1fd5f7cd130f2a7b";
        let public = "82843553edb076ff945a89b78e5568214f1d7834179690e5f832c7af96c67b6b";
        let ring_hex = format!("3051020101300506032b657004220420{seed_hex}812100{public}");
        let from_doc = sign_manifest(PAYLOAD, &ring_hex).unwrap();
        let from_seed = sign_manifest(PAYLOAD, seed_hex).unwrap();
        assert_eq!(from_doc, from_seed);
        let manifest = Manifest::parse(&from_doc).unwrap();
        assert!(manifest.verify(&decode_hex(public).unwrap()).is_ok());
    }

    #[test]
    fn key_priority_is_config_then_build_then_default() {
        assert_eq!(resolve_key_text("", None), PUBLIC_KEY);
        assert_eq!(resolve_key_text("  ", Some("  ")), PUBLIC_KEY);
        assert_eq!(resolve_key_text("", Some("aabb")), "aabb");
        assert_eq!(resolve_key_text(" cc ", Some("aabb")), "cc");

        let mut config = Config::default();
        assert_eq!(update_key(&config).unwrap().len(), 32);
        config.update_key = "00".repeat(32);
        assert_eq!(update_key(&config).unwrap().len(), 32);
        config.update_key = "not hex".into();
        assert!(update_key(&config).is_err());
        config.update_key = "00".repeat(31);
        assert!(update_key(&config).is_err());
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
    fn non_ascii_hex_is_an_error_not_a_panic() {
        assert!(decode_hex("€x").is_err());
        assert!(decode_hex("фф").is_err());
        assert_eq!(decode_hex("00ff").unwrap(), vec![0, 255]);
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
