use axum::{body::to_bytes, response::Response};
use serde_json::{Value, json};
use std::{io, time::Duration};
use ytmdl_server::{
    apperr::{AppError, Code, Scope},
    artistidentity::{Candidate, Evidence, choose_winner},
    response::{Meta, RequestId, WindowMeta},
};

async fn payload(res: Response) -> Value {
    serde_json::from_slice(&to_bytes(res.into_body(), 4096).await.unwrap()).unwrap()
}

#[test]
fn same_name_is_not_identity() {
    let a = Candidate {
        id: "a".into(),
        name: "Same".into(),
        provider: "alpha".into(),
        source_id: "123".into(),
        has_subscription: true,
        ..Default::default()
    };
    let mut b = Candidate {
        id: "b".into(),
        source_id: "456".into(),
        ..a.clone()
    };
    assert_eq!(a.classify(&b), Evidence::Ambiguous);
    b.source_id = a.source_id.clone();
    assert_eq!(a.classify(&b), Evidence::ExactSource);
    b.provider = "beta".into();
    assert_eq!(a.classify(&b), Evidence::Ambiguous);
}

#[test]
fn winner_preserves_order_and_first_tie() {
    let a = Candidate {
        id: "a".into(),
        source_id: "123".into(),
        ..Default::default()
    };
    let b = Candidate {
        id: "b".into(),
        has_subscription: true,
        ..a.clone()
    };
    let rows = [a.clone(), b.clone(), b.clone(), a.clone()];
    let (winner, rest) = choose_winner(&rows).unwrap();
    assert!(std::ptr::eq(winner, &rows[1]));
    assert_eq!(rest, [&a, &b, &a]);
    assert!(choose_winner(&rows[..1]).is_none());
    assert!(choose_winner(&[]).is_none());
}

#[test]
fn rank_uses_oldest_then_stable_id() {
    let a = Candidate {
        id: "a".into(),
        created_unix_nanos: 10,
        ..Default::default()
    };
    let mut b = Candidate {
        id: "b".into(),
        created_unix_nanos: 9,
        ..a.clone()
    };
    assert!(b.is_better_than(&a));
    b.created_unix_nanos = 10;
    assert!(a.is_better_than(&b));
    b.track_count = 1;
    assert!(b.is_better_than(&a));
}

#[test]
fn access_failures_remain_item_scoped() {
    for c in [
        Code::MediaAgeRestricted,
        Code::MediaPremiumRequired,
        Code::MediaUnavailable,
    ] {
        assert_eq!(c.scope(), Scope::Candidate);
        assert!(c.allows_candidate_fallback());
        assert!(!c.stops_candidate_fanout());
    }
    assert!(!Code::SessionUnavailable.consumes_job_retry());
    assert!(!Code::StorageLowSpace.consumes_job_retry());
}

#[tokio::test]
async fn private_causes_and_delays_stay_private() {
    let delay = Duration::from_secs(30);
    let err = AppError::new(Code::SessionUnavailable, "wait")
        .with_cause(AppError::new(Code::SessionRateLimited, "private").with_retry_after(delay));
    assert_eq!(err.retry_after(), Some(delay));
    let id = RequestId::generate();
    let response = id.error(&err);
    assert_eq!(response.status(), 503);
    assert_eq!(
        payload(response).await,
        json!({"error":{"code":"SESSION_UNAVAILABLE","message":"wait","request_id":id.as_str()}})
    );
    let unexpected = io::Error::other("sensitive");
    assert_eq!(
        payload(id.error(&unexpected)).await["error"]["message"],
        "An unexpected internal error occurred."
    );
}

#[tokio::test]
async fn list_and_cursor_metadata_have_distinct_shapes() {
    let id = RequestId::generate();
    let res = id.list(
        ["a"],
        Meta {
            count: 1,
            total: 8,
            limit: 10,
            offset: 0,
        },
    );
    assert_eq!(
        payload(res).await,
        json!({"data":["a"],"meta":{"count":1,"total":8,"limit":10}})
    );
    let res = id.window(
        [1],
        WindowMeta {
            count: 1,
            limit: 10,
            has_more: false,
            next: "",
        },
    );
    assert_eq!(
        payload(res).await,
        json!({"data":[1],"meta":{"count":1,"limit":10,"has_more":false}})
    );
    assert_eq!(id.no_content().status(), 204);
    assert_eq!(id.created("ok").status(), 201);
    assert_eq!(id.method_not_allowed().status(), 405);
    assert_eq!(id.not_found().status(), 400); // Go uses INVALID_REQUEST for unknown paths.
}
