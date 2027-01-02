use super::{Result, internal};
use serde_json::{Value, json};
use std::collections::HashMap;
use ytmdl_server::apperr::Code;
pub(crate) struct Local {
    pub max_waiting: i64,
    pub skip_existing: bool,
    pub db: sqlx::PgPool,
    pub root: Option<std::sync::Arc<cap_std::fs::Dir>>,
    pub metadata: Vec<String>,
    pub dispatcher: std::sync::OnceLock<std::sync::Weak<crate::dispatch::Dispatcher>>,
}
impl Local {
    pub(super) async fn snapshot(&self, endpoint: &str) -> Result<Value> {
        if let Some(worker) = self.dispatcher.get().and_then(std::sync::Weak::upgrade) {
            match endpoint {
                "/api/v1/jobs/runtime/admission" => return Ok(worker.admission()),
                "/api/v1/jobs/runtime/snapshot" => return Ok(worker.snapshot().await),
                _ => {}
            }
        }
        let settings:HashMap<String,String>=sqlx::query_as("SELECT key,value FROM settings WHERE key LIKE 'subscriptions.%' OR key='queue.paused' OR key LIKE 'downloads.%'").fetch_all(&self.db).await?.into_iter().collect();
        let get = |key: &str| settings.get(key).map(|s| s.trim()).unwrap_or_default();
        let flag = |key: &str, default: bool| match get(key).to_ascii_lowercase().as_str() {
            "true" | "1" | "t" => true,
            "false" | "0" | "f" => false,
            _ => default,
        };
        Ok(match endpoint {
            "/api/v1/library/runtime/scan-health" => {
                json!({"scanned":false,"healthy":0,"issues":0})
            }
            "/api/v1/subscriptions/runtime/snapshot" => {
                let filter = serde_json::from_str::<super::super::subscriptions::Filter>(get(
                    "subscriptions.default_release_filter",
                ))
                .unwrap_or_else(|_| super::super::subscriptions::Filter::primary());
                let priority = match get("subscriptions.default_priority") {
                    v @ ("normal" | "high" | "very_high") => v,
                    _ => "low",
                };
                json!({"active":[],"metadata_names":self.metadata,"include_appearances":flag("subscriptions.include_appearances",true),
            "defaults":{"auto_download":flag("subscriptions.default_auto_download",false),"download_priority":priority,"release_filter":filter}})
            }
            "/api/v1/jobs/runtime/snapshot" => {
                let healthy = if let Some(root) = &self.root {
                    super::super::storage::check(root.clone()).await.is_ok()
                } else {
                    false
                };
                let codes = [
                    Code::SessionBotChallenge,
                    Code::SessionAuthFailed,
                    Code::SessionRateLimited,
                    Code::SessionUnavailable,
                    Code::ProviderRateLimited,
                    Code::ToolExtractionBroken,
                ]
                .map(Code::as_str);
                let current:Vec<String>=sqlx::query_scalar("SELECT jsonb_build_object('job_id',j.id,'item_id',i.id,'status',i.status,'title',i.track_json->>'title','artist',i.track_json->'artists'->>0)::text FROM job_items i JOIN jobs j ON i.job_id=j.id WHERE i.status IN ('matching','downloading','tagging','finalizing') AND j.status NOT IN ('completed','cancelled','failed') ORDER BY i.updated_at DESC LIMIT 16").fetch_all(&self.db).await?;
                let current = current
                    .iter()
                    .map(|row| serde_json::from_str::<Value>(row))
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(|_| internal())?;
                json!({"current":current,"storage_healthy":healthy,"paused":flag("queue.paused",false),"provider_pauses":[],"pause_text":"","blocked_codes":codes})
            }
            "/api/v1/jobs/runtime/admission" => {
                json!({"accepting":false,"max_waiting":get("downloads.max_waiting_jobs_per_user").parse::<i64>().unwrap_or(self.max_waiting),"skip_existing":flag("downloads.skip_existing",self.skip_existing),"metadata":self.metadata,"media":[]})
            }
            _ => return Err(internal()),
        })
    }
}
