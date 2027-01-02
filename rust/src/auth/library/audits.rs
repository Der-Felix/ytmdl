use super::*;
use chrono::{DateTime, Utc};
use sqlx::postgres::PgRow;
const ROOT: &str = "/api/v1/library/audits";
pub(super) fn matches(path: &str) -> bool {
    path == ROOT
        || path
            .strip_prefix(ROOT)
            .and_then(|p| p.strip_prefix('/'))
            .is_some_and(|p| {
                let key = p.strip_suffix("/findings").unwrap_or(p);
                !key.is_empty() && !key.contains('/')
            })
}
pub(in crate::auth) fn run(row: PgRow) -> Result<Value> {
    let start: DateTime<Utc> = row.try_get("started_at")?;
    let end: Option<DateTime<Utc>> = row.try_get("finished_at")?;
    let mut item = json!({"id":row.try_get::<&str,_>("id")?,"mode":row.try_get::<&str,_>("mode")?,
        "status":row.try_get::<&str,_>("status")?,"created_at":timestamp(row.try_get("created_at")?),
        "started_at":timestamp(start),"duration_ms":end.map_or(0,|t|(t-start).num_milliseconds()),
        "scanned":row.try_get::<i32,_>("scanned")?,"total":row.try_get::<i32,_>("total")?,
        "findings_count":row.try_get::<i32,_>("findings_count")?});
    if let Some(t) = end {
        item["finished_at"] = json!(timestamp(t));
    }
    for key in ["created_by", "error_summary"] {
        if let Some(v) = row
            .try_get::<Option<&str>, _>(key)?
            .filter(|s| !s.is_empty())
        {
            item[key] = json!(v);
        }
    }
    Ok(item)
}
fn finding(row: PgRow) -> Result<Value> {
    let code: &str = row.try_get("finding_code")?;
    let raw: Value = serde_json::from_str(row.try_get("proof")?).map_err(|_| internal())?;
    let mut proof = json!({});
    for k in [
        "level",
        "expected_path",
        "actual_path",
        "expected_tag",
        "actual_tag",
        "codec",
        "source_provider",
        "source_id",
        "isrc",
        "sha256",
        "canonical_path",
        "canonical_file_id",
        "details",
    ] {
        if let Some(v) = raw[k].as_str().filter(|s| !s.is_empty()) {
            proof[k] = json!(v);
        }
    }
    for k in ["size_bytes", "duration_ms"] {
        if let Some(v) = raw[k].as_i64().filter(|n| *n != 0) {
            proof[k] = json!(v);
        }
    }
    if let Some(tags) = raw["mismatched_tags"]
        .as_array()
        .filter(|a| !a.is_empty() && a.iter().all(Value::is_string))
    {
        proof["mismatched_tags"] = json!(tags);
    }
    let action = suggested(code, &proof);
    let mut item = json!({"finding_code":code,"evidence":proof,"created_at":timestamp(row.try_get("created_at")?)});
    if let Some(v) = action {
        item["suggested_action"] = json!(v);
    }
    for k in [
        "id",
        "run_id",
        "severity",
        "relative_path",
        "artist_id",
        "release_id",
        "track_id",
        "artist_name",
        "release_title",
        "track_title",
    ] {
        if let Some(v) = row
            .try_get::<Option<&str>, _>(k)?
            .filter(|v| !v.is_empty() || k == "relative_path")
        {
            item[k] = json!(v);
        }
    }
    Ok(item)
}
pub(super) async fn handle(db: &PgPool, uri: &Uri, id: &RequestId) -> Result<Response> {
    let path = uri.path().trim_start_matches(ROOT).trim_start_matches('/');
    let findings = path.strip_suffix("/findings");
    if !path.is_empty() && findings.is_none() {
        let row = if path == "current" {
            sqlx::query("SELECT * FROM library_audit_runs ORDER BY (status='running') DESC, started_at DESC LIMIT 1").fetch_optional(db).await?
        } else {
            Some(
                sqlx::query("SELECT * FROM library_audit_runs WHERE id=$1")
                    .bind(path)
                    .fetch_optional(db)
                    .await?
                    .ok_or_else(|| AppError::new(Code::FileNotFound, "Audit run not found."))?,
            )
        };
        return Ok(id.ok(row.map(run).transpose()?));
    }
    let params = Params::parse(uri);
    let (default, max) = if findings.is_some() {
        (50, 200)
    } else {
        (20, 100)
    };
    let limit = params.number("limit", default, 1)?.min(max);
    let offset = params.number("offset", 0, 0)?;
    let mut tx = db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    let (items, total): (Vec<Value>, i64) = if let Some(key) = findings {
        let filter = |q: &mut Sql| {
            q.push(" WHERE f.run_id=").push_bind(key.to_owned());
            for name in [
                "severity",
                "finding_code",
                "artist_id",
                "release_id",
                "track_id",
            ] {
                let v = params.get(name);
                if !v.is_empty() {
                    q.push(" AND f.")
                        .push(name)
                        .push("=")
                        .push_bind(v.to_owned());
                }
            }
        };
        let mut count = Sql::new("SELECT count(*) FROM library_audit_findings f");
        filter(&mut count);
        let total = count.build_query_scalar().fetch_one(&mut *tx).await?;
        let mut q=Sql::new("SELECT f.*, f.evidence::text AS proof,a.name AS artist_name,r.title AS release_title,t.title AS track_title
            FROM library_audit_findings f LEFT JOIN artists a ON a.id=f.artist_id LEFT JOIN releases r ON r.id=f.release_id LEFT JOIN tracks t ON t.id=f.track_id");
        filter(&mut q);
        q.push(" ORDER BY CASE f.severity WHEN 'error' THEN 1 WHEN 'warning' THEN 2 WHEN 'info' THEN 3 ELSE 4 END,f.relative_path,f.id LIMIT ").push_bind(limit).push(" OFFSET ").push_bind(offset);
        let rows = q.build().fetch_all(&mut *tx).await?;
        (rows.into_iter().map(finding).collect::<Result<_>>()?, total)
    } else {
        let total = sqlx::query_scalar("SELECT count(*) FROM library_audit_runs")
            .fetch_one(&mut *tx)
            .await?;
        let rows = sqlx::query(
            "SELECT * FROM library_audit_runs ORDER BY started_at DESC,id DESC LIMIT $1 OFFSET $2",
        )
        .bind(limit)
        .bind(offset)
        .fetch_all(&mut *tx)
        .await?;
        (rows.into_iter().map(run).collect::<Result<_>>()?, total)
    };
    tx.commit().await?;
    let count = items.len();
    Ok(id.list(
        (count > 0).then_some(items),
        Meta {
            count,
            total: total as usize,
            limit: limit as usize,
            offset: offset as usize,
        },
    ))
}

pub(in crate::auth) fn suggested(code: &str, proof: &Value) -> Option<&'static str> {
    match code {
        "PATH_MISMATCH" => Some("MOVE_CANONICAL"),
        "TAG_MISMATCH" => Some("RESTORE_TAGS"),
        "LEGACY_DUPLICATE" => Some("QUARANTINE_FILE"),
        "FILE_UNTRACKED"
            if matches!(
                proof["level"].as_str(),
                Some("EXACT_CONTENT" | "EXACT_CATALOG_ID")
            ) =>
        {
            Some("ADOPT_FILE")
        }
        _ => None,
    }
}
