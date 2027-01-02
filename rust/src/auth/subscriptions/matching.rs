use super::super::{Auth, Result, decode, deezer, internal, runtime};
use axum::{body::Body, http::HeaderMap, response::Response};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::{HashMap, HashSet},
    net::IpAddr,
};
use ytmdl_server::{
    apperr::{AppError, Code},
    response::RequestId,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    #[serde(default)]
    provider: String,
    names: Vec<String>,
}
#[derive(Deserialize)]
struct Providers {
    metadata_names: Vec<String>,
}

fn key(name: &str) -> String {
    let clean = ytmdl_server::matcher::artist(&name.replace(['&', '+'], " and "));
    if clean.is_empty() {
        name.trim().to_lowercase()
    } else {
        clean
    }
}

fn rank(artists: Vec<Value>, wanted: &str, provider: &str) -> Vec<Value> {
    let mut ids = HashSet::new();
    let mut candidates = Vec::new();
    for artist in artists {
        if artist["provider"]
            .as_str()
            .is_some_and(|p| !p.is_empty() && p != provider)
        {
            continue;
        }
        let Some(source) = ["source_id", "id"]
            .iter()
            .filter_map(|k| artist[*k].as_str().map(str::trim))
            .find(|v| !v.is_empty())
        else {
            continue;
        };
        if !ids.insert(source.to_owned()) {
            continue;
        }
        let name = artist["name"].as_str().unwrap_or_default();
        let mut row =
            json!({"name":name,"source_id":source,"exact":!wanted.is_empty()&&key(name)==wanted});
        for field in ["image_url", "source_url", "fans"] {
            if !artist[field].is_null() {
                row[field] = artist[field].clone()
            }
        }
        candidates.push(row)
    }
    candidates.sort_by_key(|v| {
        let exact = v["exact"] == true;
        (
            !exact,
            std::cmp::Reverse(if exact {
                v["fans"].as_u64().unwrap_or_default()
            } else {
                0
            }),
        )
    });
    candidates.truncate(5);
    candidates
}
fn status(rows: &[Value]) -> &'static str {
    let Some(first) = rows.first() else {
        return "not_found";
    };
    let fans = first["fans"].as_u64().unwrap_or_default();
    if first["exact"] != true
        || rows.get(1).is_some_and(|next| {
            next["exact"] == true
                && (fans == 0 || fans < next["fans"].as_u64().unwrap_or_default().saturating_mul(5))
        })
    {
        "ambiguous"
    } else if first["subscription_id"].is_string() {
        "subscribed"
    } else {
        "matched"
    }
}

pub(in crate::auth) async fn handle(
    auth: &Auth,
    ip: IpAddr,
    raw: &str,
    headers: &HeaderMap,
    body: Body,
    id: &RequestId,
) -> Result<Response> {
    let input: Input = decode(headers, body).await?;
    let names: Vec<_> = input
        .names
        .iter()
        .map(|n| n.trim())
        .filter(|n| !n.is_empty())
        .collect();
    if !(1..=50).contains(&names.len()) {
        return Err(AppError::new(
            Code::InvalidRequest,
            "Bitte 1 bis 50 Namen angeben.",
        ));
    }
    let proxy = auth.scheduler.as_ref().ok_or_else(internal)?;
    let providers: Providers = runtime::snapshot(
        proxy,
        ip,
        raw,
        "/api/v1/subscriptions/runtime/snapshot",
        None,
    )
    .await?;
    let provider = providers
        .metadata_names
        .iter()
        .find(|p| input.provider.is_empty() || **p == input.provider)
        .ok_or_else(|| AppError::new(Code::ProviderNotFound, "Unbekannter Anbieter."))?;
    let mut seen = HashSet::new();
    let mut matches = Vec::new();
    let mut ids = Vec::new();
    for name in &names {
        let wanted = key(name);
        if !seen.insert(wanted.clone()) {
            continue;
        }
        let found = if provider == "deezer"
            && let Some(client) = auth.deezer.as_ref()
        {
            deezer::search(client, name).await
        } else {
            if matches!(proxy, runtime::Backend::Local(_)) {
                super::super::providers::worker::search(auth, provider, name).await
            } else {
                runtime::artists(proxy, ip, raw, provider, name).await
            }
        };
        match found{
            Ok(rows)=>{
                let candidates=rank(rows,&wanted,provider);
                ids.extend(candidates.iter().filter_map(|v|v["source_id"].as_str().map(str::to_owned)));
                matches.push(json!({"name":name,"selected":if candidates.is_empty(){-1}else{0},"candidates":candidates}));
            }
            Err(err) if err.code==Code::Unauthenticated=>return Err(err),
            Err(_)=>matches.push(json!({"name":name,"status":"failed","candidates":[],"selected":-1,"error":"Künstlersuche fehlgeschlagen."})),
        }
    }
    let subscriptions:HashMap<_,_>=sqlx::query_as::<_,(String,String)>("SELECT artist_source_id,id FROM artist_subscriptions WHERE provider=$1 AND artist_source_id=ANY($2)")
        .bind(provider).bind(ids).fetch_all(&auth.db).await?.into_iter().collect();
    for result in &mut matches {
        if result["status"] == "failed" {
            continue;
        }
        let rows = result["candidates"].as_array_mut().ok_or_else(internal)?;
        for row in rows.iter_mut() {
            if let Some(sub) = row["source_id"].as_str().and_then(|s| subscriptions.get(s)) {
                row["subscription_id"] = json!(sub)
            }
        }
        result["status"] = json!(status(rows))
    }
    Ok(id.ok(json!({"provider":provider,"matches":matches,"duplicates":names.len()-seen.len()})))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ambiguous_until_fivefold_lead() {
        let mut hits = rank(
            vec![
                json!({"id":"3","name":"wrong","fans":200}),
                json!({"id":"1","name":"The Démo & A","fans":49}),
                json!({"id":"2","name":"Demo + A","fans":10}),
            ],
            &key("demo and a"),
            "deezer",
        );
        assert_eq!(hits[0]["source_id"], "1");
        assert_eq!(status(&hits), "ambiguous");
        hits[0]["fans"] = json!(50);
        assert_eq!(status(&hits), "matched");
        hits[0]["subscription_id"] = json!("existing");
        assert_eq!(status(&hits), "subscribed");
    }
}
