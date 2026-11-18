//! The vault's encryption, from NKNote (crates/core/src/crypto.rs): nothing leaves the
//! device unencrypted but `vault.json`, which holds the key slots.
//!
//! password ──Argon2id──▶ KEK ──unwrap──▶ MK (random 256-bit)
//! recovery code ─HKDF──▶ KEK'─unwrap──┘
//! MK ──HKDF──▶ the log key
//!
//! Sealed: [version 1][nonce 24][XChaCha20-Poly1305 ciphertext and tag], the AAD being
//! the file's path in the vault, so a file cannot be passed off as another.

use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use data_encoding::{BASE32_NOPAD, BASE64};
use hkdf::Hkdf;
use serde::{Deserialize, Serialize};
use sha2::Sha256;

pub type Key = [u8; 32];

pub fn random<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).expect("the system's random numbers");
    b
}

pub fn b64(b: &[u8]) -> String {
    BASE64.encode(b)
}

pub fn unb64(s: &str) -> Result<Vec<u8>, String> {
    BASE64.decode(s.as_bytes()).map_err(|e| e.to_string())
}

/// The key the logs are sealed with.
pub fn log_key(master: &Key) -> Key {
    let hk = Hkdf::<Sha256>::new(Some(b"axon-vault"), master);
    let mut out = [0u8; 32];
    hk.expand(b"axon/log/v1", &mut out).expect("hkdf length");
    out
}

pub fn seal(key: &Key, plain: &[u8], aad: &[u8]) -> Vec<u8> {
    let nonce = random::<24>();
    let ct = XChaCha20Poly1305::new(key.into())
        .encrypt(XNonce::from_slice(&nonce), Payload { msg: plain, aad })
        .expect("encrypt");
    let mut out = Vec::with_capacity(1 + 24 + ct.len());
    out.push(1);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    out
}

pub fn open(key: &Key, sealed: &[u8], aad: &[u8]) -> Result<Vec<u8>, String> {
    if sealed.len() < 1 + 24 + 16 || sealed[0] != 1 {
        return Err("not a file of this vault".into());
    }
    XChaCha20Poly1305::new(key.into())
        .decrypt(XNonce::from_slice(&sealed[1..25]), Payload { msg: &sealed[25..], aad })
        .map_err(|_| "a file of the vault does not open with its key (changed or damaged)".to_string())
}

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct KdfParams {
    pub alg: String,
    pub salt: String,
    pub m_kib: u32,
    pub t: u32,
    pub p: u32,
}

/// `vault.json`, in plain text.
#[derive(Debug, Serialize, Deserialize, Clone, PartialEq)]
pub struct VaultHeader {
    pub format: u32,
    pub vault_id: String,
    pub created: i64,
    pub kdf: KdfParams,
    /// MK sealed under the password's KEK.
    pub password_slot: String,
    /// MK sealed under the recovery code's KEK.
    pub recovery_slot: String,
    pub recovery_salt: String,
}

const ARGON_M_KIB: u32 = 64 * 1024;

fn password_kek(password: &str, kdf: &KdfParams) -> Result<Key, String> {
    let params = argon2::Params::new(kdf.m_kib, kdf.t, kdf.p, Some(32)).map_err(|e| e.to_string())?;
    let argon = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params);
    let mut out = [0u8; 32];
    argon.hash_password_into(password.as_bytes(), &unb64(&kdf.salt)?, &mut out).map_err(|e| e.to_string())?;
    Ok(out)
}

fn recovery_kek(code: &[u8], salt: &[u8]) -> Key {
    let hk = Hkdf::<Sha256>::new(Some(salt), code);
    let mut out = [0u8; 32];
    hk.expand(b"axon/recovery/v1", &mut out).expect("hkdf length");
    out
}

/// 32 base32 characters in groups of four.
fn format_recovery(code: &[u8]) -> String {
    BASE32_NOPAD.encode(code).as_bytes().chunks(4).map(|c| String::from_utf8_lossy(c).into_owned()).collect::<Vec<_>>().join("-")
}

fn parse_recovery(code: &str) -> Option<Vec<u8>> {
    let clean: String = code.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_uppercase();
    BASE32_NOPAD.decode(clean.as_bytes()).ok()
}

pub const SHORTEST_PASSWORD: usize = 8;

/// A new vault: its header, master key and recovery code.
pub fn create(password: &str, vault_id: String, now: i64) -> Result<(VaultHeader, Key, String), String> {
    if password.chars().count() < SHORTEST_PASSWORD {
        return Err(format!("the password needs at least {SHORTEST_PASSWORD} characters"));
    }
    let master: Key = random();
    let kdf = KdfParams { alg: "argon2id".into(), salt: b64(&random::<16>()), m_kib: ARGON_M_KIB, t: 3, p: 1 };
    let kek = password_kek(password, &kdf)?;
    let code = random::<20>();
    let rsalt = random::<16>();
    let rkek = recovery_kek(&code, &rsalt);
    let header = VaultHeader {
        format: 1,
        created: now,
        kdf,
        password_slot: b64(&seal(&kek, &master, vault_id.as_bytes())),
        recovery_slot: b64(&seal(&rkek, &master, vault_id.as_bytes())),
        recovery_salt: b64(&rsalt),
        vault_id,
    };
    Ok((header, master, format_recovery(&code)))
}

fn key_of(v: Vec<u8>) -> Result<Key, String> {
    v.try_into().map_err(|_| "the vault's key is damaged".to_string())
}

pub fn unlock_with_password(h: &VaultHeader, password: &str) -> Result<Key, String> {
    let kek = password_kek(password, &h.kdf)?;
    key_of(open(&kek, &unb64(&h.password_slot)?, h.vault_id.as_bytes()).map_err(|_| "wrong password".to_string())?)
}

pub fn unlock_with_recovery(h: &VaultHeader, code: &str) -> Result<Key, String> {
    let code = parse_recovery(code).ok_or("that is not a recovery code")?;
    let rkek = recovery_kek(&code, &unb64(&h.recovery_salt)?);
    key_of(open(&rkek, &unb64(&h.recovery_slot)?, h.vault_id.as_bytes()).map_err(|_| "wrong recovery code".to_string())?)
}

/// Seals the master key under a new password (after the recovery code opened it).
pub fn rewrap_password(h: &mut VaultHeader, master: &Key, password: &str) -> Result<(), String> {
    if password.chars().count() < SHORTEST_PASSWORD {
        return Err(format!("the password needs at least {SHORTEST_PASSWORD} characters"));
    }
    h.kdf.salt = b64(&random::<16>());
    let kek = password_kek(password, &h.kdf)?;
    h.password_slot = b64(&seal(&kek, master, h.vault_id.as_bytes()));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vault_opens_with_its_password_or_recovery_code_only() {
        let (mut h, mk, code) = create("hunter22!", "v1".into(), 0).unwrap();
        assert_eq!(unlock_with_password(&h, "hunter22!").unwrap(), mk);
        assert!(unlock_with_password(&h, "hunter23!").is_err());
        assert_eq!(unlock_with_recovery(&h, &code).unwrap(), mk);
        assert_eq!(unlock_with_recovery(&h, &code.to_lowercase().replace('-', " ")).unwrap(), mk);
        rewrap_password(&mut h, &mk, "new password").unwrap();
        assert_eq!(unlock_with_password(&h, "new password").unwrap(), mk);
        assert!(create("short", "v2".into(), 0).is_err());
    }

    #[test]
    fn a_sealed_file_is_bound_to_its_path() {
        let k = log_key(&random());
        let s = seal(&k, b"hello", b"a/b");
        assert_eq!(open(&k, &s, b"a/b").unwrap(), b"hello");
        assert!(open(&k, &s, b"a/c").is_err());
    }
}
