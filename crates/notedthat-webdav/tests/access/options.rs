use notedthat_core::{Verb, Who};
use std::collections::BTreeMap;
use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use notedthat_webdav::router::build_router;
use tower::ServiceExt;

use super::fixture::{ALICE_TOKEN, policy, request, state_with_policies};
use super::storage::memory_storage;

#[tokio::test]
async fn anonymous_options_advertises_only_capability_methods() {
    // Given
    let storage = Arc::new(memory_storage([]).await);
    let app = build_router(state_with_policies(
        storage,
        BTreeMap::from([
            (
                "discoverable".to_string(),
                policy(Who::Anyone, &[Verb::List]),
            ),
            ("private".to_string(), policy(Who::Anyone, &[Verb::Read])),
        ]),
    ));

    // When
    let root = app
        .clone()
        .oneshot(request("OPTIONS", "/"))
        .await
        .expect("root options");
    let browse = app
        .clone()
        .oneshot(request("OPTIONS", "/discoverable/folder"))
        .await
        .expect("browse options");
    let content = app
        .oneshot(request("OPTIONS", "/private/file.md"))
        .await
        .expect("content options");

    // Then
    assert_eq!(root.status(), StatusCode::NO_CONTENT);
    // `discoverable` grants `list`, which makes it visible, which makes the
    // root collection listable. Under the capability model this needed a
    // separate `discover` grant; visibility is now derived from holding one.
    assert_eq!(
        root.headers().get("allow").expect("Allow"),
        "OPTIONS, PROPFIND"
    );
    assert_eq!(
        browse.headers().get("allow").expect("Allow"),
        "OPTIONS, PROPFIND"
    );
    assert_eq!(
        content.headers().get("allow").expect("Allow"),
        "OPTIONS, GET, HEAD"
    );
}

#[tokio::test]
async fn anonymous_options_rejects_private_targets_and_private_root() {
    // Given
    let storage = Arc::new(memory_storage([]).await);
    let private_app = build_router(state_with_policies(Arc::clone(&storage), BTreeMap::new()));
    let mixed_app = build_router(state_with_policies(
        storage,
        BTreeMap::from([(
            "discoverable".to_string(),
            policy(Who::Anyone, &[Verb::Search]),
        )]),
    ));

    // When
    let private_root = private_app
        .oneshot(request("OPTIONS", "/"))
        .await
        .expect("private root options");
    let private_kb = mixed_app
        .oneshot(request("OPTIONS", "/private/file.md"))
        .await
        .expect("private KB options");

    // Then
    assert_eq!(private_root.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(private_kb.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn anonymous_content_preserves_range_and_conditional_responses() {
    // Given
    let storage = Arc::new(memory_storage([("private", "private.md")]).await);
    let app = build_router(state_with_policies(
        storage,
        BTreeMap::from([("private".to_string(), policy(Who::Anyone, &[Verb::Read]))]),
    ));

    // When
    let range = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/webdav/private/private.md")
                .header("Range", "bytes=0-2")
                .body(Body::empty())
                .expect("valid request"),
        )
        .await
        .expect("range response");
    let conditional = app
        .oneshot(
            Request::builder()
                .uri("/webdav/private/private.md")
                .header("If-None-Match", "\"private.md\"")
                .body(Body::empty())
                .expect("valid request"),
        )
        .await
        .expect("conditional response");

    // Then
    assert_eq!(range.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(conditional.status(), StatusCode::NOT_MODIFIED);
}

/// `Allow` for a signed-in caller names the write methods their grants cover,
/// and only those (#453).
#[tokio::test]
async fn signed_in_options_advertises_the_write_methods_the_caller_holds() {
    // Given: one knowledge base per grant
    let storage = Arc::new(memory_storage([]).await);
    let app = build_router(state_with_policies(
        storage,
        BTreeMap::from([
            (
                "discoverable".to_string(),
                policy(Who::SignedIn, &[Verb::Read, Verb::Write, Verb::Delete]),
            ),
            (
                "private".to_string(),
                policy(Who::SignedIn, &[Verb::Read, Verb::Write]),
            ),
        ]),
    ));
    let allow_of = |uri: &'static str| {
        let app = app.clone();
        async move {
            let mut request = request("OPTIONS", uri);
            request.headers_mut().insert(
                "authorization",
                format!("Bearer {ALICE_TOKEN}").parse().expect("header"),
            );
            let response = app.oneshot(request).await.expect("options");
            assert_eq!(response.status(), StatusCode::NO_CONTENT, "{uri}");
            response.headers()["allow"]
                .to_str()
                .expect("Allow text")
                .to_owned()
        }
    };

    // When
    let write_and_delete = allow_of("/discoverable/file.md").await;
    let write_only = allow_of("/private/file.md").await;
    let root = allow_of("/").await;

    // Then
    assert_eq!(
        write_and_delete,
        "OPTIONS, GET, HEAD, PUT, PROPPATCH, MKCOL, COPY, DELETE, MOVE"
    );
    assert_eq!(
        write_only,
        "OPTIONS, GET, HEAD, PUT, PROPPATCH, MKCOL, COPY"
    );
    // The root is a collection that holds no bytes: nothing to write there.
    assert_eq!(root, "OPTIONS, PROPFIND");
}

#[tokio::test]
async fn a_read_only_grant_advertises_no_write_method() {
    // Given
    let storage = Arc::new(memory_storage([]).await);
    let app = build_router(state_with_policies(
        storage,
        BTreeMap::from([(
            "private".to_string(),
            policy(Who::SignedIn, &[Verb::Read, Verb::List]),
        )]),
    ));
    let mut request = request("OPTIONS", "/private/file.md");
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {ALICE_TOKEN}").parse().expect("header"),
    );

    // When
    let response = app.oneshot(request).await.expect("options");

    // Then
    assert_eq!(
        response.headers().get("allow").expect("Allow"),
        "OPTIONS, GET, HEAD, PROPFIND"
    );
}

/// `delete` without `write` advertises `DELETE` alone: `MOVE` needs both.
#[tokio::test]
async fn a_delete_grant_without_write_advertises_delete_but_not_move() {
    // Given
    let storage = Arc::new(memory_storage([]).await);
    let app = build_router(state_with_policies(
        storage,
        BTreeMap::from([(
            "private".to_string(),
            policy(Who::SignedIn, &[Verb::Read, Verb::Delete]),
        )]),
    ));
    let mut request = request("OPTIONS", "/private/file.md");
    request.headers_mut().insert(
        "authorization",
        format!("Bearer {ALICE_TOKEN}").parse().expect("header"),
    );

    // When
    let response = app.oneshot(request).await.expect("options");

    // Then
    assert_eq!(
        response.headers().get("allow").expect("Allow"),
        "OPTIONS, GET, HEAD, DELETE"
    );
}

/// The `405` for `LOCK` and `UNLOCK` carries the caller's own `Allow`, not
/// every method the surface implements.
#[tokio::test]
async fn a_refused_lock_or_unlock_advertises_the_methods_the_caller_holds() {
    // Given: both methods need `write` to get past the access check
    let storage = Arc::new(memory_storage([]).await);
    let app = build_router(state_with_policies(
        storage,
        BTreeMap::from([(
            "private".to_string(),
            policy(Who::SignedIn, &[Verb::Read, Verb::Write]),
        )]),
    ));

    for method in ["LOCK", "UNLOCK"] {
        let mut request = request(method, "/private/file.md");
        request.headers_mut().insert(
            "authorization",
            format!("Bearer {ALICE_TOKEN}").parse().expect("header"),
        );

        // When
        let response = app.clone().oneshot(request).await.expect("response");

        // Then
        assert_eq!(
            response.status(),
            StatusCode::METHOD_NOT_ALLOWED,
            "{method}"
        );
        assert_eq!(
            response.headers().get("allow").expect("Allow"),
            "OPTIONS, GET, HEAD, PUT, PROPPATCH, MKCOL, COPY",
            "{method}"
        );
    }
}
