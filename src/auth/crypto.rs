use super::{Error, Result};
use argon2::{
    password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Algorithm, Argon2, Params, Version,
};
use sha2::{Digest, Sha256};
use std::sync::Arc;
use tokio::sync::Semaphore;

pub fn token() -> Result<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|_| Error::Unavailable)?;
    let mut token = String::with_capacity(64);
    for byte in bytes {
        use std::fmt::Write;
        write!(token, "{byte:02x}").expect("writing to String");
    }
    Ok(token)
}

pub fn canonical_token(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

pub fn digest(value: &str) -> Vec<u8> {
    Sha256::digest(value.as_bytes()).to_vec()
}

const MEMORY_KIB: u32 = 19456;
const ITERATIONS: u32 = 2;
const LANES: u32 = 1;
fn configured() -> Argon2<'static> {
    Argon2::new(
        Algorithm::Argon2id,
        Version::V0x13,
        Params::new(MEMORY_KIB, ITERATIONS, LANES, None).expect("fixed Argon2 parameters"),
    )
}
pub fn needs_rehash(phc: &str) -> bool {
    PasswordHash::new(phc).is_ok_and(|hash| {
        hash.algorithm.as_str() != "argon2id"
            || hash.version != Some(19)
            || hash.params.get_decimal("m") != Some(MEMORY_KIB)
            || hash.params.get_decimal("t") != Some(ITERATIONS)
            || hash.params.get_decimal("p") != Some(LANES)
    })
}

fn hash(value: &str) -> Result<String> {
    configured()
        .hash_password(value.as_bytes(), &SaltString::generate(&mut OsRng))
        .map(|hash| hash.to_string())
        .map_err(|_| Error::Unavailable)
}

pub async fn new_hash(slots: Arc<Semaphore>, password: String) -> Result<String> {
    if !(15..=1024).contains(&password.chars().count()) || password.len() > 1024 {
        return Err(Error::Password);
    }
    let permit = slots.try_acquire_owned().map_err(|_| Error::Busy)?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        hash(&password)
    })
    .await
    .map_err(|_| Error::Unavailable)?
}

pub async fn verify(slots: Arc<Semaphore>, password: String, phc: String) -> Result<bool> {
    if password.len() > 1024 {
        return Ok(false);
    }
    let permit = slots.try_acquire_owned().map_err(|_| Error::Busy)?;
    tokio::task::spawn_blocking(move || {
        let _permit = permit;
        let parsed = PasswordHash::new(&phc).map_err(|_| Error::Unavailable)?;
        Ok(Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok())
    })
    .await
    .map_err(|_| Error::Unavailable)?
}
