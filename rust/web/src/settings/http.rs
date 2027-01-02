//! Requests that keep the stable error code and status, which `crate::api` reduces to a message.
//! The settings screens translate by code and never by the server's English text.
use gloo_net::http::{Method, RequestBuilder};
use serde_json::Value;
use wasm_bindgen::JsCast;

#[derive(Clone, PartialEq, Debug, Default)]
pub struct ApiError {
    pub code: String,
    pub status: u16,
    pub message: String,
    pub request_id: String,
}

impl ApiError {
    fn transport(message: &str) -> Self {
        Self {
            code: "INTERNAL_ERROR".into(),
            message: message.into(),
            ..Default::default()
        }
    }
}

pub enum Body<'a> {
    None,
    Json(&'a Value),
    Form(&'a web_sys::FormData),
}

fn csrf() -> Option<String> {
    let document = web_sys::window()?
        .document()?
        .dyn_into::<web_sys::HtmlDocument>()
        .ok()?;
    let cookies = document.cookie().ok()?;
    let raw = cookies
        .split(';')
        .find_map(|part| part.trim().strip_prefix("ytmdl_csrf="))?;
    js_sys::decode_uri_component(raw).ok().map(String::from)
}

/// Returns the whole `{data, meta}` answer; `Null` for an answer without a body.
pub async fn send(
    method: Method,
    path: &str,
    body: Body<'_>,
    signal: Option<&web_sys::AbortSignal>,
) -> Result<Value, ApiError> {
    let reading = method == Method::GET;
    let mut retried = false;
    loop {
        let mut builder = RequestBuilder::new(&format!("/api/v1{path}"))
            .method(method.clone())
            .header("Accept", "application/json")
            .cache(web_sys::RequestCache::NoStore)
            .abort_signal(signal);
        if !reading && let Some(token) = csrf() {
            builder = builder.header("X-CSRF-Token", &token);
        }
        let request = match &body {
            Body::None => builder.build(),
            Body::Json(value) => builder.json(value),
            Body::Form(form) => builder.body((*form).clone()),
        }
        .map_err(|_| ApiError::transport("Die Anfrage konnte nicht erstellt werden."))?;
        let response = request
            .send()
            .await
            .map_err(|_| ApiError::transport("Das Backend ist nicht erreichbar."))?;
        let payload = response
            .text()
            .await
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .unwrap_or(Value::Null);
        if response.ok() {
            return Ok(payload);
        }
        let status = response.status();
        let detail = &payload["error"];
        let text = |key: &str| detail[key].as_str().unwrap_or_default().to_owned();
        let mut error = ApiError {
            code: text("code"),
            status,
            message: text("message"),
            request_id: text("request_id"),
        };
        if error.code.is_empty() {
            error.code = "INTERNAL_ERROR".into();
        }
        if error.message.is_empty() {
            error.message = format!("Die Anfrage ist mit HTTP {status} fehlgeschlagen.");
        }
        // Two tabs can swap the CSRF cookie under a request; it has settled by now.
        if !reading && !retried && status == 403 && error.code == "CSRF_INVALID" {
            retried = true;
            continue;
        }
        if status == 401
            && let Some(window) = web_sys::window()
            && let Ok(event) = web_sys::Event::new("signed-out")
        {
            let _ = window.dispatch_event(&event);
        }
        return Err(error);
    }
}

/// Like `send`, but returns only `data` and insists on it for reads.
pub async fn call(method: Method, path: &str, body: Option<Value>) -> Result<Value, ApiError> {
    let body = body.as_ref().map_or(Body::None, Body::Json);
    Ok(send(method, path, body, None).await?["data"].take())
}
