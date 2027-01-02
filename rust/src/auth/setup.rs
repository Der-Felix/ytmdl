use super::{Auth, Result, admin, cookies, internal, limit::Limiter, password, store::User};
use axum::response::Response;
use serde::Deserialize;
use std::net::IpAddr;
use subtle::ConstantTimeEq;
use tokio::sync::Mutex;
use ytmdl_server::{
    apperr::{AppError, Code},
    response::RequestId,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Input {
    username: String,
    #[serde(default)]
    display_name: String,
    password: String,
    #[serde(default)]
    setup_token: String,
}

pub struct Setup {
    expected: Mutex<Option<String>>,
    attempts: Limiter,
}

fn completed() -> AppError {
    AppError::new(
        Code::SetupCompleted,
        "Das Initial-Setup wurde bereits abgeschlossen.",
    )
}

impl Setup {
    // Use a private, explicitly provided file during development. Do not copy
    // either service's bootstrap secret to logs or command-line arguments.
    pub fn load() -> Result<Option<Self>> {
        let Some(path) = std::env::var_os("YTMDL_SETUP_TOKEN_FILE") else {
            return Ok(None);
        };
        let file = std::fs::File::open(path).map_err(|_| internal())?;
        let meta = file.metadata().map_err(|_| internal())?;
        if !meta.is_file() || meta.len() > 64 {
            return Err(internal());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o077 != 0 {
                return Err(internal());
            }
        }
        let text = std::io::read_to_string(file).map_err(|_| internal())?;
        let token = text.trim();
        if token.len() != 40 || !token.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(internal());
        }
        Ok(Some(Self {
            expected: Mutex::new(Some(cookies::hash(token))),
            attempts: Limiter::default(),
        }))
    }

    pub async fn create(
        &self,
        auth: &Auth,
        ip: IpAddr,
        agent: &str,
        input: Input,
        id: &RequestId,
    ) -> Result<Response> {
        let username = admin::username(&input.username)?;
        password::validate(&input.password)?;
        let mut expected = self.expected.lock().await;
        let digest = expected.as_ref().ok_or_else(completed)?;
        if sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM users)")
            .fetch_one(&auth.db)
            .await?
        {
            *expected = None;
            return Err(completed());
        }
        self.attempts.reserve(ip, "setup")?;
        if !bool::from(
            digest
                .as_bytes()
                .ct_eq(cookies::hash(&input.setup_token).as_bytes()),
        ) {
            return Err(AppError::new(
                Code::SetupTokenInvalid,
                "Das Setup-Token fehlt oder ist falsch.",
            ));
        }
        let hash = password::hash(input.password).await?;
        let mut tx = auth.db.begin().await?;
        sqlx::query("SELECT pg_advisory_xact_lock(7311402659002)")
            .execute(&mut *tx)
            .await?;
        if sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM users)")
            .fetch_one(&mut *tx)
            .await?
        {
            *expected = None;
            return Err(completed());
        }
        let display = match input.display_name.trim() {
            "" => "Administrator",
            value => value,
        };
        let row=sqlx::query("INSERT INTO users (id,username,display_name,password_hash,role,enabled,created_at,updated_at)
            VALUES ($1,$2,$3,$4,'admin',true,now(),now()) RETURNING id,username,display_name,role,enabled,created_at,updated_at,last_login_at")
            .bind(uuid::Uuid::new_v4().simple().to_string()).bind(username).bind(display).bind(hash).fetch_one(&mut *tx).await?;
        let user = User::read(&row)?;
        let raw = cookies::token()?;
        super::store::insert_session(&mut tx, &user.id, agent, &ip.to_string(), &raw).await?;
        tx.commit().await?;
        *expected = None;
        let mut res = id.created(user);
        cookies::session(res.headers_mut(), &raw, auth.secure);
        cookies::csrf(res.headers_mut(), &cookies::bound(&raw), auth.secure);
        Ok(res)
    }
}
