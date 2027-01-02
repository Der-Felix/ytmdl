use super::{Result, internal};
use argon2::{
    Algorithm, Argon2, Params, PasswordHash, PasswordHasher, PasswordVerifier, Version,
    password_hash::SaltString,
};
use std::sync::{Arc, LazyLock};
use tokio::sync::Semaphore;

// Each hash uses 64 MiB with the current Go settings. Keep the permit inside
// the blocking task so cancelling an HTTP request cannot release it early.
static SLOTS: LazyLock<Arc<Semaphore>> = LazyLock::new(|| Arc::new(Semaphore::new(2)));

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T> + Send + 'static,
) -> Result<T> {
    let permit = SLOTS
        .clone()
        .acquire_owned()
        .await
        .map_err(|_| internal())?;
    tokio::task::spawn_blocking(move || {
        let _hold = permit;
        work()
    })
    .await
    .map_err(|_| internal())?
}

pub async fn hash(password: String) -> Result<String> {
    blocking(move || {
        let mut salt = [0u8; 16];
        getrandom::fill(&mut salt).map_err(|_| internal())?;
        let salt = SaltString::encode_b64(&salt).map_err(|_| internal())?;
        let params = Params::new(65536, 3, 2, Some(32)).map_err(|_| internal())?;
        let engine = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
        engine
            .hash_password(password.as_bytes(), &salt)
            .map(|p| p.to_string())
            .map_err(|_| internal())
    })
    .await
}

pub async fn verify(password: String, encoded: String) -> Result<bool> {
    blocking(move || {
        let Ok(parsed) = PasswordHash::new(&encoded) else {
            return Ok(false);
        };
        if parsed.algorithm.as_str() != "argon2id"
            || parsed.version != Some(19)
            || !matches!(parsed.params.get_decimal("m"), Some(1..=131072))
            || !matches!(parsed.params.get_decimal("t"), Some(1..=10))
            || !matches!(parsed.params.get_decimal("p"), Some(1..=16))
        {
            return Ok(false);
        }
        Ok(Argon2::default()
            .verify_password(password.as_bytes(), &parsed)
            .is_ok())
    })
    .await
}

pub(super) fn validate(new: &str) -> Result<()> {
    use ytmdl_server::apperr::{AppError, Code};
    if new.len() < 8 {
        return Err(AppError::new(
            Code::InvalidRequest,
            "Das Passwort muss mindestens 8 Zeichen lang sein.",
        ));
    }
    if new.len() > 128 {
        return Err(AppError::new(
            Code::InvalidRequest,
            "Das Passwort darf maximal 128 Zeichen lang sein.",
        ));
    }
    Ok(())
}
