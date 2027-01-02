use crate::errors::Failure;
use gloo_net::http::{Request, RequestBuilder};
use serde_json::Value;
use wasm_bindgen::JsCast;

pub fn encode(s: &str) -> String {
    js_sys::encode_uri_component(s).into()
}
pub fn navigate(to: &str) {
    if !to.starts_with('/') || to.starts_with("//") || to.contains('\\') {
        return;
    }
    if let Some(window) = web_sys::window()
        && let Ok(history) = window.history()
        && history
            .push_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(to))
            .is_ok()
        && let Ok(event) = web_sys::Event::new("popstate")
    {
        let _ = window.dispatch_event(&event);
    }
}
fn csrf() -> Option<String> {
    let doc = web_sys::window()?
        .document()?
        .dyn_into::<web_sys::HtmlDocument>()
        .ok()?;
    doc.cookie()
        .ok()?
        .split(';')
        .find_map(|s| s.trim().strip_prefix("ytmdl_csrf=").map(String::from))
}
fn builder(method: &str, path: &str) -> Result<RequestBuilder, Failure> {
    if !path.starts_with('/') || path.contains('\\') || path.split('/').any(|s| s == "..") {
        return Err(Failure::new(400, "INVALID_REQUEST"));
    }
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let pairs: Vec<_> = url::form_urlencoded::parse(query.as_bytes()).collect();
    let url = format!("/api/v1{path}");
    let mut req = match method {
        "GET" => Request::get(&url),
        "POST" => Request::post(&url),
        "PATCH" => Request::patch(&url),
        "PUT" => Request::put(&url),
        "DELETE" => Request::delete(&url),
        _ => return Err(Failure::new(405, "INVALID_REQUEST")),
    }
    .query(pairs.iter().map(|(k, v)| (k.as_ref(), v.as_ref())))
    .header("Accept", "application/json");
    if method != "GET"
        && let Some(token) = csrf()
    {
        req = req.header("X-CSRF-Token", &token)
    }
    Ok(req)
}
async fn send(
    method: &str,
    path: &str,
    body: Option<&Value>,
    form: Option<&web_sys::FormData>,
) -> Result<Value, Failure> {
    for retry in [false, true] {
        let req = builder(method, path)?;
        let request = if let Some(form) = form {
            req.body(form.clone())
        } else if let Some(data) = body {
            req.json(data)
        } else {
            req.build()
        }
        .map_err(|_| Failure::new(400, "INVALID_REQUEST"))?;
        let response = request.send().await.map_err(|_| unreachable())?;
        if response.status() == 204 {
            return Ok(Value::Null);
        }
        // A proxy answers its own errors in HTML; then only the status counts.
        let data = response.json::<Value>().await;
        if response.ok() {
            return data.map_err(|_| Failure::new(response.status(), "BAD_ANSWER"));
        }
        let data = data.unwrap_or_default();
        if !retry
            && method != "GET"
            && response.status() == 403
            && data["error"]["code"] == "CSRF_INVALID"
        {
            let _ = Request::get("/api/v1/auth/status").send().await;
            continue;
        }
        if response.status() == 401
            && !path.starts_with("/auth/")
            && let Some(window) = web_sys::window()
            && let Ok(event) = web_sys::Event::new("signed-out")
        {
            let _ = window.dispatch_event(&event);
        }
        return Err(Failure::answer(response.status(), &data));
    }
    Err(Failure::new(403, "CSRF_INVALID"))
}
fn unreachable() -> Failure {
    let online = web_sys::window().is_none_or(|window| window.navigator().on_line());
    Failure::new(0, if online { "UNREACHABLE" } else { "OFFLINE" })
}
/// The session, with the details the full error page needs.
pub async fn session() -> Result<Value, Failure> {
    Ok(send("GET", "/auth/status", None, None).await?["data"].take())
}
pub async fn envelope(path: &str) -> Result<Value, String> {
    Ok(send("GET", path, None, None).await?)
}
pub async fn request(method: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
    let data = send(method, path, body.as_ref(), None).await?["data"].take();
    if matches!(method, "PUT" | "DELETE")
        && let Some(key) = path.strip_prefix("/favorites/")
        && let Ok(id) = js_sys::decode_uri_component(key)
        && let Some(window) = web_sys::window()
    {
        let init = web_sys::CustomEventInit::new();
        init.set_detail(&js_sys::Array::of2(&id, &(method == "PUT").into()));
        if let Ok(event) = web_sys::CustomEvent::new_with_event_init_dict("ytmdl-favorite", &init) {
            let _ = window.dispatch_event(&event);
        }
    }
    Ok(data)
}
pub async fn get(path: &str) -> Result<Value, String> {
    request("GET", path, None).await
}
pub async fn upload(method: &str, path: &str, form: web_sys::FormData) -> Result<Value, String> {
    Ok(send(method, path, None, Some(&form)).await?["data"].take())
}

/// Keep mounted views and the persistent player in sync after a successful write.
pub(crate) fn favorite_updates(
    apply: impl Fn(String, bool) + 'static,
) -> gloo_events::EventListener {
    gloo_events::EventListener::new(&crate::window(), "ytmdl-favorite", move |event| {
        if let Some(event) = event.dyn_ref::<web_sys::CustomEvent>()
            && let Ok(pair) = event.detail().dyn_into::<js_sys::Array>()
            && let (Some(id), Some(on)) = (pair.get(0).as_string(), pair.get(1).as_bool())
        {
            apply(id, on);
        }
    })
}
