use super::{Result, internal};
use axum::http::{HeaderMap, header};
use hmac::{Hmac, Mac};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use ytmdl_server::apperr::{AppError, Code};

pub const SESSION: &str = "ytmdl_session";
pub const CSRF: &str = "ytmdl_csrf";
pub fn token() -> Result<String> {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).map_err(|_| internal())?;
    Ok(hex::encode(b))
}
pub fn hash(raw: &str) -> String {
    hex::encode(Sha256::digest(raw.as_bytes()))
}
pub fn bound(raw: &str) -> String {
    let mut mac =
        Hmac::<Sha256>::new_from_slice(raw.as_bytes()).expect("HMAC accepts any key length");
    mac.update(b"ytmdl csrf token v1");
    hex::encode(mac.finalize().into_bytes())
}
pub fn get<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find(|(k, _)| *k == name)
        .map(|(_, v)| {
            v.strip_prefix('"')
                .and_then(|v| v.strip_suffix('"'))
                .unwrap_or(v)
        })
        .filter(|v| !v.is_empty())
}
pub fn check(headers: &HeaderMap, active: Option<&str>) -> Result<()> {
    let invalid = || AppError::new(Code::CSRFInvalid, "Ungültiges oder fehlendes CSRF-Token.");
    let got = headers
        .get("x-csrf-token")
        .filter(|v| !v.is_empty())
        .ok_or_else(invalid)?
        .as_bytes();
    if let Some(raw) = active
        && bool::from(bound(raw).as_bytes().ct_eq(got))
    {
        return Ok(());
    }
    let cookie = get(headers, CSRF)
        .ok_or_else(|| AppError::new(Code::CSRFInvalid, "Fehlendes CSRF-Cookie."))?;
    if bool::from(cookie.as_bytes().ct_eq(got)) {
        Ok(())
    } else {
        Err(invalid())
    }
}

pub fn csrf(headers: &mut HeaderMap, value: &str, secure: bool) {
    let flag = if secure { "; Secure" } else { "" };
    headers.append(
        header::SET_COOKIE,
        format!("{CSRF}={value}; Path=/; Max-Age=2592000{flag}; SameSite=Lax")
            .parse()
            .expect("hex token"),
    );
}
pub fn session(headers: &mut HeaderMap, value: &str, secure: bool) {
    use std::time::{Duration, SystemTime};
    let (age, expires) = if value.is_empty() {
        (0, SystemTime::UNIX_EPOCH)
    } else {
        (2592000, SystemTime::now() + Duration::from_secs(2592000))
    };
    let flag = if secure { "; Secure" } else { "" };
    let date = httpdate::fmt_http_date(expires);
    headers.append(
        header::SET_COOKIE,
        format!(
            "{SESSION}={value}; Path=/; Expires={date}; Max-Age={age}; HttpOnly{flag}; SameSite=Lax"
        )
        .parse()
        .expect("hex token"),
    );
}
