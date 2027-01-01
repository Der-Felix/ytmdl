//! JSON responses for native routes. Only public messages cross the HTTP boundary.
use crate::apperr::{AppError, Code};
use axum::{
    http::{HeaderValue, StatusCode},
    response::{IntoResponse, Response},
};
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct Meta {
    pub count: usize,
    pub total: usize,
    #[serde(skip_serializing_if = "zero")]
    pub limit: usize,
    #[serde(skip_serializing_if = "zero")]
    pub offset: usize,
}
fn zero(n: &usize) -> bool {
    *n == 0
}

#[derive(Debug, Serialize)]
pub struct WindowMeta<'a> {
    pub count: usize,
    pub limit: usize,
    pub has_more: bool,
    #[serde(skip_serializing_if = "str::is_empty")]
    pub next: &'a str,
}

#[derive(Serialize)]
struct Envelope<T, M> {
    data: T,
    #[serde(skip_serializing_if = "Option::is_none")]
    meta: Option<M>,
}
#[derive(Serialize)]
struct Failure<'a> {
    error: Detail<'a>,
}
#[derive(Serialize)]
struct Detail<'a> {
    code: &'a str,
    message: &'a str,
    #[serde(skip_serializing_if = "str::is_empty")]
    request_id: &'a str,
}

pub struct RequestId(String);

impl RequestId {
    pub fn generate() -> Self {
        Self(uuid::Uuid::new_v4().simple().to_string()[..16].to_owned())
    }
    pub fn parse(id: &str) -> Option<Self> {
        (!id.is_empty() && id.bytes().all(|c| c.is_ascii_hexdigit())).then(|| Self(id.to_owned()))
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn json(&self, status: StatusCode, payload: impl Serialize) -> Response {
        let (status, mut body) = match serde_json::to_vec(&payload) {
            Ok(bytes) => (status, bytes),
            Err(_) => return self.fail(Code::Internal, "An unexpected internal error occurred."),
        };
        body.push(b'\n');
        (
            status,
            [
                ("content-type", "application/json; charset=utf-8"),
                ("x-content-type-options", "nosniff"),
                ("x-request-id", self.as_str()),
            ],
            body,
        )
            .into_response()
    }

    pub fn data(&self, status: StatusCode, data: impl Serialize) -> Response {
        self.json(
            status,
            Envelope {
                data,
                meta: None::<()>,
            },
        )
    }
    pub fn ok(&self, data: impl Serialize) -> Response {
        self.data(StatusCode::OK, data)
    }
    pub fn created(&self, data: impl Serialize) -> Response {
        self.data(StatusCode::CREATED, data)
    }
    pub fn no_content(&self) -> Response {
        let mut res = StatusCode::NO_CONTENT.into_response();
        res.headers_mut().insert(
            "x-request-id",
            HeaderValue::from_str(self.as_str()).unwrap(),
        );
        res
    }
    pub fn with_meta(&self, data: impl Serialize, meta: impl Serialize) -> Response {
        self.json(
            StatusCode::OK,
            Envelope {
                data,
                meta: Some(meta),
            },
        )
    }
    pub fn list(&self, data: impl Serialize, meta: Meta) -> Response {
        self.with_meta(data, meta)
    }
    pub fn window(&self, data: impl Serialize, meta: WindowMeta<'_>) -> Response {
        self.with_meta(data, meta)
    }

    pub fn error(&self, err: &(dyn std::error::Error + 'static)) -> Response {
        let (code, message) = AppError::public(err);
        self.fail(code, message)
    }
    pub fn fail(&self, code: Code, message: &str) -> Response {
        self.failure(code.status(), code, message)
    }
    fn failure(&self, status: StatusCode, code: Code, message: &str) -> Response {
        self.json(
            status,
            Failure {
                error: Detail {
                    code: code.as_str(),
                    message,
                    request_id: self.as_str(),
                },
            },
        )
    }
    pub fn not_found(&self) -> Response {
        self.fail(
            Code::InvalidRequest,
            "The requested endpoint does not exist.",
        )
    }
    pub fn method_not_allowed(&self) -> Response {
        self.failure(
            StatusCode::METHOD_NOT_ALLOWED,
            Code::InvalidRequest,
            "The HTTP method is not allowed for this endpoint.",
        )
    }
}
