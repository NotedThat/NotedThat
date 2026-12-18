//! Integration tests for the `NotedThat` HTTP API using `InMemoryStorage`.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use notedthat_api_http::readiness::{Check, ReadinessReceiver, ReadinessSnapshot, Unready};
use notedthat_api_http::router::build_router;
use notedthat_api_http::state::AppState;
use notedthat_api_http::testing::{InMemoryStorage, ready_receiver, receiver_for};
use notedthat_core::KbSlug;
use tower::util::ServiceExt;

const TOKEN: &str = "test-token-abc";
const KB: &str = "notes";
const KB2: &str = "docs";

fn app() -> axum::Router {
    app_with_max_body_size(16 * 1024 * 1024)
}

fn app_with_max_body_size(max_body_size: u64) -> axum::Router {
    app_with(max_body_size, None, ready_receiver())
}

/// A router whose `/readyz` sees `snapshot` as the backends' latest probe.
fn app_reporting(snapshot: ReadinessSnapshot) -> axum::Router {
    app_with(1024, None, receiver_for(snapshot))
}

fn declared_kbs() -> BTreeMap<String, KbSlug> {
    let mut kbs = BTreeMap::new();
    kbs.insert(KB.to_string(), KbSlug::try_new(KB).unwrap());
    kbs.insert(KB2.to_string(), KbSlug::try_new(KB2).unwrap());
    kbs
}

fn app_with(
    max_body_size: u64,
    events: Option<Arc<dyn notedthat_core::EventPublisher>>,
    readiness: ReadinessReceiver,
) -> axum::Router {
    let storage = Arc::new(InMemoryStorage::with_kbs(declared_kbs().values()));
    app_over(storage, max_body_size, events, readiness)
}

/// A router over `storage`, for a test that seeds it behind the API's back.
fn app_over(
    storage: Arc<dyn notedthat_core::Storage>,
    max_body_size: u64,
    events: Option<Arc<dyn notedthat_core::EventPublisher>>,
    readiness: ReadinessReceiver,
) -> axum::Router {
    let kbs = declared_kbs();
    let state = AppState {
        authenticator: Arc::new(notedthat_core::Authenticator::new(TOKEN)),
        max_body_size,
        max_patchable_size: max_body_size,
        events,
        readiness,
        ..AppState::for_tests(storage, kbs)
    };
    build_router(state)
}

fn auth() -> (&'static str, &'static str) {
    ("authorization", "Bearer test-token-abc")
}

fn authed_request(method: &str, uri: String, body: Body) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(uri)
        .header(auth().0, auth().1)
        .body(body)
        .unwrap()
}

async fn put_text(app: axum::Router, kb: &str, path: &str, body: &str) -> StatusCode {
    app.oneshot(authed_request(
        "PUT",
        format!("/api/v1/knowledgebases/{kb}/{path}"),
        Body::from(body.to_string()),
    ))
    .await
    .unwrap()
    .status()
}

async fn put_with_content_type(
    app: axum::Router,
    kb: &str,
    path: &str,
    content_type: &str,
    body: &str,
) -> StatusCode {
    app.oneshot(
        Request::builder()
            .method("PUT")
            .uri(format!("/api/v1/knowledgebases/{kb}/{path}"))
            .header(auth().0, auth().1)
            .header(header::CONTENT_TYPE, content_type)
            .body(Body::from(body.to_owned()))
            .unwrap(),
    )
    .await
    .unwrap()
    .status()
}

async fn response_json(resp: axum::response::Response) -> serde_json::Value {
    let body = to_bytes(resp.into_body(), 64 * 1024).await.unwrap();
    serde_json::from_slice(&body).unwrap()
}

// ─── Health probes ──────────────────────────────────────────────────────────

#[tokio::test]
async fn healthz_no_auth_required() {
    let resp = app()
        .oneshot(
            Request::builder()
                .uri("/healthz")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let json = response_json(resp).await;
    assert_eq!(json["status"], "ok");
}

/// An event log that reports itself disconnected.
struct DisconnectedEvents;

#[async_trait::async_trait]
impl notedthat_core::EventPublisher for DisconnectedEvents {
    async fn publish(
        &self,
        _event: notedthat_core::ObjectEvent,
    ) -> Result<notedthat_core::EventId, notedthat_core::PublishError> {
        Err(notedthat_core::PublishError::Unavailable {
            message: "disconnected".into(),
        })
    }

    async fn subscribe(
        &self,
        _kb: &KbSlug,
        _after: Option<notedthat_core::EventId>,
    ) -> Result<notedthat_core::EventStream, notedthat_core::SubscribeError> {
        Err(notedthat_core::SubscribeError::Unavailable {
            message: "disconnected".into(),
        })
    }

    fn ready(&self) -> bool {
        false
    }

    fn backend_name(&self) -> &'static str {
        "nats"
    }
}

async fn readyz(app: axum::Router) -> (StatusCode, serde_json::Value) {
    let resp = app
        .oneshot(
            Request::builder()
                .uri("/readyz")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status();
    (status, response_json(resp).await)
}

#[tokio::test]
async fn readyz_is_unavailable_while_the_event_backend_is_disconnected() {
    let (status, json) = readyz(app_with(
        1024,
        Some(Arc::new(DisconnectedEvents)),
        ready_receiver(),
    ))
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(json["status"], "unavailable");
    assert_eq!(
        json["checks"]["events"],
        serde_json::json!({ "backend": "nats", "status": "unavailable", "reason": "disconnected" })
    );
    // The other backends are still reported, and still fine.
    assert_eq!(json["checks"]["storage"]["status"], "ok");
    assert_eq!(json["checks"]["search"]["status"], "ok");
}

#[tokio::test]
async fn readyz_lists_every_check_when_all_are_ok() {
    let (status, json) = readyz(app_reporting(ReadinessSnapshot::ok("fs", "qdrant"))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json,
        serde_json::json!({
            "status": "ok",
            "checks": {
                "storage": { "backend": "fs", "status": "ok" },
                "search": { "backend": "qdrant", "status": "ok" },
            }
        }),
        "no event backend configured, so no events check"
    );
}

#[tokio::test]
async fn readyz_is_unavailable_while_storage_is_unreachable() {
    let (status, json) = readyz(app_reporting(ReadinessSnapshot {
        storage: Check::unready("s3", Unready::Unreachable),
        search: Check::ok("qdrant"),
        conditional_writes: None,
    }))
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(json["status"], "unavailable");
    assert_eq!(
        json["checks"]["storage"],
        serde_json::json!({ "backend": "s3", "status": "unavailable", "reason": "unreachable" })
    );
    assert_eq!(json["checks"]["search"]["status"], "ok");
}

#[tokio::test]
async fn readyz_is_unavailable_while_search_times_out() {
    let (status, json) = readyz(app_reporting(ReadinessSnapshot {
        storage: Check::ok("fs"),
        search: Check::unready("qdrant", Unready::Timeout),
        conditional_writes: None,
    }))
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(json["checks"]["search"]["reason"], "timeout");
    assert_eq!(json["checks"]["storage"]["status"], "ok");
}

#[tokio::test]
async fn readyz_stays_ready_when_a_bucket_is_gone() {
    // The backend answered — it is up, and every other knowledge base keeps
    // serving — so the replica stays in the load balancer; the check says why.
    let (status, json) = readyz(app_reporting(ReadinessSnapshot {
        storage: Check::unready("fs", Unready::NotFound),
        search: Check::ok("qdrant"),
        conditional_writes: None,
    }))
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        json["status"], "degraded",
        "the top-level word mirrors the worst check: {json}"
    );
    assert_eq!(
        json["checks"]["storage"],
        serde_json::json!({ "backend": "fs", "status": "degraded", "reason": "not_found" })
    );
}

#[tokio::test]
async fn readyz_is_degraded_on_a_bucket_that_does_not_enforce_conditional_writes() {
    // Found once at startup and accepted by the operator (D70): every request is still
    // served, so the replica stays ready, but the body says so at the top.
    let (status, json) = readyz(app_reporting(
        ReadinessSnapshot::ok("s3", "qdrant")
            .with_conditional_writes(Check::unready("s3", Unready::PreconditionsNotEnforced)),
    ))
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["status"], "degraded", "{json}");
    assert_eq!(
        json["checks"]["conditional_writes"],
        serde_json::json!({
            "backend": "s3",
            "status": "degraded",
            "reason": "preconditions_not_enforced",
        })
    );
}

#[tokio::test]
async fn readyz_reports_enforced_conditional_writes_as_ok() {
    let (status, json) = readyz(app_reporting(
        ReadinessSnapshot::ok("s3", "qdrant").with_conditional_writes(Check::ok("s3")),
    ))
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(json["status"], "ok");
    assert_eq!(
        json["checks"]["conditional_writes"],
        serde_json::json!({ "backend": "s3", "status": "ok" })
    );
}

#[tokio::test]
async fn readyz_says_nothing_about_a_failure_beyond_its_reason() {
    // The route is unauthenticated: a check carries a fixed reason and never
    // the backend's own message, which could quote an endpoint or a credential.
    let (_, json) = readyz(app_with(
        1024,
        Some(Arc::new(DisconnectedEvents)),
        receiver_for(ReadinessSnapshot {
            storage: Check::unready("s3", Unready::NotFound),
            search: Check::unready("qdrant", Unready::Unreachable),
            conditional_writes: None,
        }),
    ))
    .await;
    for (name, check) in json["checks"].as_object().expect("checks object") {
        let keys: Vec<&str> = check
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(keys, ["backend", "reason", "status"], "{name}");
        assert!(
            [
                "timeout",
                "unreachable",
                "not_found",
                "preconditions_not_enforced",
                "disconnected"
            ]
            .contains(&check["reason"].as_str().unwrap()),
            "{name}: {check}"
        );
    }
}

#[tokio::test]
async fn a_disconnected_event_backend_answers_503_with_retry_after_on_subscribe() {
    let resp = app_with(1024, Some(Arc::new(DisconnectedEvents)), ready_receiver())
        .oneshot(
            Request::builder()
                .uri(format!("/api/v1/knowledgebases/{KB}/events"))
                .header(auth().0, auth().1)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(resp.headers()["retry-after"], "5");
    let json = response_json(resp).await;
    assert_eq!(json["error"], "backend_unavailable");
}

#[tokio::test]
async fn readyz_no_auth_required() {
    let resp = app()
        .oneshot(
            Request::builder()
                .uri("/readyz")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let json = response_json(resp).await;
    assert_eq!(json["status"], "ok");
}

#[tokio::test]
async fn llms_txt_is_plain_text_without_authentication() {
    // Given: a client discovering the API without credentials.
    let response = app()
        .oneshot(
            Request::builder()
                .uri("/llms.txt")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    // When: it requests the LLM navigation document.

    // Then: the service provides a successful plain-text response.
    let status = response.status();
    let content_type = response
        .headers()
        .get("content-type")
        .unwrap()
        .to_str()
        .unwrap()
        .to_owned();
    let body = to_bytes(response.into_body(), 64 * 1024).await.unwrap();
    println!("GET /llms.txt without Authorization -> {status}; Content-Type={content_type}");
    assert_eq!(status, StatusCode::OK);
    assert_eq!(content_type, "text/plain; charset=utf-8");
    let text = std::str::from_utf8(&body).expect("UTF-8");

    // And: it describes every surface, not only the HTTP API — the endpoint,
    // the transport and a client block for MCP; the share and its schemes for
    // WebDAV — without naming any host or credential.
    for needle in [
        "/api/v1/knowledgebases",
        "POST /mcp",
        "streamable HTTP",
        "\"mcpServers\"",
        "https://HOST/mcp",
        "/webdav/",
        "Basic",
        "anyone",
        "\"filter\"",
        "object_key_prefix",
        "updated_after",
        "reciprocal-rank-fusion",
    ] {
        assert!(text.contains(needle), "llms.txt should mention {needle:?}");
    }
    for forbidden in ["localhost", "127.0.0.1", "Bearer e2e", "please-change"] {
        assert!(
            !text.contains(forbidden),
            "llms.txt must stay deployment-agnostic; found {forbidden:?}"
        );
    }
}

// ─── Auth tests ─────────────────────────────────────────────────────────────

#[tokio::test]
async fn list_kbs_without_discover_policy_requires_auth() {
    let resp = app()
        .oneshot(
            Request::builder()
                .uri("/api/v1/knowledgebases")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(response_json(resp).await["error"], "unauthorized");
}

#[tokio::test]
async fn legacy_v1_routes_are_not_registered() {
    // Given: a caller with otherwise valid API credentials.
    let application = app();

    // When: it calls the retired unprefixed API route.
    let response = application
        .oneshot(
            Request::builder()
                .uri("/v1/knowledgebases")
                .header(auth().0, auth().1)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    // Then: no compatibility route or redirect is available.
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn legacy_v1_routes_are_not_authenticated_before_404() {
    let response = app()
        .oneshot(
            Request::builder()
                .uri("/v1/knowledgebases")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn browse_paths_render_html_without_authentication() {
    // Given / When / Then — the surface that replaced the 501 reservation.
    for (uri, expected) in [
        ("/browse", StatusCode::PERMANENT_REDIRECT),
        ("/browse/", StatusCode::OK),
    ] {
        let response = app()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();

        assert_eq!(response.status(), expected, "{uri}");
        assert_eq!(
            response
                .headers()
                .get("content-type")
                .expect("content-type"),
            "text/html; charset=utf-8",
            "{uri}"
        );
        assert!(
            response.headers().contains_key("x-request-id"),
            "{uri} must carry a correlation id"
        );
        assert_eq!(
            response
                .headers()
                .get("cache-control")
                .expect("cache-control"),
            "no-store",
            "{uri}: anonymous and credentialed callers share this URL"
        );
        assert_eq!(
            response.headers().get("vary").expect("vary"),
            "authorization",
            "{uri}"
        );
    }
}

#[tokio::test]
async fn browse_refuses_methods_other_than_get_and_head() {
    // Given / When / Then — axum answers the rest with 405 and an Allow header,
    // which is a truer statement than the old blanket 501.
    for method in ["POST", "PUT", "DELETE", "PATCH", "PROPFIND"] {
        let response = app()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri("/browse/notes/")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(
            response.status(),
            StatusCode::METHOD_NOT_ALLOWED,
            "{method}"
        );
    }

    for method in ["GET", "HEAD"] {
        let response = app()
            .oneshot(
                Request::builder()
                    .method(method)
                    .uri("/browse/")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK, "{method}");
    }
}

#[tokio::test]
async fn unauthenticated_root_routes_carry_a_request_id() {
    for uri in ["/healthz", "/readyz", "/llms.txt"] {
        let response = app()
            .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK, "{uri}");
        assert!(
            response.headers().contains_key("x-request-id"),
            "{uri} must emit x-request-id so probe failures are greppable"
        );
    }
}

#[tokio::test]
async fn list_kbs_wrong_token() {
    let resp = app()
        .oneshot(
            Request::builder()
                .uri("/api/v1/knowledgebases")
                .header("authorization", "Bearer wrong-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn put_requires_auth() {
    let resp = app()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/v1/knowledgebases/{KB}/file.md"))
                .body(Body::from("content"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn lowercase_bearer_is_accepted() {
    let resp = app()
        .oneshot(
            Request::builder()
                .uri("/api/v1/knowledgebases")
                .header("authorization", "bearer test-token-abc")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
}

// ─── List KBs ───────────────────────────────────────────────────────────────

#[tokio::test]
async fn list_kbs_returns_declared_kbs() {
    let resp = app()
        .oneshot(authed_request(
            "GET",
            "/api/v1/knowledgebases".to_string(),
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let json = response_json(resp).await;
    // Every entry is an object: the slug the routes take, the manifest's display
    // name and, when set, its description (#98). The fixture's manifests say
    // nothing beyond the slug, so no entry carries a description.
    assert_eq!(
        json["knowledgebases"],
        serde_json::json!([
            { "kb_slug": KB2, "display_name": KB2 },
            { "kb_slug": KB, "display_name": KB },
        ])
    );
}

#[tokio::test]
async fn list_kbs_has_request_id_header() {
    let resp = app()
        .oneshot(authed_request(
            "GET",
            "/api/v1/knowledgebases".to_string(),
            Body::empty(),
        ))
        .await
        .unwrap();
    assert!(resp.headers().contains_key("x-request-id"));
}

// ─── PUT / GET / HEAD / DELETE round-trip ───────────────────────────────────

#[tokio::test]
async fn put_get_round_trip_preserves_content() {
    let a = app();
    let put_resp = a
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/v1/knowledgebases/{KB}/hello.md"))
                .header(auth().0, auth().1)
                .header("content-type", "text/markdown")
                .body(Body::from("# Hello\n\nTest.\n"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(put_resp.status(), StatusCode::CREATED);

    let get_resp = a
        .oneshot(authed_request(
            "GET",
            format!("/api/v1/knowledgebases/{KB}/hello.md"),
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(get_resp.status(), StatusCode::OK);
    let body = to_bytes(get_resp.into_body(), 1024).await.unwrap();
    assert_eq!(&body[..], b"# Hello\n\nTest.\n");
}

#[tokio::test]
async fn textual_object_reads_declare_utf8_for_full_head_and_range_responses() {
    let a = app();
    let path = "unicode.txt";
    let body = "©\nplain\n";
    assert_eq!(
        put_with_content_type(a.clone(), KB, path, "text/plain", body).await,
        StatusCode::CREATED
    );

    let full = a
        .clone()
        .oneshot(authed_request(
            "GET",
            format!("/api/v1/knowledgebases/{KB}/{path}"),
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(
        full.headers().get(header::CONTENT_TYPE).unwrap(),
        "text/plain; charset=utf-8"
    );
    assert_eq!(
        to_bytes(full.into_body(), 1024).await.unwrap(),
        body.as_bytes()
    );

    let head = a
        .clone()
        .oneshot(authed_request(
            "HEAD",
            format!("/api/v1/knowledgebases/{KB}/{path}"),
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(
        head.headers().get(header::CONTENT_TYPE).unwrap(),
        "text/plain; charset=utf-8"
    );

    let byte_range = a
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/knowledgebases/{KB}/{path}"))
                .header(auth().0, auth().1)
                .header(header::RANGE, "bytes=0-1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        byte_range.headers().get(header::CONTENT_TYPE).unwrap(),
        "text/plain; charset=utf-8"
    );
    assert_eq!(
        to_bytes(byte_range.into_body(), 1024).await.unwrap(),
        "©".as_bytes()
    );

    let line_range = a
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/knowledgebases/{KB}/{path}"))
                .header(auth().0, auth().1)
                .header(header::RANGE, "lines=1-1")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        line_range.headers().get(header::CONTENT_TYPE).unwrap(),
        "text/plain; charset=utf-8"
    );
    assert_eq!(
        to_bytes(line_range.into_body(), 1024).await.unwrap(),
        "©\n".as_bytes()
    );
}

#[tokio::test]
async fn json_and_xml_object_reads_declare_utf8() {
    let a = app();

    for (path, content_type) in [
        ("document.json", "application/json"),
        ("document.jsonld", "application/ld+json"),
        ("document.xml", "application/xml"),
        ("document.atom", "application/atom+xml"),
    ] {
        assert_eq!(
            put_with_content_type(a.clone(), KB, path, content_type, "©").await,
            StatusCode::CREATED,
            "PUT {content_type}"
        );
        let response = a
            .clone()
            .oneshot(authed_request(
                "GET",
                format!("/api/v1/knowledgebases/{KB}/{path}"),
                Body::empty(),
            ))
            .await
            .unwrap();
        let expected_content_type = format!("{content_type}; charset=utf-8");
        assert_eq!(
            response
                .headers()
                .get(header::CONTENT_TYPE)
                .unwrap()
                .to_str()
                .unwrap(),
            expected_content_type,
            "GET {content_type}"
        );
    }
}

#[tokio::test]
async fn put_returns_201_with_location() {
    let resp = app()
        .oneshot(authed_request(
            "PUT",
            format!("/api/v1/knowledgebases/{KB}/file.md"),
            Body::from("content"),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    assert_eq!(
        resp.headers().get("location").unwrap().to_str().unwrap(),
        format!("/api/v1/knowledgebases/{KB}/file.md")
    );
}

#[tokio::test]
async fn put_returns_etag() {
    let resp = app()
        .oneshot(authed_request(
            "PUT",
            format!("/api/v1/knowledgebases/{KB}/etag.md"),
            Body::from("1234567890123456789012"),
        ))
        .await
        .unwrap();

    assert_eq!(resp.status(), StatusCode::CREATED);
    assert_eq!(
        resp.headers().get("location").unwrap().to_str().unwrap(),
        format!("/api/v1/knowledgebases/{KB}/etag.md")
    );
    let etag = resp.headers().get("etag").unwrap().to_str().unwrap();
    assert_ne!(etag.len(), 0, "PUT must return a non-empty ETag");
}

#[tokio::test]
async fn put_if_match_correct_returns_new_etag() {
    let a = app();
    let first = a
        .clone()
        .oneshot(authed_request(
            "PUT",
            format!("/api/v1/knowledgebases/{KB}/if-match-ok.md"),
            Body::from("first"),
        ))
        .await
        .unwrap();
    assert_eq!(first.status(), StatusCode::CREATED);
    let first_etag = first.headers().get("etag").unwrap().to_str().unwrap();

    let second = a
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/v1/knowledgebases/{KB}/if-match-ok.md"))
                .header(auth().0, auth().1)
                .header("if-match", first_etag)
                .body(Body::from("second"))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(second.status(), StatusCode::NO_CONTENT);
    assert!(second.headers().get("location").is_none());
    let second_etag = second.headers().get("etag").unwrap().to_str().unwrap();
    assert!(
        !second_etag.is_empty(),
        "PUT must return a replacement ETag"
    );
    assert_ne!(second_etag, first_etag);
}

#[tokio::test]
async fn put_if_match_412() {
    let a = app();
    assert_eq!(
        put_text(a.clone(), KB, "if-match-wrong.md", "first").await,
        StatusCode::CREATED
    );

    let resp = a
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/v1/knowledgebases/{KB}/if-match-wrong.md"))
                .header(auth().0, auth().1)
                .header("if-match", "\"wrong\"")
                .body(Body::from("second"))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(resp.status(), StatusCode::PRECONDITION_FAILED);
}

#[tokio::test]
async fn put_if_none_match_wildcard_conflict() {
    let a = app();
    assert_eq!(
        put_text(a.clone(), KB, "if-none-match-existing.md", "first").await,
        StatusCode::CREATED
    );

    let resp = a
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!(
                    "/api/v1/knowledgebases/{KB}/if-none-match-existing.md"
                ))
                .header(auth().0, auth().1)
                .header("if-none-match", "*")
                .body(Body::from("second"))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(resp.status(), StatusCode::PRECONDITION_FAILED);
}

#[tokio::test]
async fn put_if_none_match_wildcard_new() {
    let resp = app()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/v1/knowledgebases/{KB}/if-none-match-new.md"))
                .header(auth().0, auth().1)
                .header("if-none-match", "*")
                .body(Body::from("content"))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(resp.status(), StatusCode::CREATED);
    let etag = resp.headers().get("etag").unwrap().to_str().unwrap();
    assert_ne!(etag.len(), 0, "PUT must return a non-empty ETag");
}

#[tokio::test]
async fn put_if_modified_since_is_ignored() {
    let resp = app()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/v1/knowledgebases/{KB}/if-modified-since.md"))
                .header(auth().0, auth().1)
                .header("if-modified-since", "Wed, 21 Oct 2015 07:28:00 GMT")
                .body(Body::from("content"))
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(resp.status(), StatusCode::CREATED);
}

#[tokio::test]
async fn put_percent_encodes_location_for_non_ascii_paths() {
    let resp = app()
        .oneshot(authed_request(
            "PUT",
            format!("/api/v1/knowledgebases/{KB}/caf%C3%A9%20notes.md"),
            Body::from("content"),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    assert_eq!(
        resp.headers().get("location").unwrap().to_str().unwrap(),
        format!("/api/v1/knowledgebases/{KB}/caf%C3%A9%20notes.md")
    );
}

#[tokio::test]
async fn put_overwrites_existing_object() {
    let a = app();
    assert_eq!(
        put_text(a.clone(), KB, "same.md", "first").await,
        StatusCode::CREATED
    );
    // RFC 9110 §9.3.4: replacing an object is 204, not 201.
    assert_eq!(
        put_text(a.clone(), KB, "same.md", "second").await,
        StatusCode::NO_CONTENT
    );

    let resp = a
        .oneshot(authed_request(
            "GET",
            format!("/api/v1/knowledgebases/{KB}/same.md"),
            Body::empty(),
        ))
        .await
        .unwrap();
    let body = to_bytes(resp.into_body(), 1024).await.unwrap();
    assert_eq!(&body[..], b"second");
}

#[tokio::test]
async fn head_returns_content_length_no_body() {
    let a = app();
    assert_eq!(
        put_text(a.clone(), KB, "file.txt", "hello world").await,
        StatusCode::CREATED
    );

    let head_resp = a
        .oneshot(authed_request(
            "HEAD",
            format!("/api/v1/knowledgebases/{KB}/file.txt"),
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(head_resp.status(), StatusCode::OK);
    assert_eq!(head_resp.headers().get("content-length").unwrap(), "11");
    let body = to_bytes(head_resp.into_body(), 1024).await.unwrap();
    assert_eq!(body.len(), 0, "HEAD must return empty body");
}

#[tokio::test]
async fn head_echoes_content_type() {
    let a = app();
    let put_resp = a
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/v1/knowledgebases/{KB}/typed.txt"))
                .header(auth().0, auth().1)
                .header("content-type", "text/plain")
                .body(Body::from("hello"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(put_resp.status(), StatusCode::CREATED);

    let head_resp = a
        .oneshot(authed_request(
            "HEAD",
            format!("/api/v1/knowledgebases/{KB}/typed.txt"),
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(
        head_resp.headers().get("content-type").unwrap(),
        "text/plain; charset=utf-8"
    );
}

#[tokio::test]
async fn delete_returns_204() {
    let a = app();
    assert_eq!(
        put_text(a.clone(), KB, "todel.md", "bye").await,
        StatusCode::CREATED
    );

    let del_resp = a
        .oneshot(authed_request(
            "DELETE",
            format!("/api/v1/knowledgebases/{KB}/todel.md"),
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(del_resp.status(), StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn delete_idempotent_non_existent_returns_204() {
    let resp = app()
        .oneshot(authed_request(
            "DELETE",
            format!("/api/v1/knowledgebases/{KB}/does-not-exist.md"),
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn delete_removes_object() {
    let a = app();
    assert_eq!(
        put_text(a.clone(), KB, "gone.md", "bye").await,
        StatusCode::CREATED
    );
    let del_resp = a
        .clone()
        .oneshot(authed_request(
            "DELETE",
            format!("/api/v1/knowledgebases/{KB}/gone.md"),
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(del_resp.status(), StatusCode::NO_CONTENT);

    let get_resp = a
        .oneshot(authed_request(
            "GET",
            format!("/api/v1/knowledgebases/{KB}/gone.md"),
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(get_resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn delete_if_match_correct() {
    use notedthat_api_http::testing::compute_etag;

    let content = "delete-me";
    let etag = compute_etag(content.as_bytes());

    let a = app();
    assert_eq!(
        put_text(a.clone(), KB, "cond-del.md", content).await,
        StatusCode::CREATED
    );

    let resp = a
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/v1/knowledgebases/{KB}/cond-del.md"))
                .header(auth().0, auth().1)
                .header("if-match", etag.as_str())
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn delete_if_match_wrong() {
    let a = app();
    assert_eq!(
        put_text(a.clone(), KB, "protected.md", "content").await,
        StatusCode::CREATED
    );

    let del_resp = a
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/v1/knowledgebases/{KB}/protected.md"))
                .header(auth().0, auth().1)
                .header("if-match", "\"wrong-etag\"")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(del_resp.status(), StatusCode::PRECONDITION_FAILED);

    let get_resp = a
        .oneshot(authed_request(
            "GET",
            format!("/api/v1/knowledgebases/{KB}/protected.md"),
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(get_resp.status(), StatusCode::OK);
}

#[tokio::test]
async fn delete_ignores_extra_conditionals() {
    let a = app();
    assert_eq!(
        put_text(a.clone(), KB, "extra-cond.md", "data").await,
        StatusCode::CREATED
    );

    let resp = a
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/v1/knowledgebases/{KB}/extra-cond.md"))
                .header(auth().0, auth().1)
                .header("if-none-match", "\"some-etag\"")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn delete_missing_object() {
    let resp = app()
        .oneshot(authed_request(
            "DELETE",
            format!("/api/v1/knowledgebases/{KB}/no-such-file.md"),
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
}

#[tokio::test]
async fn delete_enqueues_tombstone_on_success() {
    use notedthat_indexer::IndexEvent;

    let mut kbs = BTreeMap::new();
    kbs.insert(KB.to_string(), KbSlug::try_new(KB).unwrap());
    let storage = Arc::new(InMemoryStorage::with_kbs(kbs.values()));
    let (indexer_tx, mut indexer_rx) = notedthat_indexer::index_queue(1024);
    let state = AppState {
        authenticator: Arc::new(notedthat_core::Authenticator::new(TOKEN)),
        indexer_tx,
        ..AppState::for_tests(storage, kbs)
    };
    let router = build_router(state);

    assert_eq!(
        put_text(router.clone(), KB, "to-delete.md", "content").await,
        StatusCode::CREATED
    );

    let _upsert_event = tokio::time::timeout(std::time::Duration::from_secs(1), indexer_rx.recv())
        .await
        .expect("timeout waiting for upsert event")
        .expect("channel closed");

    let del_resp = router
        .clone()
        .oneshot(authed_request(
            "DELETE",
            format!("/api/v1/knowledgebases/{KB}/to-delete.md"),
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(del_resp.status(), StatusCode::NO_CONTENT);

    let event = tokio::time::timeout(std::time::Duration::from_secs(1), indexer_rx.recv())
        .await
        .expect("timeout waiting for tombstone event")
        .expect("channel closed")
        .event;

    match event {
        IndexEvent::Tombstone { kb, object_key } => {
            assert_eq!(kb.as_str(), KB);
            assert_eq!(object_key.as_str(), "to-delete.md");
        }
        other => panic!("expected Tombstone event, got {other:?}"),
    }
}

#[tokio::test]
async fn delete_enqueues_tombstone_on_not_found() {
    use notedthat_indexer::IndexEvent;

    let mut kbs = BTreeMap::new();
    kbs.insert(KB.to_string(), KbSlug::try_new(KB).unwrap());
    let storage = Arc::new(InMemoryStorage::with_kbs(kbs.values()));
    let (indexer_tx, mut indexer_rx) = notedthat_indexer::index_queue(1024);
    let state = AppState {
        authenticator: Arc::new(notedthat_core::Authenticator::new(TOKEN)),
        indexer_tx,
        ..AppState::for_tests(storage, kbs)
    };
    let router = build_router(state);

    let del_resp = router
        .oneshot(authed_request(
            "DELETE",
            format!("/api/v1/knowledgebases/{KB}/does-not-exist.md"),
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(del_resp.status(), StatusCode::NO_CONTENT);

    let event = tokio::time::timeout(std::time::Duration::from_secs(1), indexer_rx.recv())
        .await
        .expect("timeout waiting for event")
        .expect("channel closed")
        .event;

    match event {
        IndexEvent::Tombstone { kb, object_key } => {
            assert_eq!(kb.as_str(), KB);
            assert_eq!(object_key.as_str(), "does-not-exist.md");
        }
        other => panic!("expected Tombstone event, got {other:?}"),
    }
}

#[tokio::test]
async fn get_default_content_type_for_untyped_put() {
    let a = app();
    assert_eq!(
        put_text(a.clone(), KB, "raw.bin", "abc").await,
        StatusCode::CREATED
    );
    let resp = a
        .oneshot(authed_request(
            "GET",
            format!("/api/v1/knowledgebases/{KB}/raw.bin"),
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(
        resp.headers().get("content-type").unwrap(),
        "application/octet-stream"
    );
}

/// RFC 9110 §9.3.2: `HEAD` sends the `Content-Type` `GET` would, byte and line
/// reads alike, whether or not a type was stored.
#[tokio::test]
async fn head_and_get_send_the_same_content_type() {
    use notedthat_core::{ConditionalHeaders, ObjectPath, Storage};

    // An API `PUT` always stores a type, so an untyped object is seeded directly,
    // as one dropped into an fs tree with an unknown extension would be.
    let storage = Arc::new(InMemoryStorage::with_kbs(declared_kbs().values()));
    storage
        .put_object(
            &KbSlug::try_new(KB).unwrap(),
            &ObjectPath::try_from_str("raw.bin").unwrap(),
            "abc".into(),
            None,
            ConditionalHeaders::default(),
        )
        .await
        .unwrap();
    let a = app_over(storage, 16 * 1024 * 1024, None, ready_receiver());
    assert_eq!(
        put_with_content_type(a.clone(), KB, "typed.md", "text/markdown", "# hi\n").await,
        StatusCode::CREATED
    );

    for (path, expected) in [
        ("raw.bin", "application/octet-stream"),
        ("typed.md", "text/markdown; charset=utf-8"),
    ] {
        let uri = format!("/api/v1/knowledgebases/{KB}/{path}");
        let head = a
            .clone()
            .oneshot(authed_request("HEAD", uri.clone(), Body::empty()))
            .await
            .unwrap();
        let get = a
            .clone()
            .oneshot(authed_request("GET", uri.clone(), Body::empty()))
            .await
            .unwrap();
        let mut lines = authed_request("GET", uri, Body::empty());
        lines
            .headers_mut()
            .insert(header::RANGE, "lines=1-1".parse().unwrap());
        let lines = a.clone().oneshot(lines).await.unwrap();
        assert_eq!(lines.status(), StatusCode::PARTIAL_CONTENT, "{path}");

        let content_type =
            |resp: &axum::response::Response| resp.headers().get(header::CONTENT_TYPE).cloned();
        assert_eq!(content_type(&head), content_type(&get), "{path}");
        assert_eq!(content_type(&lines), content_type(&get), "{path}");
        assert_eq!(content_type(&head).unwrap(), expected, "{path}");
    }
}

#[tokio::test]
async fn get_returns_etag() {
    let a = app();
    assert_eq!(
        put_text(a.clone(), KB, "etag.txt", "hello etag").await,
        StatusCode::CREATED
    );

    let resp = a
        .oneshot(authed_request(
            "GET",
            format!("/api/v1/knowledgebases/{KB}/etag.txt"),
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(resp.headers().contains_key("etag"));
}

#[tokio::test]
async fn get_range_206() {
    let a = app();
    let body = "0123456789".repeat(10);
    assert_eq!(
        put_text(a.clone(), KB, "range.txt", &body).await,
        StatusCode::CREATED
    );

    let resp = a
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/knowledgebases/{KB}/range.txt"))
                .header(auth().0, auth().1)
                .header("range", "bytes=0-9")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        resp.headers().get("content-range").unwrap(),
        "bytes 0-9/100"
    );
    assert_eq!(resp.headers().get("content-length").unwrap(), "10");
    assert!(resp.headers().contains_key("etag"));
    let response_body = to_bytes(resp.into_body(), 1024).await.unwrap();
    assert_eq!(response_body.len(), 10);
    assert_eq!(&response_body[..], b"0123456789");
}

/// GET `path` with `Range` and `If-Range`, after seeding it with 100 bytes.
///
/// `validator` picks the `If-Range` value from the seeded object's 200 response.
async fn get_with_if_range(
    path: &str,
    range: &str,
    validator: impl FnOnce(&axum::http::HeaderMap) -> String,
) -> axum::response::Response {
    let a = app();
    let body = "0123456789".repeat(10);
    assert_eq!(
        put_text(a.clone(), KB, path, &body).await,
        StatusCode::CREATED
    );
    let first = a
        .clone()
        .oneshot(authed_request(
            "GET",
            format!("/api/v1/knowledgebases/{KB}/{path}"),
            Body::empty(),
        ))
        .await
        .unwrap();
    let if_range = validator(first.headers());
    a.oneshot(
        Request::builder()
            .method("GET")
            .uri(format!("/api/v1/knowledgebases/{KB}/{path}"))
            .header(auth().0, auth().1)
            .header("range", range)
            .header("if-range", if_range)
            .body(Body::empty())
            .unwrap(),
    )
    .await
    .unwrap()
}

fn header(headers: &axum::http::HeaderMap, name: &str) -> String {
    headers[name].to_str().unwrap().to_string()
}

/// RFC 9110 §13.1.5: a matching `If-Range` keeps the range.
#[tokio::test]
async fn get_if_range_current_etag_is_206() {
    let resp = get_with_if_range("if-range-etag.txt", "bytes=0-9", |h| header(h, "etag")).await;
    assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(resp.headers()["content-range"], "bytes 0-9/100");
}

#[tokio::test]
async fn get_if_range_current_date_is_206() {
    let resp = get_with_if_range("if-range-date.txt", "bytes=0-9", |h| {
        header(h, "last-modified")
    })
    .await;
    assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
}

/// A stale validator means the client's partial copy is of another version: the
/// range is ignored and the whole current object is served.
#[tokio::test]
async fn get_if_range_stale_etag_is_full_200() {
    let resp = get_with_if_range("if-range-stale.txt", "bytes=0-9", |_| "\"stale\"".into()).await;
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(resp.headers().get("content-range").is_none());
    let body = to_bytes(resp.into_body(), 1024).await.unwrap();
    assert_eq!(body.len(), 100);
}

/// `If-Range` compares strongly, so even the current tag marked weak does not match.
#[tokio::test]
async fn get_if_range_weak_etag_is_full_200() {
    let resp = get_with_if_range("if-range-weak.txt", "bytes=0-9", |h| {
        format!("W/{}", header(h, "etag"))
    })
    .await;
    assert_eq!(resp.status(), StatusCode::OK);
}

/// An unsatisfiable range with a stale validator is not a 416: the range is ignored.
#[tokio::test]
async fn get_if_range_stale_unsatisfiable_range_is_full_200() {
    let resp = get_with_if_range("if-range-416.txt", "bytes=500-600", |_| "\"stale\"".into()).await;
    assert_eq!(resp.status(), StatusCode::OK);

    let resp = get_with_if_range("if-range-416b.txt", "bytes=500-600", |h| header(h, "etag")).await;
    assert_eq!(resp.status(), StatusCode::RANGE_NOT_SATISFIABLE);
}

#[tokio::test]
async fn get_if_range_stale_line_range_is_full_200() {
    let resp = get_with_if_range("if-range-lines.txt", "lines=1-1", |_| "\"stale\"".into()).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let body = to_bytes(resp.into_body(), 1024).await.unwrap();
    assert_eq!(body.len(), 100);
}

/// RFC 9110 §14.3: byte ranges are advertised on GET and HEAD.
#[tokio::test]
async fn get_and_head_advertise_accept_ranges_bytes() {
    let a = app();
    assert_eq!(
        put_text(a.clone(), KB, "accept-ranges.txt", "body").await,
        StatusCode::CREATED
    );
    for method in ["GET", "HEAD"] {
        let resp = a
            .clone()
            .oneshot(authed_request(
                method,
                format!("/api/v1/knowledgebases/{KB}/accept-ranges.txt"),
                Body::empty(),
            ))
            .await
            .unwrap();
        assert_eq!(resp.headers()["accept-ranges"], "bytes", "{method}");
    }
}

#[tokio::test]
async fn get_range_416() {
    let a = app();
    let body = "0123456789".repeat(10);
    assert_eq!(
        put_text(a.clone(), KB, "range-416.txt", &body).await,
        StatusCode::CREATED
    );

    let resp = a
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/knowledgebases/{KB}/range-416.txt"))
                .header(auth().0, auth().1)
                .header("range", "bytes=200-300")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(resp.headers().get("content-range").unwrap(), "bytes */100");
    let response_body = to_bytes(resp.into_body(), 1024).await.unwrap();
    assert_eq!(response_body.len(), 0);
}

#[tokio::test]
async fn get_range_malformed() {
    let resp = app()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/knowledgebases/{KB}/malformed.txt"))
                .header(auth().0, auth().1)
                .header("range", "bytes=abc")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

/// A comma-separated range set is refused outright: a `206` for several ranges
/// would have to be `multipart/byteranges` (RFC 7233 §4.1), and serving only the
/// first range was a silent short read (#63).
#[tokio::test]
async fn get_multi_range_rejected() {
    let a = app();
    assert_eq!(
        put_text(a.clone(), KB, "multi-range.txt", "0123456789ABCDEFGHIJ").await,
        StatusCode::CREATED
    );

    let resp = a
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/knowledgebases/{KB}/multi-range.txt"))
                .header(auth().0, auth().1)
                .header("range", "bytes=0-4, 10-14")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    assert!(!resp.headers().contains_key("content-range"));
    let json = response_json(resp).await;
    assert_eq!(json["error"], "malformed_range");
    // The refusal says why — the count of ranges, not the syntax — so a client
    // does not go looking for a typo in a header it wrote correctly.
    let message = json["message"].as_str().expect("message");
    assert!(
        message.contains("one byte range per request"),
        "the reason reaches the client: {message}"
    );
}

#[tokio::test]
async fn get_range_unknown_unit() {
    let a = app();
    let body = "0123456789".repeat(10);
    assert_eq!(
        put_text(a.clone(), KB, "range-unit.txt", &body).await,
        StatusCode::CREATED
    );

    let resp = a
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/knowledgebases/{KB}/range-unit.txt"))
                .header(auth().0, auth().1)
                .header("range", "items=0-10")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert!(!resp.headers().contains_key("content-range"));
    let response_body = to_bytes(resp.into_body(), 1024).await.unwrap();
    assert_eq!(response_body.len(), 100);
}

#[tokio::test]
async fn get_if_none_match_304() {
    let a = app();
    assert_eq!(
        put_text(a.clone(), KB, "conditional-304.txt", "conditional").await,
        StatusCode::CREATED
    );
    let first_get = a
        .clone()
        .oneshot(authed_request(
            "GET",
            format!("/api/v1/knowledgebases/{KB}/conditional-304.txt"),
            Body::empty(),
        ))
        .await
        .unwrap();
    let etag = first_get.headers().get("etag").unwrap().to_str().unwrap();

    let resp = a
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/knowledgebases/{KB}/conditional-304.txt"))
                .header(auth().0, auth().1)
                .header("if-none-match", etag)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_MODIFIED);
    // RFC 9110 §15.4.5: the 304 repeats the ETag the 200 carried, and with an
    // ETag to validate by it does not add Last-Modified.
    assert_eq!(resp.headers()["etag"], etag);
    assert!(resp.headers().get("last-modified").is_none());
    let response_body = to_bytes(resp.into_body(), 1024).await.unwrap();
    assert_eq!(response_body.len(), 0);
}

#[tokio::test]
async fn get_if_match_412() {
    let a = app();
    assert_eq!(
        put_text(a.clone(), KB, "conditional-412.txt", "conditional").await,
        StatusCode::CREATED
    );

    let resp = a
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/knowledgebases/{KB}/conditional-412.txt"))
                .header(auth().0, auth().1)
                .header("if-match", "\"wrong\"")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::PRECONDITION_FAILED);
}

#[tokio::test]
async fn objects_are_scoped_by_kb() {
    let a = app();
    assert_eq!(
        put_text(a.clone(), KB, "shared.md", "notes").await,
        StatusCode::CREATED
    );
    assert_eq!(
        put_text(a.clone(), KB2, "shared.md", "docs").await,
        StatusCode::CREATED
    );

    let resp = a
        .oneshot(authed_request(
            "GET",
            format!("/api/v1/knowledgebases/{KB2}/shared.md"),
            Body::empty(),
        ))
        .await
        .unwrap();
    let body = to_bytes(resp.into_body(), 1024).await.unwrap();
    assert_eq!(&body[..], b"docs");
}

// ─── LIST ───────────────────────────────────────────────────────────────────

#[tokio::test]
async fn list_objects_returns_objects() {
    let a = app();
    for i in 0..3 {
        assert_eq!(
            put_text(
                a.clone(),
                KB,
                &format!("file{i}.md"),
                &format!("content {i}")
            )
            .await,
            StatusCode::CREATED
        );
    }

    let resp = a
        .oneshot(authed_request(
            "GET",
            format!("/api/v1/knowledgebases/{KB}"),
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let json = response_json(resp).await;
    let objects = json["objects"].as_array().unwrap();
    assert_eq!(objects.len(), 3);
}

#[tokio::test]
async fn list_objects_truncated_at_limit() {
    let a = app();
    for i in 0..5 {
        assert_eq!(
            put_text(
                a.clone(),
                KB,
                &format!("obj{i}.md"),
                &format!("content {i}")
            )
            .await,
            StatusCode::CREATED
        );
    }

    let resp = a
        .oneshot(authed_request(
            "GET",
            format!("/api/v1/knowledgebases/{KB}?limit=2"),
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    let json = response_json(resp).await;
    assert_eq!(json["objects"].as_array().unwrap().len(), 2);
    assert_eq!(json["truncated"], true);
}

#[tokio::test]
async fn list_objects_filters_by_prefix() {
    let a = app();
    assert_eq!(
        put_text(a.clone(), KB, "a/one.md", "1").await,
        StatusCode::CREATED
    );
    assert_eq!(
        put_text(a.clone(), KB, "a/two.md", "2").await,
        StatusCode::CREATED
    );
    assert_eq!(
        put_text(a.clone(), KB, "b/three.md", "3").await,
        StatusCode::CREATED
    );

    let resp = a
        .oneshot(authed_request(
            "GET",
            format!("/api/v1/knowledgebases/{KB}?prefix=a/"),
            Body::empty(),
        ))
        .await
        .unwrap();
    let json = response_json(resp).await;
    let objects = json["objects"].as_array().unwrap();
    assert_eq!(objects.len(), 2);
    assert!(
        objects
            .iter()
            .all(|object| object["key"].as_str().unwrap().starts_with("a/"))
    );
}

#[tokio::test]
async fn list_objects_limit_zero_uses_default() {
    let a = app();
    for i in 0..3 {
        assert_eq!(
            put_text(a.clone(), KB, &format!("z{i}.md"), "z").await,
            StatusCode::CREATED
        );
    }

    let resp = a
        .oneshot(authed_request(
            "GET",
            format!("/api/v1/knowledgebases/{KB}?limit=0"),
            Body::empty(),
        ))
        .await
        .unwrap();
    let json = response_json(resp).await;
    assert_eq!(json["objects"].as_array().unwrap().len(), 3);
    assert_eq!(json["truncated"], false);
}

#[tokio::test]
async fn list_objects_undeclared_kb_returns_404() {
    let resp = app()
        .oneshot(authed_request(
            "GET",
            "/api/v1/knowledgebases/undeclared".to_string(),
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

// ─── Error cases ────────────────────────────────────────────────────────────

#[tokio::test]
async fn put_to_undeclared_kb_returns_404() {
    let resp = app()
        .oneshot(authed_request(
            "PUT",
            "/api/v1/knowledgebases/undeclared/foo.md".to_string(),
            Body::from("data"),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn get_non_existent_object_returns_404() {
    let resp = app()
        .oneshot(authed_request(
            "GET",
            format!("/api/v1/knowledgebases/{KB}/no-such.md"),
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn head_non_existent_object_returns_404() {
    let resp = app()
        .oneshot(authed_request(
            "HEAD",
            format!("/api/v1/knowledgebases/{KB}/no-such.md"),
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

/// A declared knowledge base whose bucket is gone — deleted after provisioning, or a
/// backend where provisioning silently failed — is `404 not_found` on every route, not
/// the `500`/`503` that reads as a server fault (#69, D43).
#[tokio::test]
async fn a_declared_kb_whose_bucket_is_missing_is_not_found_on_every_route() {
    // Declared, but never provisioned in storage.
    let mut kbs = BTreeMap::new();
    kbs.insert(KB.to_string(), KbSlug::try_new(KB).unwrap());
    let (indexer_tx, _rx) = notedthat_indexer::index_queue(1024);
    let app = build_router(AppState {
        authenticator: Arc::new(notedthat_core::Authenticator::new(TOKEN)),
        indexer_tx,
        ..AppState::for_tests(Arc::new(InMemoryStorage::default()), kbs)
    });

    for (method, uri, body) in [
        // The listing route — where the `fs` backend used to answer `503`.
        ("GET", format!("/api/v1/knowledgebases/{KB}"), Body::empty()),
        (
            "GET",
            format!("/api/v1/knowledgebases/{KB}/a.md"),
            Body::empty(),
        ),
        (
            "PUT",
            format!("/api/v1/knowledgebases/{KB}/a.md"),
            Body::from("x"),
        ),
        (
            "DELETE",
            format!("/api/v1/knowledgebases/{KB}/a.md"),
            Body::empty(),
        ),
    ] {
        let resp = app
            .clone()
            .oneshot(authed_request(method, uri.clone(), body))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NOT_FOUND, "{method} {uri}");
        let json = response_json(resp).await;
        assert_eq!(json["error"], "not_found", "{method} {uri}");
        // The body names neither the bucket nor the tenant: how buckets are
        // named is the operator's business, and this `404` must not stand out
        // from the concealed denial or the undeclared slug on the wire.
        let message = json["message"].as_str().expect("message");
        assert!(
            !message.contains("nt-") && !message.contains("bucket"),
            "{method} {uri}: the message must not disclose the bucket: {message}"
        );
    }
}

/// A manifest is checked when it is written (#98): the `PUT` this project
/// documents as the way to set a description on the `s3` backend must refuse
/// what startup would refuse, here and now, rather than store it with a `201`
/// and stop the next boot.
#[tokio::test]
async fn a_manifest_startup_would_refuse_is_refused_at_put() {
    let a = app();
    let manifest = |description: &str| {
        serde_json::json!({
            "notedthat_version": "0.7.2",
            "manifest_version": 1,
            "tenant_slug": "default",
            "kb_slug": KB,
            "display_name": "Notes",
            "description": description,
            "created_at": 1_700_000_000,
            "access": [{ "who": "signed-in", "may": ["list", "read", "write", "delete", "search"] }]
        })
        .to_string()
    };

    // A description outside the limits: refused, naming the problem.
    let resp = a
        .clone()
        .oneshot(authed_request(
            "PUT",
            format!("/api/v1/knowledgebases/{KB}/.notedthat/manifest.json"),
            Body::from(manifest("two\nlines")),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let json = response_json(resp).await;
    assert_eq!(json["error"], "invalid_request");
    assert!(
        json["message"]
            .as_str()
            .is_some_and(|m| m.contains("description")),
        "{json}"
    );

    // Not a manifest at all: refused the same way.
    let resp = a
        .clone()
        .oneshot(authed_request(
            "PUT",
            format!("/api/v1/knowledgebases/{KB}/.notedthat/manifest.json"),
            Body::from("# not json"),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

    // A manifest naming another knowledge base: refused.
    let other = manifest("fine").replace(&format!("\"kb_slug\":\"{KB}\""), "\"kb_slug\":\"other\"");
    let resp = a
        .clone()
        .oneshot(authed_request(
            "PUT",
            format!("/api/v1/knowledgebases/{KB}/.notedthat/manifest.json"),
            Body::from(other),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

    // The manifest startup would accept is stored.
    let resp = a
        .clone()
        .oneshot(authed_request(
            "PUT",
            format!("/api/v1/knowledgebases/{KB}/.notedthat/manifest.json"),
            Body::from(manifest("Engineering notes and ADRs.")),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
}

/// The check lives in the shared write path, not in the `PUT` route, so the
/// other ways of writing the same key are refused the same way (#98).
#[tokio::test]
async fn a_manifest_startup_would_refuse_is_refused_on_every_write_path() {
    let a = app();
    let manifest = serde_json::json!({
        "notedthat_version": "0.7.2",
        "manifest_version": 1,
        "tenant_slug": "default",
        "kb_slug": KB,
        "display_name": "Notes",
        "description": "Engineering notes and ADRs.",
        "created_at": 1_700_000_000,
        "access": [{ "who": "signed-in", "may": ["list", "read", "write", "delete", "search"] }]
    })
    .to_string();
    let resp = a
        .clone()
        .oneshot(authed_request(
            "PUT",
            format!("/api/v1/knowledgebases/{KB}/.notedthat/manifest.json"),
            Body::from(manifest),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
    let etag = resp
        .headers()
        .get(header::ETAG)
        .and_then(|value| value.to_str().ok())
        .expect("the stored manifest has an ETag")
        .to_string();

    // A `PATCH` that lands bytes after the closing brace …
    let resp = a
        .clone()
        .oneshot(
            Request::builder()
                .method("PATCH")
                .uri(format!(
                    "/api/v1/knowledgebases/{KB}/.notedthat/manifest.json"
                ))
                .header(auth().0, auth().1)
                .header("NT-Patch-Mode", "append")
                .header(header::IF_MATCH, &etag)
                .body(Body::from("\ntrailing"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let json = response_json(resp).await;
    assert_eq!(json["error"], "invalid_request");
    assert!(
        json["message"]
            .as_str()
            .is_some_and(|m| m.contains("manifest")),
        "{json}"
    );

    // … and a replace that puts the description outside the limits.
    let resp = a
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(format!(
                    "/api/v1/knowledgebases/{KB}/replace/.notedthat/manifest.json"
                ))
                .header(auth().0, auth().1)
                .header(header::CONTENT_TYPE, "application/json")
                .header(header::IF_MATCH, &etag)
                .body(Body::from(
                    serde_json::json!({
                        "old_string": "Engineering notes and ADRs.",
                        "new_string": "two\\nlines",
                        "replace_all": false
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let json = response_json(resp).await;
    assert_eq!(json["error"], "invalid_request");
    assert!(
        json["message"]
            .as_str()
            .is_some_and(|m| m.contains("description")),
        "{json}"
    );

    // Neither refused write touched the stored manifest.
    let resp = a
        .oneshot(authed_request(
            "GET",
            format!("/api/v1/knowledgebases/{KB}/.notedthat/manifest.json"),
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::OK);
    assert_eq!(
        resp.headers()
            .get(header::ETAG)
            .and_then(|v| v.to_str().ok()),
        Some(etag.as_str())
    );
}

#[tokio::test]
async fn put_with_path_traversal_returns_400_or_404() {
    let resp = app()
        .oneshot(authed_request(
            "PUT",
            format!("/api/v1/knowledgebases/{KB}/../etc/passwd"),
            Body::from("evil"),
        ))
        .await
        .unwrap();
    assert!(
        resp.status() == StatusCode::BAD_REQUEST || resp.status() == StatusCode::NOT_FOUND,
        "expected 400 or 404, got {}",
        resp.status()
    );
}

#[tokio::test]
async fn put_with_double_slash_path_returns_400_or_404() {
    let resp = app()
        .oneshot(authed_request(
            "PUT",
            format!("/api/v1/knowledgebases/{KB}/foo//bar.md"),
            Body::from("bad"),
        ))
        .await
        .unwrap();
    assert!(resp.status() == StatusCode::BAD_REQUEST || resp.status() == StatusCode::NOT_FOUND);
}

/// `index`, `index/reconcile`, `events` and `search` at the root are API
/// routes, which the router prefers to the object catch-all. The keys are
/// reserved, so a spelling that reaches the catch-all anyway (`%69ndex` is
/// not the static segment `index`, and `%2F` is not a separator to the
/// router) is refused rather than creating an object nothing could read back
/// (#279).
#[tokio::test]
async fn reserved_root_keys_are_refused_on_the_object_route() {
    let a = app();
    for encoded in ["%69ndex", "index%2Freconcile", "%65vents", "%73earch"] {
        for method in ["PUT", "GET", "DELETE"] {
            let resp = a
                .clone()
                .oneshot(authed_request(
                    method,
                    format!("/api/v1/knowledgebases/{KB}/{encoded}"),
                    Body::from("x"),
                ))
                .await
                .unwrap();
            assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{method} {encoded}");
            let json = response_json(resp).await;
            assert_eq!(json["error"], "invalid_request", "{method} {encoded}");
            assert!(
                json["message"]
                    .as_str()
                    .is_some_and(|m| m.contains("reserved")),
                "{method} {encoded}: {json}"
            );
        }
    }

    // Nested and look-alike keys are ordinary objects.
    for path in ["notes%2Findex", "index.md", "Search"] {
        assert_eq!(
            put_text(a.clone(), KB, path, "x").await,
            StatusCode::CREATED,
            "{path}"
        );
    }
}

/// POST is now a registered method on the catch-all (dispatches to `replace_object` for replace/ paths);
/// a bare POST to a non-action path returns 404 `not_found`.
#[tokio::test]
async fn unsupported_post_action_returns_not_found() {
    let resp = app()
        .oneshot(authed_request(
            "POST",
            format!("/api/v1/knowledgebases/{KB}/file.md"),
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn error_body_contains_request_id() {
    let resp = app()
        .oneshot(
            Request::builder()
                .uri("/api/v1/knowledgebases")
                .header("authorization", "Bearer wrong-token")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    let json = response_json(resp).await;
    assert!(
        json["request_id"].is_string(),
        "request_id field must be a string"
    );
    assert_ne!(json["request_id"].as_str().unwrap().len(), 0);
}

#[tokio::test]
async fn custom_request_id_is_echoed_in_error_body() {
    let resp = app()
        .oneshot(
            Request::builder()
                .uri("/api/v1/knowledgebases")
                .header("authorization", "Bearer wrong-token")
                .header("x-request-id", "req-custom")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let json = response_json(resp).await;
    assert_eq!(json["request_id"], "req-custom");
}

#[tokio::test]
async fn get_content_type_echoed_from_put() {
    let a = app();
    let put_resp = a
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/v1/knowledgebases/{KB}/doc.md"))
                .header(auth().0, auth().1)
                .header("content-type", "text/markdown; charset=iso-8859-1")
                .body(Body::from("# Doc"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(put_resp.status(), StatusCode::CREATED);

    let get_resp = a
        .oneshot(authed_request(
            "GET",
            format!("/api/v1/knowledgebases/{KB}/doc.md"),
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(
        get_resp.headers().get(header::CONTENT_TYPE).unwrap(),
        "text/markdown; charset=iso-8859-1"
    );
}

#[tokio::test]
async fn put_rejects_content_length_above_limit() {
    let resp = app_with_max_body_size(4)
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/v1/knowledgebases/{KB}/too-big.md"))
                .header(auth().0, auth().1)
                .header("content-length", "5")
                .body(Body::from("x"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn put_rejects_actual_body_above_limit() {
    let resp = app_with_max_body_size(4)
        .oneshot(authed_request(
            "PUT",
            format!("/api/v1/knowledgebases/{KB}/too-big.md"),
            Body::from("12345"),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

/// A declared oversize body answers 413 before PATCH and replace look at
/// `If-Match`, whatever that header holds.
#[tokio::test]
async fn an_oversized_declared_body_answers_413_before_the_precondition_checks() {
    // replace's cap is 2 * max_patchable_size + 4096 = 4104 here.
    let cases = [
        ("PATCH", "too-big.md", "5", Some("*")),
        ("PATCH", "too-big.md", "5", Some("\"a\", \"b\"")),
        ("POST", "replace/too-big.md", "5000", None),
        ("POST", "replace/too-big.md", "5000", Some("*")),
    ];
    for (method, path, content_length, if_match) in cases {
        let mut request = Request::builder()
            .method(method)
            .uri(format!("/api/v1/knowledgebases/{KB}/{path}"))
            .header(auth().0, auth().1)
            .header("content-length", content_length);
        if let Some(if_match) = if_match {
            request = request.header(header::IF_MATCH, if_match);
        }
        let resp = app_with_max_body_size(4)
            .oneshot(request.body(Body::from("x")).unwrap())
            .await
            .unwrap();
        assert_eq!(
            resp.status(),
            StatusCode::PAYLOAD_TOO_LARGE,
            "{method} {path} If-Match {if_match:?}"
        );
    }
}

/// Axum rejects a capture that is not UTF-8 before any handler runs; every
/// object and knowledge-base route still answers the JSON error envelope.
#[tokio::test]
async fn a_non_utf8_path_capture_answers_the_error_envelope_on_every_route() {
    let cases = [
        ("HEAD", "/api/v1/knowledgebases/notes/%ff.md"),
        ("GET", "/api/v1/knowledgebases/notes/%ff.md"),
        ("PUT", "/api/v1/knowledgebases/notes/%ff.md"),
        ("PATCH", "/api/v1/knowledgebases/notes/%ff.md"),
        ("DELETE", "/api/v1/knowledgebases/notes/%ff.md"),
        ("GET", "/api/v1/knowledgebases/%ff"),
        ("GET", "/api/v1/knowledgebases/%ff/events"),
        ("GET", "/api/v1/knowledgebases/%ff/index"),
        ("POST", "/api/v1/knowledgebases/%ff/index/reconcile"),
    ];
    for (method, uri) in cases {
        let resp = app()
            .oneshot(authed_request(method, uri.to_string(), Body::empty()))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{method} {uri}");
        let content_type = resp.headers().get(header::CONTENT_TYPE).cloned();
        assert!(
            content_type.is_some_and(|value| value.as_bytes().starts_with(b"application/json")),
            "{method} {uri}: content type"
        );
        if method == "HEAD" {
            continue;
        }
        let body = to_bytes(resp.into_body(), 1024 * 1024).await.unwrap();
        let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(json["error"], "invalid_request", "{method} {uri}");
        assert!(json["request_id"].is_string(), "{method} {uri}");
    }
}

#[tokio::test]
async fn put_allows_body_at_exact_limit() {
    let resp = app_with_max_body_size(4)
        .oneshot(authed_request(
            "PUT",
            format!("/api/v1/knowledgebases/{KB}/exact.md"),
            Body::from("1234"),
        ))
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::CREATED);
}

// ─── HEAD ETag and conditionals ──────────────────────────────────────────────

#[tokio::test]
async fn head_returns_etag() {
    let body = "x".repeat(100);
    let a = app();
    assert_eq!(
        put_text(a.clone(), KB, "head-etag.txt", &body).await,
        StatusCode::CREATED
    );

    let resp = a
        .oneshot(authed_request(
            "HEAD",
            format!("/api/v1/knowledgebases/{KB}/head-etag.txt"),
            Body::empty(),
        ))
        .await
        .unwrap();

    assert_eq!(resp.status(), StatusCode::OK);
    assert!(
        resp.headers().get("etag").is_some(),
        "HEAD must return ETag header"
    );
    assert_eq!(resp.headers().get("content-length").unwrap(), "100");
    let body_bytes = to_bytes(resp.into_body(), 1024).await.unwrap();
    assert_eq!(body_bytes.len(), 0, "HEAD must return empty body");
}

#[tokio::test]
async fn head_ignores_range() {
    let body = "x".repeat(100);
    let a = app();
    assert_eq!(
        put_text(a.clone(), KB, "head-range.txt", &body).await,
        StatusCode::CREATED
    );

    let resp = a
        .oneshot(
            Request::builder()
                .method("HEAD")
                .uri(format!("/api/v1/knowledgebases/{KB}/head-range.txt"))
                .header(auth().0, auth().1)
                .header("range", "bytes=0-9")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(
        resp.status(),
        StatusCode::OK,
        "Range header must be ignored on HEAD"
    );
    assert_eq!(resp.headers().get("content-length").unwrap(), "100");
    assert!(
        resp.headers().get("content-range").is_none(),
        "HEAD must not emit Content-Range"
    );
}

#[tokio::test]
async fn head_if_none_match_304() {
    let a = app();
    assert_eq!(
        put_text(a.clone(), KB, "head-304.txt", "cached content").await,
        StatusCode::CREATED
    );

    let head_resp = a
        .clone()
        .oneshot(authed_request(
            "HEAD",
            format!("/api/v1/knowledgebases/{KB}/head-304.txt"),
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(head_resp.status(), StatusCode::OK);
    let etag = head_resp
        .headers()
        .get("etag")
        .expect("ETag must be present")
        .to_str()
        .unwrap()
        .to_string();

    let resp = a
        .oneshot(
            Request::builder()
                .method("HEAD")
                .uri(format!("/api/v1/knowledgebases/{KB}/head-304.txt"))
                .header(auth().0, auth().1)
                .header("if-none-match", &etag)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(resp.status(), StatusCode::NOT_MODIFIED);
    assert_eq!(resp.headers()["etag"], etag.as_str());
    let body_bytes = to_bytes(resp.into_body(), 1024).await.unwrap();
    assert_eq!(body_bytes.len(), 0, "304 must return empty body");
}

#[tokio::test]
async fn head_if_match_412() {
    let a = app();
    assert_eq!(
        put_text(a.clone(), KB, "head-412.txt", "some content").await,
        StatusCode::CREATED
    );

    let resp = a
        .oneshot(
            Request::builder()
                .method("HEAD")
                .uri(format!("/api/v1/knowledgebases/{KB}/head-412.txt"))
                .header(auth().0, auth().1)
                .header("if-match", "\"wrong-etag\"")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();

    assert_eq!(resp.status(), StatusCode::PRECONDITION_FAILED);
}

// ─── M3 Cross-Cutting Scenarios ──────────────────────────────────────────────

/// End-to-end round trip: PUT → GET → 304 → conditional PUT → GET (new) → conditional DELETE → 404.
#[allow(clippy::too_many_lines)]
#[tokio::test]
async fn m3_round_trip() {
    let a = app();

    // Step 1: PUT object, capture ETag E1
    let put_resp = a
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/v1/knowledgebases/{KB}/round-trip.md"))
                .header(auth().0, auth().1)
                .body(Body::from("first body"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(put_resp.status(), StatusCode::CREATED);
    let e1 = put_resp
        .headers()
        .get("etag")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert_ne!(e1.len(), 0);

    // Step 2: GET → 200, correct body, ETag == E1
    let get_resp = a
        .clone()
        .oneshot(authed_request(
            "GET",
            format!("/api/v1/knowledgebases/{KB}/round-trip.md"),
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(get_resp.status(), StatusCode::OK);
    assert_eq!(
        get_resp.headers().get("etag").unwrap().to_str().unwrap(),
        e1
    );
    let body = to_bytes(get_resp.into_body(), 1024).await.unwrap();
    assert_eq!(&body[..], b"first body");

    // Step 3: GET with If-None-Match: E1 → 304
    let resp = a
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/knowledgebases/{KB}/round-trip.md"))
                .header(auth().0, auth().1)
                .header("if-none-match", &e1)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::NOT_MODIFIED);

    // Step 4: conditional PUT with If-Match: E1 + new body → 201, new ETag E2
    let second_put_resp = a
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/v1/knowledgebases/{KB}/round-trip.md"))
                .header(auth().0, auth().1)
                .header("if-match", &e1)
                .body(Body::from("second body"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(second_put_resp.status(), StatusCode::NO_CONTENT);
    let e2 = second_put_resp
        .headers()
        .get("etag")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert_ne!(e2, e1, "ETag must change when content changes");

    // Step 5: GET → 200, new body, ETag == E2
    let get2_resp = a
        .clone()
        .oneshot(authed_request(
            "GET",
            format!("/api/v1/knowledgebases/{KB}/round-trip.md"),
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(get2_resp.status(), StatusCode::OK);
    assert_eq!(
        get2_resp.headers().get("etag").unwrap().to_str().unwrap(),
        e2
    );
    let body2 = to_bytes(get2_resp.into_body(), 1024).await.unwrap();
    assert_eq!(&body2[..], b"second body");

    // Step 6: conditional DELETE with If-Match: E2 → 204
    let del_resp = a
        .clone()
        .oneshot(
            Request::builder()
                .method("DELETE")
                .uri(format!("/api/v1/knowledgebases/{KB}/round-trip.md"))
                .header(auth().0, auth().1)
                .header("if-match", &e2)
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(del_resp.status(), StatusCode::NO_CONTENT);

    // Step 7: GET → 404
    let get3_resp = a
        .oneshot(authed_request(
            "GET",
            format!("/api/v1/knowledgebases/{KB}/round-trip.md"),
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(get3_resp.status(), StatusCode::NOT_FOUND);
}

/// Precondition precedence: If-Match passes but If-None-Match: * fires because object exists.
#[tokio::test]
async fn m3_precondition_precedence() {
    let a = app();

    let put_resp = a
        .clone()
        .oneshot(authed_request(
            "PUT",
            format!("/api/v1/knowledgebases/{KB}/prec-precedence.md"),
            Body::from("data"),
        ))
        .await
        .unwrap();
    assert_eq!(put_resp.status(), StatusCode::CREATED);
    let e = put_resp
        .headers()
        .get("etag")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();

    // If-Match: E (would pass alone), but If-None-Match: * fires because object exists → 412
    let resp = a
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/v1/knowledgebases/{KB}/prec-precedence.md"))
                .header(auth().0, auth().1)
                .header("if-match", &e)
                .header("if-none-match", "*")
                .body(Body::from("new data"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::PRECONDITION_FAILED,
        "If-None-Match: * must fire because object exists, even when If-Match passes"
    );
}

/// Multi-ETag If-Match list: wrong list → 412; list containing the current `ETag` → 201.
#[tokio::test]
async fn m3_multi_etag_if_match() {
    let a = app();

    let put_resp = a
        .clone()
        .oneshot(authed_request(
            "PUT",
            format!("/api/v1/knowledgebases/{KB}/multi-etag.md"),
            Body::from("content"),
        ))
        .await
        .unwrap();
    assert_eq!(put_resp.status(), StatusCode::CREATED);
    let e = put_resp
        .headers()
        .get("etag")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();

    // If-Match list containing no matching ETag → 412
    let resp_wrong = a
        .clone()
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/v1/knowledgebases/{KB}/multi-etag.md"))
                .header(auth().0, auth().1)
                .header("if-match", "\"wrong1\", \"wrong2\"")
                .body(Body::from("rejected"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        resp_wrong.status(),
        StatusCode::PRECONDITION_FAILED,
        "If-Match list with no matching ETag must return 412"
    );

    // If-Match list that includes the actual ETag → 201
    let if_match_with_e = format!("\"wrong1\", {e}, \"wrong2\"");
    let resp_ok = a
        .oneshot(
            Request::builder()
                .method("PUT")
                .uri(format!("/api/v1/knowledgebases/{KB}/multi-etag.md"))
                .header(auth().0, auth().1)
                .header("if-match", if_match_with_e.as_str())
                .body(Body::from("accepted"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        resp_ok.status(),
        StatusCode::NO_CONTENT,
        "If-Match list containing the current ETag must succeed"
    );
}

/// Zero-byte object: PUT 0 bytes, then Range: bytes=0-0 → 416 with Content-Range: bytes */0.
#[tokio::test]
async fn m3_zero_byte_object_range_416() {
    let a = app();
    assert_eq!(
        put_text(a.clone(), KB, "zero-byte.bin", "").await,
        StatusCode::CREATED
    );

    let resp = a
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/knowledgebases/{KB}/zero-byte.bin"))
                .header(auth().0, auth().1)
                .header("range", "bytes=0-0")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(
        resp.headers().get("content-range").unwrap(),
        "bytes */0",
        "Content-Range must reflect zero-byte object"
    );
}

/// Suffix range larger than object → 206 with full body (clamped to object size).
#[tokio::test]
async fn m3_suffix_range_clamped_206() {
    let a = app();
    let content = "hello world 12345 xxxxx"; // exactly 23 bytes
    let n = content.len();
    assert_eq!(
        put_text(a.clone(), KB, "suffix-clamp.bin", content).await,
        StatusCode::CREATED
    );

    let resp = a
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/knowledgebases/{KB}/suffix-clamp.bin"))
                .header(auth().0, auth().1)
                .header("range", "bytes=-9999")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        resp.headers().get("content-range").unwrap(),
        &format!("bytes 0-{}/{}", n - 1, n),
        "suffix range larger than object must be clamped to full range"
    );
    let body = to_bytes(resp.into_body(), 1024).await.unwrap();
    assert_eq!(
        body.len(),
        n,
        "clamped suffix range must return the full object body"
    );
}

/// Range where start > end → 400 `malformed_range`: RFC 9110 §14.1.1 calls a
/// reversed byte-range-spec invalid, not unsatisfiable, and `lines=` agrees.
#[tokio::test]
async fn m3_range_start_gt_end() {
    let a = app();
    let body = "x".repeat(100);
    assert_eq!(
        put_text(a.clone(), KB, "range-inverted.bin", &body).await,
        StatusCode::CREATED
    );

    let resp = a
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/knowledgebases/{KB}/range-inverted.bin"))
                .header(auth().0, auth().1)
                .header("range", "bytes=50-10")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(
        resp.status(),
        StatusCode::BAD_REQUEST,
        "bytes=50-10 (start > end) must return 400"
    );
    assert!(resp.headers().get("content-range").is_none());
    let body = to_bytes(resp.into_body(), 64 * 1024).await.unwrap();
    let json: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(json["error"], "malformed_range");
    let message = json["message"].as_str().unwrap();
    assert!(message.contains("invalid range spec: 50-10"), "{message}");
}

/// PUT `ETag` is consistent across GET and HEAD responses.
#[tokio::test]
async fn m3_etag_round_trip() {
    let a = app();

    let put_resp = a
        .clone()
        .oneshot(authed_request(
            "PUT",
            format!("/api/v1/knowledgebases/{KB}/etag-rt.md"),
            Body::from("etag round trip content"),
        ))
        .await
        .unwrap();
    assert_eq!(put_resp.status(), StatusCode::CREATED);
    let put_etag = put_resp
        .headers()
        .get("etag")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();

    // GET ETag must match PUT ETag
    let get_resp = a
        .clone()
        .oneshot(authed_request(
            "GET",
            format!("/api/v1/knowledgebases/{KB}/etag-rt.md"),
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(get_resp.status(), StatusCode::OK);
    let get_etag = get_resp
        .headers()
        .get("etag")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert_eq!(get_etag, put_etag, "GET ETag must match PUT ETag");

    // HEAD ETag must also match
    let head_resp = a
        .oneshot(authed_request(
            "HEAD",
            format!("/api/v1/knowledgebases/{KB}/etag-rt.md"),
            Body::empty(),
        ))
        .await
        .unwrap();
    assert_eq!(head_resp.status(), StatusCode::OK);
    let head_etag = head_resp
        .headers()
        .get("etag")
        .unwrap()
        .to_str()
        .unwrap()
        .to_string();
    assert_eq!(head_etag, put_etag, "HEAD ETag must match PUT ETag");
}

/// Malformed HTTP-date in If-Unmodified-Since must not panic; any valid HTTP status is acceptable.
#[tokio::test]
async fn m3_malformed_date_if_unmodified_since() {
    let a = app();
    assert_eq!(
        put_text(a.clone(), KB, "bad-date.md", "data").await,
        StatusCode::CREATED
    );

    let resp = a
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/knowledgebases/{KB}/bad-date.md"))
                .header(auth().0, auth().1)
                .header("if-unmodified-since", "not-a-valid-http-date")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    let status = resp.status().as_u16();
    assert!(
        (200..600).contains(&status),
        "malformed If-Unmodified-Since must not panic; got {status}"
    );
}

// ─── Cursor / Pagination ─────────────────────────────────────────────────────

/// AC5: HTTP API accepts `?cursor=` and returns next pages; last page has `"next_cursor": null`.
#[tokio::test]
async fn list_route_cursor_round_trip() {
    let a = app();
    for i in 0..5 {
        assert_eq!(
            put_text(
                a.clone(),
                KB,
                &format!("cursor-p{i}.md"),
                &format!("body {i}")
            )
            .await,
            StatusCode::CREATED
        );
    }

    let mut all_keys: Vec<String> = Vec::new();
    let mut cursor: Option<String> = None;

    let last = loop {
        let uri = match &cursor {
            Some(c) => format!("/api/v1/knowledgebases/{KB}?limit=2&cursor={c}"),
            None => format!("/api/v1/knowledgebases/{KB}?limit=2"),
        };
        let resp = a
            .clone()
            .oneshot(authed_request("GET", uri, Body::empty()))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let json = response_json(resp).await;

        for obj in json["objects"].as_array().unwrap() {
            all_keys.push(obj["key"].as_str().unwrap().to_string());
        }
        cursor = json["next_cursor"].as_str().map(ToString::to_string);
        if cursor.is_none() {
            break json;
        }
    };

    assert_eq!(
        all_keys.len(),
        5,
        "expected 5 total objects across all pages"
    );
    assert!(
        last["next_cursor"].is_null(),
        "last page must have next_cursor: null, got: {:?}",
        last["next_cursor"]
    );
}

#[tokio::test]
async fn an_object_modified_past_year_9999_is_served_without_last_modified() {
    // Given — an mtime `httpdate` cannot format, as a hand-set `fs` mtime can be.
    let storage = Arc::new(InMemoryStorage::with_kbs(declared_kbs().values()));
    storage.seed(KB, "far.md", "# far\n", None, None).await;
    storage
        .set_last_modified(
            KB,
            "far.md",
            // 300_000_000_000 s after the epoch, around year 11476.
            std::time::UNIX_EPOCH + std::time::Duration::from_mins(5_000_000_000),
        )
        .await;
    let a = app_over(storage, 1024, None, ready_receiver());

    for method in ["GET", "HEAD"] {
        // When
        let resp = a
            .clone()
            .oneshot(authed_request(
                method,
                format!("/api/v1/knowledgebases/{KB}/far.md"),
                Body::empty(),
            ))
            .await
            .unwrap();

        // Then — answered, with the unformattable date left out rather than a panic.
        assert_eq!(resp.status(), StatusCode::OK, "{method}");
        assert!(resp.headers().get(header::ETAG).is_some(), "{method}");
        assert!(
            resp.headers().get(header::LAST_MODIFIED).is_none(),
            "{method}"
        );
    }
}

/// A body that cannot be read — the client reset mid-upload — is not "too
/// large": only a body over the limit answers `413` (#452).
#[tokio::test]
async fn an_unreadable_body_is_not_payload_too_large() {
    let app = app_over(
        Arc::new(InMemoryStorage::with_kbs(declared_kbs().values())),
        1024,
        None,
        ready_receiver(),
    );
    let reset = futures::stream::iter([
        Ok(bytes::Bytes::from_static(b"half a note")),
        Err(std::io::Error::new(
            std::io::ErrorKind::ConnectionReset,
            "client went away",
        )),
    ]);

    let response = app
        .clone()
        .oneshot(authed_request(
            "PUT",
            format!("/api/v1/knowledgebases/{KB}/reset.md"),
            Body::from_stream(reset),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);

    // A body that really is over the limit, sent without a Content-Length,
    // still is.
    let oversize = futures::stream::iter([Ok::<_, std::io::Error>(bytes::Bytes::from(vec![
        b'x';
        4096
    ]))]);
    let response = app
        .oneshot(authed_request(
            "PUT",
            format!("/api/v1/knowledgebases/{KB}/big.md"),
            Body::from_stream(oversize),
        ))
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
}

/// `replace` answers with the size of the version it wrote, never with a second
/// lookup's: a write landing in between would pair this version's `ETag` with
/// another version's size (#443).
#[tokio::test]
async fn replace_reports_the_size_of_the_version_it_wrote() {
    use notedthat_core::testing::{ScriptedStorage, StorageOp};

    // Given: a 12-byte note, and a concurrent writer that replaces it with
    // 300 bytes the moment `replace`'s own write lands.
    let storage = ScriptedStorage::with_kbs(declared_kbs().values());
    storage
        .inner()
        .seed(KB, "race.md", "hello, world", None, None)
        .await;
    storage.after(StorageOp::PutObject, |store| async move {
        store.seed(KB, "race.md", "x".repeat(300), None, None).await;
    });
    let app = app_over(Arc::new(storage), 1024, None, ready_receiver());

    // When
    let mut request = authed_request(
        "POST",
        format!("/api/v1/knowledgebases/{KB}/replace/race.md"),
        Body::from(r#"{"old_string":"world","new_string":"there"}"#),
    );
    request.headers_mut().insert(
        "if-match",
        notedthat_api_http::testing::compute_etag(b"hello, world")
            .parse()
            .unwrap(),
    );
    let response = app.oneshot(request).await.unwrap();

    // Then: "hello, there" is 12 bytes; 300 is the other writer's version.
    assert_eq!(response.status(), StatusCode::OK);
    let body: serde_json::Value =
        serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await.unwrap()).unwrap();
    assert_eq!(body["total_bytes"], 12, "{body}");
    assert_eq!(body["match_count"], 1, "{body}");
}

/// The charset label comes from the bytes, decided when they are written:
/// `charset=utf-8` exactly when the body is UTF-8 (#483, keeping #233).
#[tokio::test]
async fn the_charset_label_follows_the_written_bytes() {
    let app = app();
    let put = |path: &'static str, content_type: &'static str, body: &'static [u8]| {
        let app = app.clone();
        async move {
            let mut request = authed_request(
                "PUT",
                format!("/api/v1/knowledgebases/{KB}/{path}"),
                Body::from(body),
            );
            request
                .headers_mut()
                .insert(header::CONTENT_TYPE, content_type.parse().unwrap());
            let status = app.oneshot(request).await.unwrap().status();
            assert!(status.is_success(), "PUT {path}: {status}");
        }
    };
    let served = |method: &'static str, path: &'static str| {
        let app = app.clone();
        async move {
            let response = app
                .oneshot(authed_request(
                    method,
                    format!("/api/v1/knowledgebases/{KB}/{path}"),
                    Body::empty(),
                ))
                .await
                .unwrap();
            response.headers()[header::CONTENT_TYPE]
                .to_str()
                .unwrap()
                .to_owned()
        }
    };

    // Latin-1, under a bare textual type: no UTF-8 claim on either read.
    put("latin1.csv", "text/csv", b"caf\xe9\n").await;
    for method in ["GET", "HEAD"] {
        assert_eq!(served(method, "latin1.csv").await, "text/csv", "{method}");
    }
    // UTF-8 under a bare textual type is labelled, as #233 asked.
    put("note.md", "text/markdown", "café\n".as_bytes()).await;
    for method in ["GET", "HEAD"] {
        assert_eq!(
            served(method, "note.md").await,
            "text/markdown; charset=utf-8",
            "{method}"
        );
    }
    // A charset the caller stated is kept.
    put("old.txt", "text/plain; charset=iso-8859-1", b"caf\xe9").await;
    assert_eq!(
        served("GET", "old.txt").await,
        "text/plain; charset=iso-8859-1"
    );
    // Binary types are never labelled.
    put("blob.bin", "application/octet-stream", b"\xff\xfe").await;
    assert_eq!(served("GET", "blob.bin").await, "application/octet-stream");
}

/// A cursor is the client's own input: a garbage or stale one is `400`, not
/// `503` with `Retry-After`, which would tell the client to send the same bad
/// request again and count as the backend being down (#447).
#[tokio::test]
async fn a_bad_cursor_is_the_clients_mistake() {
    let response = app()
        .oneshot(authed_request(
            "GET",
            format!("/api/v1/knowledgebases/{KB}?cursor=not-a-cursor"),
            Body::empty(),
        ))
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(response.headers().get(header::RETRY_AFTER).is_none());
    let body: serde_json::Value =
        serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await.unwrap()).unwrap();
    assert_eq!(body["error"], "invalid_request", "{body}");
    assert!(
        body["request_id"].as_str().is_some_and(|id| !id.is_empty()),
        "the standard error envelope carries a request id: {body}"
    );
}

// ─── Unreadable or repeated precondition headers (#585) ─────────────────────

/// A validator with a byte outside visible ASCII: well-formed HTTP, but no `ETag`.
const UNREADABLE: &[u8] = b"\"stale-\xff\"";

fn unreadable() -> header::HeaderValue {
    header::HeaderValue::from_bytes(UNREADABLE).expect("bytes 0x80-0xFF are a valid value")
}

async fn get_text(app: axum::Router, path: &str) -> (StatusCode, String) {
    let resp = app
        .oneshot(authed_request(
            "GET",
            format!("/api/v1/knowledgebases/{KB}/{path}"),
            Body::empty(),
        ))
        .await
        .unwrap();
    let status = resp.status();
    let body = to_bytes(resp.into_body(), 64 * 1024).await.unwrap();
    (status, String::from_utf8(body.to_vec()).unwrap())
}

/// Send `method` to `path` with the extra header lines `headers`.
async fn send_with_headers(
    app: axum::Router,
    method: &str,
    path: &str,
    headers: Vec<(header::HeaderName, header::HeaderValue)>,
    body: &str,
) -> axum::response::Response {
    let mut request = Request::builder()
        .method(method)
        .uri(format!("/api/v1/knowledgebases/{KB}/{path}"))
        .header(auth().0, auth().1);
    for (name, value) in headers {
        request = request.header(name, value);
    }
    app.oneshot(request.body(Body::from(body.to_owned())).unwrap())
        .await
        .unwrap()
}

#[tokio::test]
async fn an_unreadable_if_match_is_refused_not_dropped() {
    for method in ["PUT", "DELETE"] {
        let a = app();
        assert_eq!(
            put_text(a.clone(), KB, "guarded.md", "v1").await,
            StatusCode::CREATED
        );
        let resp = send_with_headers(
            a.clone(),
            method,
            "guarded.md",
            vec![(header::IF_MATCH, unreadable())],
            "v2-should-not-land",
        )
        .await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{method}");
        assert_eq!(response_json(resp).await["error"], "invalid_request");
        assert_eq!(
            get_text(a, "guarded.md").await,
            (StatusCode::OK, "v1".to_string()),
            "{method}"
        );
    }
}

#[tokio::test]
async fn a_repeated_if_match_is_refused() {
    let a = app();
    assert_eq!(
        put_text(a.clone(), KB, "guarded.md", "v1").await,
        StatusCode::CREATED
    );
    let resp = send_with_headers(
        a.clone(),
        "PUT",
        "guarded.md",
        vec![
            (
                header::IF_MATCH,
                header::HeaderValue::from_static("\"stale\""),
            ),
            (header::IF_MATCH, header::HeaderValue::from_static("*")),
        ],
        "v2-should-not-land",
    )
    .await;
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        get_text(a, "guarded.md").await,
        (StatusCode::OK, "v1".to_string())
    );
}

#[tokio::test]
async fn an_unreadable_if_none_match_on_get_is_refused() {
    let a = app();
    assert_eq!(
        put_text(a.clone(), KB, "read.md", "v1").await,
        StatusCode::CREATED
    );
    let resp = send_with_headers(
        a,
        "GET",
        "read.md",
        vec![(header::IF_NONE_MATCH, unreadable())],
        "",
    )
    .await;
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
}

/// RFC 6585 §3: a missing `If-Match` is `428` whatever else is wrong.
#[tokio::test]
async fn a_missing_if_match_stays_428_beside_an_unreadable_if_none_match() {
    let cases = [
        ("PATCH", "pre.md", Some("bytes 0-0/*"), "X"),
        (
            "POST",
            "replace/pre.md",
            None,
            r#"{"old_string":"v1","new_string":"v2"}"#,
        ),
    ];
    for (method, path, content_range, body) in cases {
        let a = app();
        assert_eq!(
            put_text(a.clone(), KB, "pre.md", "v1").await,
            StatusCode::CREATED
        );
        let mut headers = vec![(header::IF_NONE_MATCH, unreadable())];
        match content_range {
            Some(range) => headers.push((
                header::CONTENT_RANGE,
                header::HeaderValue::from_static(range),
            )),
            None => headers.push((
                header::CONTENT_TYPE,
                header::HeaderValue::from_static("application/json"),
            )),
        }
        let resp = send_with_headers(a, method, path, headers, body).await;
        assert_eq!(resp.status(), StatusCode::PRECONDITION_REQUIRED, "{method}");
    }
}

/// A declared oversize body is `413` before an unreadable `If-Match` is looked at.
#[tokio::test]
async fn an_oversized_declared_body_stays_413_beside_an_unreadable_if_match() {
    for (method, path, content_length) in [
        ("PATCH", "too-big.md", "5"),
        ("POST", "replace/too-big.md", "5000"),
        ("PUT", "too-big.md", "5"),
    ] {
        let resp = send_with_headers(
            app_with_max_body_size(4),
            method,
            path,
            vec![
                (header::IF_MATCH, unreadable()),
                (
                    header::CONTENT_LENGTH,
                    header::HeaderValue::from_static(content_length),
                ),
            ],
            "x",
        )
        .await;
        assert_eq!(resp.status(), StatusCode::PAYLOAD_TOO_LARGE, "{method}");
    }
}
