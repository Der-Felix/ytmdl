use super::*;
use std::collections::HashMap;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Payload {
    format: String,
    version: i32,
    #[serde(rename = "exported_at")]
    _timestamp: Option<DateTime<Utc>>,
    #[serde(default)]
    subscriptions: Vec<Entry>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Entry {
    provider: String,
    artist_source_id: String,
    artist_name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    artist_image_url: String,
    enabled: bool,
    auto_download: bool,
    release_filter: Filter,
    download_priority: String,
    include_appearances: Option<bool>,
}
fn appearance_text(val: Option<bool>) -> &'static str {
    match val {
        None => "setting",
        Some(false) => "false",
        Some(true) => "true",
    }
}
impl Entry {
    fn normalize(&mut self) {
        for s in [
            &mut self.provider,
            &mut self.artist_source_id,
            &mut self.artist_name,
            &mut self.artist_image_url,
        ] {
            *s = s.trim().to_owned();
        }
        if self.artist_name.is_empty() {
            self.artist_name = "Unknown Artist".into();
        }
        if self.release_filter == Filter::default() {
            self.release_filter = Filter::primary();
        }
        self.download_priority = match self.download_priority.as_str() {
            "urgent" | "very_high" => "very_high",
            "high" => "high",
            "normal" => "normal",
            _ => "low",
        }
        .into();
    }
    fn changes(&self, row: &PgRow) -> Result<Vec<String>> {
        let mut changes = vec![];
        for (field, new) in [
            ("enabled", self.enabled),
            ("auto_download", self.auto_download),
        ] {
            let old: bool = row.try_get(field)?;
            if old != new {
                changes.push(format!("{field}: {old} -> {new}"));
            }
        }
        let old = match row.try_get::<i32, _>("download_priority")? {
            0 => "low",
            2 => "high",
            3 => "very_high",
            _ => "normal",
        };
        if old != self.download_priority {
            changes.push(format!("priority: {old} -> {}", self.download_priority));
        }
        let filter = serde_json::from_str::<Filter>(row.try_get("filter_text")?)
            .unwrap_or_else(|_| Filter::primary());
        if filter != self.release_filter {
            changes.push("release_filter modified".into());
        }
        let old: Option<bool> = row.try_get("include_appearances")?;
        if old != self.include_appearances {
            changes.push(format!(
                "include_appearances: {} -> {}",
                appearance_text(old),
                appearance_text(self.include_appearances)
            ));
        }
        let old: &str = row.try_get("artist_name")?;
        if self.artist_name != "Unknown Artist" && old != self.artist_name {
            changes.push(format!("name: {old} -> {}", self.artist_name));
        }
        Ok(changes)
    }
}
pub(super) async fn import(
    db: &PgPool,
    payload: Payload,
    names: HashSet<String>,
    apply: bool,
    id: &RequestId,
) -> Result<Response> {
    let total = payload.subscriptions.len();
    if payload.format != "ytmdl-subscriptions" || payload.version != 1 || total > 5000 {
        return Err(AppError::new(
            Code::InvalidRequest,
            "Invalid subscription file.",
        ));
    }
    let mut tx = db.begin().await?;
    if apply {
        sqlx::query("LOCK TABLE artist_subscriptions IN SHARE ROW EXCLUSIVE MODE")
            .execute(&mut *tx)
            .await?;
    }
    let rows=sqlx::query("SELECT id,provider,artist_source_id,artist_name,enabled,auto_download,release_filter::text AS filter_text,download_priority,include_appearances FROM artist_subscriptions").fetch_all(&mut *tx).await?;
    let mut existing = HashMap::new();
    for row in &rows {
        existing.insert(
            (
                row.try_get::<&str, _>("provider")?.to_lowercase(),
                row.try_get::<&str, _>("artist_source_id")?
                    .trim()
                    .to_owned(),
            ),
            row,
        );
    }
    let mut seen = HashMap::new();
    let (mut new, mut updated, mut unchanged, mut invalid, mut duplicates) = (0, 0, 0, 0, 0);
    let mut items = Vec::with_capacity(total);
    let mut errors = vec![];
    for (index, mut entry) in payload.subscriptions.into_iter().enumerate() {
        entry.normalize();
        let key = (
            entry.provider.to_lowercase(),
            entry.artist_source_id.clone(),
        );
        let mut item = json!(entry);
        item["index"] = json!(index);
        let error = if entry.provider.is_empty() || entry.artist_source_id.is_empty() {
            invalid += 1;
            Some((
                "invalid",
                "Provider and artist source ID are required.".to_string(),
            ))
        } else if !names.contains(&entry.provider) {
            invalid += 1;
            Some((
                "invalid",
                format!(
                    "Invalid provider {0:?}: Unknown metadata provider {0:?}.",
                    entry.provider
                ),
            ))
        } else if let Some(first) = seen.get(&key) {
            duplicates += 1;
            Some((
                "duplicate",
                format!("Duplicate of subscription #{first} in this import file."),
            ))
        } else {
            None
        };
        if let Some((status, error)) = error {
            item["status"] = json!(status);
            item["error"] = json!(error);
            let mut err = json!({"index":index,"error":error,"artist_name":entry.artist_name});
            for k in ["provider", "artist_source_id"] {
                if item[k] != "" {
                    err[k] = item[k].clone();
                }
            }
            errors.push(err);
        } else {
            seen.insert(key.clone(), index + 1);
            if let Some(row) = existing.get(&key) {
                let changes = entry.changes(row)?;
                item["existing_id"] = json!(row.try_get::<&str, _>("id")?);
                if changes.is_empty() {
                    unchanged += 1;
                    item["status"] = json!("unchanged");
                } else {
                    updated += 1;
                    item["status"] = json!("would_update");
                    item["changes"] = json!(changes);
                }
            } else {
                new += 1;
                item["status"] = json!("new");
                if apply {
                    item["id"] = json!(uuid::Uuid::new_v4().simple().to_string());
                }
            }
        }
        items.push(item);
    }
    if !apply {
        tx.commit().await?;
        return Ok(id.ok(json!({"total":total,"new":new,"existing":updated+unchanged,"would_update":updated,"unchanged":unchanged,"invalid":invalid,"duplicates":duplicates,"items":items})));
    }
    if new + updated > 0 {
        let n: i64 = sqlx::query_scalar(include_str!("apply.sql"))
            .bind(serde_json::to_string(&items).map_err(|_| internal())?)
            .fetch_one(&mut *tx)
            .await?;
        if n != i64::from(new + updated) {
            return Err(internal());
        }
    }
    tx.commit().await?;
    let mut result =
        json!({"created":new,"updated":updated,"unchanged":unchanged,"failed":errors.len()});
    if !errors.is_empty() {
        result["errors"] = json!(errors);
    }
    Ok(id.ok(result))
}
