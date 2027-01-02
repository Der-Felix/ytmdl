//! Explicit, offline database operations. Starting an HTTP listener never mutates the schema.
use sqlx::{Connection, PgConnection, postgres::PgConnectOptions};
use std::{
    env,
    path::PathBuf,
    process::{Command, Stdio},
};

const MIGRATIONS: &[(i32, &str, &str)] = include!(concat!(env!("OUT_DIR"), "/schema.rs"));
type Result<T> = std::result::Result<T, &'static str>;

pub(crate) async fn migrate(options: PgConnectOptions) -> Result<()> {
    let mut conn = PgConnection::connect_with(&options)
        .await
        .map_err(|_| "database unavailable")?;
    let mut tx = conn.begin().await.map_err(|_| "cannot start migration")?;
    // Same lock as the Go migrator, released automatically on commit or rollback.
    sqlx::query("SELECT pg_advisory_xact_lock(7311402659001)")
        .execute(&mut *tx)
        .await
        .map_err(|_| "cannot lock schema")?;
    sqlx::query("CREATE TABLE IF NOT EXISTS schema_migrations (
        version integer PRIMARY KEY,name text NOT NULL,applied_at timestamptz NOT NULL DEFAULT now())")
        .execute(&mut *tx).await.map_err(|_|"cannot initialize migration ledger")?;
    let done = sqlx::query_as::<_, (i32, String)>(
        "SELECT version,name FROM schema_migrations ORDER BY version",
    )
    .fetch_all(&mut *tx)
    .await
    .map_err(|_| "cannot read migration ledger")?;
    if done.len() > MIGRATIONS.len()
        || done
            .iter()
            .zip(MIGRATIONS)
            .any(|((v, n), (version, name, _))| v != version || n != name)
    {
        return Err("unrecognized schema history");
    }
    // Building indexes on an existing queue can exceed the HTTP query budget.
    if done.len() < MIGRATIONS.len() {
        sqlx::query("SET LOCAL statement_timeout = '10min'")
            .execute(&mut *tx)
            .await
            .map_err(|_| "cannot set migration timeout")?;
    }
    for &(version, name, sql) in &MIGRATIONS[done.len()..] {
        sqlx::raw_sql(sql).execute(&mut *tx).await.map_err(|_| {
            eprintln!("migration {version} failed");
            "schema changes rolled back"
        })?;
        sqlx::query("INSERT INTO schema_migrations(version,name) VALUES ($1,$2)")
            .bind(version)
            .bind(name)
            .execute(&mut *tx)
            .await
            .map_err(|_| "cannot record migration")?;
    }
    tx.commit().await.map_err(|_| "migration commit failed")?;
    println!(
        "schema version {}, applied {}",
        MIGRATIONS.len(),
        MIGRATIONS.len() - done.len()
    );
    Ok(())
}

pub async fn run(command: &std::ffi::OsStr) -> Result<()> {
    let socket = PathBuf::from(
        env::var_os("YTMDL_DB_SOCKET").ok_or("missing local PostgreSQL socket directory")?,
    );
    if !socket.is_absolute() || !socket.join(".s.PGSQL.5432").exists() {
        return Err("local PostgreSQL socket required");
    }
    let db = env::var("YTMDL_DB_NAME").map_err(|_| "missing database name")?;
    if db.is_empty() || db.len() > 63 || !db.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err("invalid database name");
    }
    let options = PgConnectOptions::new_without_pgpass()
        .socket(&socket)
        .port(5432)
        .database(&db);
    if command == "upgrade-identities-local" {
        return upgrade_identities(options).await;
    }
    if command == "prepare-sync-local" {
        let db = sqlx::PgPool::connect_with(options)
            .await
            .map_err(|_| "cannot connect to local catalogue")?;
        super::change_log::start(&db)
            .await
            .map_err(|_| "sync initialization failed")?;
        return super::change_log::tidy(&db)
            .await
            .map_err(|_| "sync maintenance failed");
    }
    if command == "copy-library-local" {
        return super::library_copy::run(options).await;
    }
    if command == "migrate-local" {
        return migrate(options).await;
    }
    // Never restore over an existing database. Restrict the input to a trusted local
    // custom-format pg_dump. The restore process owns its transaction.
    let command = |tool: &str| {
        let mut cmd = Command::new(tool);
        cmd.env_clear()
            .env("PATH", env::var_os("PATH").unwrap_or_default())
            .args(["--no-password", "--host"])
            .arg(&socket)
            .args(["--port", "5432", "--username", options.get_username()])
            .stderr(Stdio::null());
        cmd
    };
    if !command("createdb")
        .args(["--template=template0", &db])
        .status()
        .is_ok_and(|s| s.success())
    {
        return Err("cannot create fresh database, existing databases are never replaced");
    }
    if !command("pg_restore")
        .args([
            "--format=custom",
            "--single-transaction",
            "--no-owner",
            "--no-privileges",
            "--dbname",
            &db,
        ])
        .status()
        .is_ok_and(|s| s.success())
    {
        return Err("restore failed, keep the new database offline for inspection");
    }
    migrate(options).await
}

// This explicit offline pass keeps row comparison and writes in a single transaction.
// Refuse concurrent writers instead of holding a live server up during a rebuild.
async fn upgrade_identities(options: PgConnectOptions) -> Result<()> {
    use ytmdl_server::{
        discography::{KeyVerdict, reread},
        matcher::Recording,
    };
    let mut conn = PgConnection::connect_with(&options)
        .await
        .map_err(|_| "database unavailable")?;
    let mut tx = conn
        .begin()
        .await
        .map_err(|_| "cannot start identity migration")?;
    let locked = sqlx::query_scalar::<_, bool>(
        "SELECT pg_try_advisory_xact_lock(7311402,hashtext(current_schema()))",
    )
    .fetch_one(&mut *tx)
    .await
    .map_err(|_| "cannot lock identity migration")?;
    if !locked {
        return Err("identity migration already active");
    }
    sqlx::query("LOCK TABLE tracks IN SHARE ROW EXCLUSIVE MODE NOWAIT")
        .execute(&mut *tx)
        .await
        .map_err(|_| "offline migration requires an idle tracks table")?;
    let mut after = None::<String>;
    let (mut unchanged, mut rewritten, mut held, mut collisions) = (0, 0, 0, 0);
    loop {
        let rows=sqlx::query_as::<_,(String,String,String,String)>("SELECT id,title,artists_json::text,identity_key FROM tracks WHERE identity_scheme=1 AND ($1::text IS NULL OR id>$1) ORDER BY id LIMIT 200").bind(&after).fetch_all(&mut *tx).await.map_err(|_|"cannot read track identities")?;
        if rows.is_empty() {
            break;
        }
        for (id, title, artists, key) in rows {
            after = Some(id.clone());
            let Ok(names) = serde_json::from_str::<Option<Vec<String>>>(&artists) else {
                held += 1;
                continue;
            };
            let track = Recording {
                title,
                artists: names.unwrap_or_default(),
                ..Default::default()
            };
            let target = match reread(&track, &key) {
                KeyVerdict::NotDerivable => {
                    held += 1;
                    continue;
                }
                KeyVerdict::Current => {
                    unchanged += 1;
                    key
                }
                KeyVerdict::Rewrite(new_key) => {
                    let conflict = sqlx::query_scalar::<_, bool>(
                        "SELECT EXISTS(SELECT 1 FROM tracks WHERE identity_key=$1 AND id<>$2)",
                    )
                    .bind(&new_key)
                    .bind(&id)
                    .fetch_one(&mut *tx)
                    .await
                    .map_err(|_| "cannot verify identity collision")?;
                    if conflict {
                        collisions += 1;
                        continue;
                    }
                    rewritten += 1;
                    new_key
                }
            };
            let changed=sqlx::query("UPDATE tracks SET identity_key=$1,identity_scheme=2 WHERE id=$2 AND identity_scheme=1").bind(target).bind(id).execute(&mut *tx).await.map_err(|_|"cannot update track identity")?;
            if changed.rows_affected() != 1 {
                return Err("track changed during identity migration");
            }
        }
    }
    tx.commit()
        .await
        .map_err(|_| "identity migration commit failed")?;
    println!(
        "unchanged={unchanged} rewritten={rewritten} collisions={collisions} not_derivable={held}"
    );
    if collisions + held > 0 {
        return Err("safe identity updates committed, unresolved rows retained for review");
    }
    Ok(())
}
