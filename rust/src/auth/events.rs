//! One connection to the Go event producer per authenticated session.
//! Slow consumers reconnect instead of holding the producer or growing a queue.
use super::{Auth, Result, cookies, internal, store::Session, unauthorized};
use axum::{
    body::{Body, Bytes},
    http::{Request, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use http_body_util::BodyExt;
use sqlx::PgPool;
use std::{collections::HashMap, convert::Infallible, net::IpAddr, sync::Mutex, time::Duration};
use tokio::sync::{broadcast, watch};
use ytmdl_server::response::RequestId;

#[derive(Clone)]
struct Message {
    job: String,
    frame: Bytes,
}
#[derive(Default)]
pub struct Hub {
    sessions: Mutex<HashMap<String, broadcast::WeakSender<Message>>>,
    stop: watch::Sender<bool>,
}
impl Hub {
    pub(super) fn scan(&self, key: &str, start: bool) {
        let (name, status, label) = if start {
            (
                "library_scan_started",
                "running",
                "Library reconciliation scan started",
            )
        } else {
            (
                "library_scan_completed",
                "completed",
                "Library reconciliation scan completed",
            )
        };
        self.publish(key, name, status, label)
    }
    pub(super) fn stopped(&self) -> watch::Receiver<bool> {
        self.stop.subscribe()
    }
    pub(super) fn publish(&self, key: &str, name: &str, status: &str, label: &str) {
        let data = serde_json::json!({"type":name,"job_id":key,"status":status,"label":label});
        self.broadcast(key, name, data)
    }
    pub(in crate::auth) fn subscription(
        &self,
        key: &str,
        event: &str,
        label: &str,
        current: usize,
        total: usize,
    ) {
        let name = format!("subscription.sync.{event}");
        let data = serde_json::json!({"type":name,"subscription_id":key,"label":label,"current":current,"total":total});
        self.broadcast("", &name, data);
    }
    pub(super) fn broadcast(&self, key: &str, name: &str, data: serde_json::Value) {
        let msg = Message {
            job: key.into(),
            frame: Bytes::from(format!("event: {name}\ndata: {data}\n\n")),
        };
        if let Ok(map) = self.sessions.lock() {
            for channel in map.values().filter_map(|w| w.upgrade()) {
                let _ = channel.send(msg.clone());
            }
        }
    }
    pub fn close(&self) {
        self.stop.send_replace(true);
    }
    fn existing(&self, sid: &str) -> Result<Option<broadcast::Receiver<Message>>> {
        let mut map = self.sessions.lock().map_err(|_| internal())?;
        map.retain(|_, weak| weak.strong_count() > 0);
        Ok(map
            .get(sid)
            .and_then(|w| w.upgrade())
            .filter(|s| s.receiver_count() > 0)
            .map(|s| s.subscribe()))
    }
    pub(super) async fn open(
        &self,
        auth: &Auth,
        ip: IpAddr,
        s: &Session,
        raw: &str,
        uri: &Uri,
        id: &RequestId,
    ) -> Result<Response> {
        if *self.stop.borrow() {
            return Err(internal());
        }
        let mut rx = if let Some(rx) = self.existing(&s.id)? {
            rx
        } else {
            let proxy = auth.scheduler.as_ref().ok_or_else(internal)?;
            let source = if matches!(proxy, super::runtime::Backend::Local(_)) {
                None
            } else {
                let req = Request::builder()
                    .uri("/api/v1/events")
                    .header(header::COOKIE, format!("{}={raw}", cookies::SESSION))
                    .body(Body::empty())
                    .map_err(|_| internal())?;
                let response = tokio::time::timeout(
                    Duration::from_secs(5),
                    proxy.forward((ip, 0).into(), req),
                )
                .await
                .map_err(|_| internal())?;
                if response.status() == StatusCode::UNAUTHORIZED {
                    return Err(unauthorized());
                }
                if response.status() != StatusCode::OK
                    || !response
                        .headers()
                        .get(header::CONTENT_TYPE)
                        .is_some_and(|s| s.as_bytes().starts_with(b"text/event-stream"))
                {
                    return Err(internal());
                }
                let mut source = Frames::new(response.into_body());
                let first = tokio::time::timeout(Duration::from_secs(5), source.next())
                    .await
                    .map_err(|_| internal())?;
                if first.as_deref() != Some(b"retry: 3000\n\n") {
                    return Err(internal());
                }
                Some(source)
            };
            let mut sessions = self.sessions.lock().map_err(|_| internal())?;
            if let Some(tx) = sessions
                .get(&s.id)
                .and_then(|w| w.upgrade())
                .filter(|tx| tx.receiver_count() > 0)
            {
                tx.subscribe()
            } else {
                let (tx, rx) = broadcast::channel(128);
                sessions.insert(s.id.clone(), tx.downgrade());
                tokio::spawn(relay(
                    source,
                    tx,
                    auth.db.clone(),
                    s.id.clone(),
                    self.stop.subscribe(),
                ));
                rx
            }
        };
        let filter = url::form_urlencoded::parse(uri.query().unwrap_or_default().as_bytes())
            .find(|(k, _)| k == "job_id")
            .map(|(_, v)| v.trim().to_owned())
            .unwrap_or_default();
        let body = Body::from_stream(async_stream::stream! {
            yield Ok::<_,Infallible>(Bytes::from_static(b"retry: 3000\n\n"));
            let mut keep_alive=tokio::time::interval(Duration::from_secs(20));
            keep_alive.tick().await;
            loop{
                tokio::select!{
                    _=keep_alive.tick()=>yield Ok(Bytes::from_static(b": keep-alive\n\n")),
                    msg=rx.recv()=>match msg{
                        Ok(msg) if filter.is_empty()||msg.job==filter=>yield Ok(msg.frame),
                        Ok(_)=>continue,
                        Err(_)=>break,
                    }
                }
            }
        });
        Ok((
            [
                (header::CONTENT_TYPE, "text/event-stream"),
                (header::CACHE_CONTROL, "no-cache"),
                (header::HeaderName::from_static("x-accel-buffering"), "no"),
                (header::HeaderName::from_static("x-request-id"), id.as_str()),
            ],
            body,
        )
            .into_response())
    }
}
struct Frames {
    body: Body,
    pending: Vec<u8>,
}
impl Frames {
    fn new(body: Body) -> Self {
        Self {
            body,
            pending: vec![],
        }
    }
    async fn next(&mut self) -> Option<Bytes> {
        loop {
            if let Some(i) = self.pending.windows(2).position(|w| w == b"\n\n") {
                return Some(Bytes::from(self.pending.drain(..i + 2).collect::<Vec<_>>()));
            }
            let bytes = self.body.frame().await?.ok()?.into_data().ok()?;
            if self.pending.len() + bytes.len() > 256 * 1024 {
                return None;
            }
            self.pending.extend_from_slice(&bytes);
        }
    }
}
async fn relay(
    mut source: Option<Frames>,
    tx: broadcast::Sender<Message>,
    db: PgPool,
    sid: String,
    mut stop: watch::Receiver<bool>,
) {
    let mut last_frame = tokio::time::Instant::now();
    let mut verify = tokio::time::interval(Duration::from_secs(30));
    verify.tick().await;
    while !*stop.borrow() {
        tokio::select! {
            _=stop.changed()=>break,
            _=tx.closed()=>break,
            _=tokio::time::sleep_until(last_frame+Duration::from_secs(60)),if source.is_some()=>break,
            _=verify.tick()=>{
                let valid=sqlx::query_scalar::<_,bool>("SELECT EXISTS(SELECT 1 FROM sessions s JOIN users u ON u.id=s.user_id
                    WHERE s.id=$1 AND u.enabled AND s.expires_at>=now() AND s.last_seen_at>=now()-interval '168 hours')")
                    .bind(&sid).fetch_one(&db).await;
                if !matches!(valid,Ok(true)){break;}
            }
            frame=async{match &mut source{Some(frames)=>frames.next().await,None=>std::future::pending().await}}=>{
                let Some(frame)=frame else{break;};
                last_frame=tokio::time::Instant::now();
                if frame.starts_with(b":"){continue;}
                let Some(raw)=frame.split(|b|*b==b'\n').find_map(|line|line.strip_prefix(b"data: "))else{continue;};
                let Ok(data)=serde_json::from_slice::<serde_json::Value>(raw) else{break;};
                let job=data["job_id"].as_str().unwrap_or_default().to_owned();
                if tx.send(Message{job,frame}).is_err(){break;}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn split_and_combined_chunks() {
        let mut frames = Frames::new(Body::from_stream(async_stream::stream! {
            yield Ok::<_,Infallible>(Bytes::from_static(b"event: update\nda"));
            yield Ok(Bytes::from_static(b"ta: {}\n\n: keep-alive\n\nunfinished"));
        }));
        assert_eq!(frames.next().await.unwrap(), "event: update\ndata: {}\n\n");
        assert_eq!(frames.next().await.unwrap(), ": keep-alive\n\n");
        assert!(frames.next().await.is_none());
        let mut oversized = Frames::new(Body::from(vec![b'x'; 256 * 1024 + 1]));
        assert!(oversized.next().await.is_none());
    }
}
