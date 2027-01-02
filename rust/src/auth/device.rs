use super::{Auth, Result, cookies, decode, internal, store, unauthorized};
use axum::{body::Body, http::HeaderMap, response::Response};
use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::HashMap,
    net::IpAddr,
    time::{Duration, Instant},
};
use ytmdl_server::{
    apperr::{AppError, Code},
    response::RequestId,
};

const TTL: Duration = Duration::from_secs(300);
const INTERVAL: Duration = Duration::from_secs(5);

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
pub enum Action {
    Start,
    Poll,
    Preview,
    Confirm,
    Deny,
}
impl Action {
    pub fn parse(path: &str) -> Option<Self> {
        match path.strip_prefix("/api/v1/auth/device")? {
            "" => Some(Self::Start),
            "/poll" => Some(Self::Poll),
            "/preview" => Some(Self::Preview),
            "/confirm" => Some(Self::Confirm),
            "/deny" => Some(Self::Deny),
            _ => None,
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Start {
    device_name: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Poll {
    device_code: String,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Approval {
    user_code: String,
}

struct Grant {
    name: String,
    ip: IpAddr,
    source: IpAddr,
    network: Option<u128>,
    code_hash: String,
    approval: Option<(String, String)>,
    requested: DateTime<Utc>,
    expires: Instant,
    next: Instant,
}
#[derive(Default)]
pub(super) struct Devices {
    grants: HashMap<String, Grant>,
    attempts: HashMap<Action, HashMap<String, Vec<Instant>>>,
}

fn invalid() -> AppError {
    AppError::new(
        Code::InvalidRequest,
        "Der Gerätecode ist ungültig, abgelaufen oder bereits verwendet. Bitte einen neuen Code anfordern.",
    )
}
fn limited(wait: Duration) -> AppError {
    AppError::new(Code::RateLimited, "Bitte kurz warten und erneut versuchen.")
        .with_retry_after(wait.max(Duration::from_secs(1)))
}

impl Devices {
    fn prune(&mut self, now: Instant) {
        self.grants.retain(|_, g| g.expires > now);
    }
    fn admit(&mut self, action: Action, key: String, now: Instant) -> Result<()> {
        let records = self.attempts.entry(action).or_default();
        records.retain(|_, times| {
            times.retain(|t| *t + TTL > now);
            !times.is_empty()
        });
        if records.len() >= 1024
            && !records.contains_key(&key)
            && let Some(old) = records
                .iter()
                .min_by_key(|(_, times)| times.last())
                .map(|(key, _)| key.clone())
        {
            records.remove(&old);
        }
        let times = records.entry(key).or_default();
        if times.len() >= 10 {
            return Err(limited(times[0] + TTL - now));
        }
        times.push(now);
        Ok(())
    }
    fn start(&mut self, name: &str, ip: IpAddr, id: &RequestId) -> Result<Response> {
        let name = name.trim();
        if name.is_empty() || name.len() > 64 || name.contains(['\n', '\r', '\t']) {
            return Err(AppError::new(
                Code::InvalidRequest,
                "Bitte einen Gerätenamen mit höchstens 64 Zeichen angeben.",
            ));
        }
        let now = Instant::now();
        self.prune(now);
        let (source, network) = match ip.to_canonical() {
            IpAddr::V6(v) => (
                IpAddr::V6((v.to_bits() & (u128::MAX << 64)).into()),
                Some(v.to_bits() >> 80),
            ),
            v => (v, None),
        };
        let check = |limit, matches: &dyn Fn(&Grant) -> bool| -> Result<()> {
            let mut matching = self.grants.values().filter(|g| matches(g));
            if matching.clone().count() >= limit
                && let Some(first) = matching.by_ref().map(|g| g.expires).min()
            {
                return Err(limited(first - now));
            }
            Ok(())
        };
        check(5, &|g| g.source == source)?;
        check(16, &|g| network.is_some() && g.network == network)?;
        check(128, &|_| true)?;
        self.admit(Action::Start, source.to_string(), now)?;
        let raw = cookies::token()?;
        for _ in 0..8 {
            let mut bytes = [0; 5];
            getrandom::fill(&mut bytes).map_err(|_| internal())?;
            let code = data_encoding::BASE32_NOPAD.encode(&bytes);
            let code_hash = cookies::hash(&code);
            if self.grants.values().any(|g| g.code_hash == code_hash) {
                continue;
            }
            self.grants.insert(
                cookies::hash(&raw),
                Grant {
                    name: name.into(),
                    ip,
                    source,
                    network,
                    code_hash,
                    approval: None,
                    requested: Utc::now(),
                    expires: now + TTL,
                    next: now,
                },
            );
            return Ok(id.created(
                json!({"device_code":raw,"user_code":format!("{}-{}",&code[..4],&code[4..]),
                "expires_in":TTL.as_secs(),"interval":INTERVAL.as_secs()}),
            ));
        }
        Err(internal())
    }
    fn review(
        &mut self,
        action: Action,
        code: &str,
        s: &store::Session,
        id: &RequestId,
    ) -> Result<Response> {
        let now = Instant::now();
        self.prune(now);
        self.admit(action, s.user.id.clone(), now)?;
        let hash = cookies::hash(&code.trim().replace('-', "").to_ascii_uppercase());
        let (key, g) = self
            .grants
            .iter_mut()
            .find(|(_, g)| g.approval.is_none() && g.code_hash == hash)
            .ok_or_else(invalid)?;
        match action {
            Action::Preview => {
                return Ok(
                    id.ok(json!({"device_name":g.name,"requested_at":g.requested,
                "expires_at":g.requested+TTL,"source_address":g.ip})),
                );
            }
            Action::Confirm => g.approval = Some((s.user.id.clone(), s.id.clone())),
            Action::Deny => {
                let key = key.clone();
                self.grants.remove(&key);
            }
            _ => unreachable!(),
        }
        Ok(id.no_content())
    }
    fn poll(&mut self, key: &str) -> Result<std::result::Result<Grant, &'static str>> {
        let now = Instant::now();
        self.prune(now);
        let g = self.grants.get_mut(key).ok_or_else(invalid)?;
        if now < g.next {
            g.next = now + INTERVAL * 2;
            return Ok(Err("slow_down"));
        }
        g.next = now + INTERVAL;
        if g.approval.is_none() {
            return Ok(Err("authorization_pending"));
        }
        Ok(Ok(self.grants.remove(key).ok_or_else(invalid)?))
    }
}

async fn redeem(auth: &Auth, g: &Grant, ip: IpAddr, id: &RequestId) -> Result<Response> {
    let (user, session) = g.approval.as_ref().ok_or_else(invalid)?;
    let mut tx = auth.db.begin().await?;
    let valid = sqlx::query(
        "SELECT u.id FROM users u JOIN sessions s ON s.user_id=u.id
        WHERE u.id=$1 AND s.id=$2 AND u.enabled AND s.expires_at>now()
        AND s.last_seen_at>=now()-interval '168 hours' FOR UPDATE OF u,s",
    )
    .bind(user)
    .bind(session)
    .fetch_optional(&mut *tx)
    .await?;
    if valid.is_none() || Instant::now() >= g.expires {
        return Err(invalid());
    }
    let raw = cookies::token()?;
    store::insert_session(
        &mut tx,
        user,
        &format!("YTMDL Apple · {}", g.name),
        &ip.to_string(),
        &raw,
    )
    .await?;
    tx.commit().await?;
    let mut res = id.ok(json!({"status":"authorized"}));
    cookies::session(res.headers_mut(), &raw, auth.secure);
    cookies::csrf(res.headers_mut(), &cookies::bound(&raw), auth.secure);
    Ok(res)
}

pub(super) async fn handle(
    auth: &Auth,
    action: Action,
    ip: IpAddr,
    session: Option<&store::Session>,
    headers: &HeaderMap,
    body: Body,
    id: &RequestId,
) -> Result<Response> {
    match action {
        Action::Start => {
            let input: Start = decode(headers, body).await?;
            auth.devices.lock().await.start(&input.device_name, ip, id)
        }
        Action::Poll => {
            let input: Poll = decode(headers, body).await?;
            if input.device_code.len() != 64 {
                return Err(invalid());
            }
            let key = cookies::hash(&input.device_code);
            // Consume before awaiting database work. Even concurrent polls can issue at most one session.
            let grant = match auth.devices.lock().await.poll(&key)? {
                Err(status) => return Ok(id.ok(json!({"status":status}))),
                Ok(g) => g,
            };
            redeem(auth, &grant, ip, id).await
        }
        _ => {
            let input: Approval = decode(headers, body).await?;
            auth.devices.lock().await.review(
                action,
                &input.user_code,
                session.ok_or_else(unauthorized)?,
                id,
            )
        }
    }
}
