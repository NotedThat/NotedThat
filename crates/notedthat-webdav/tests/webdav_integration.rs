//! Integration tests for the `WebDAV` surface against an in-memory `Storage`.
//!
//! These used to run against a `SeaweedFS` testcontainer started fresh for each
//! test — twenty-one container boots for twenty-one tests. The subject here is
//! the `WebDAV` surface (routing, method semantics, conditional requests, COPY
//! and MOVE, listing), not the S3 wire protocol, so the backend is
//! `InMemoryStorage`, which implements the same `Storage` contract with the same
//! `ETag`, conditional and range semantics. Every assertion below is unchanged.
//!
//! Because nothing here needs Docker any more, these are ordinary tests rather
//! than `#[ignore]` ones, and run in the normal `cargo test` pass.
//!
//! Run with: cargo test -p notedthat-webdav --test `webdav_integration`

#![allow(missing_docs)]

use axum::http::StatusCode;
use base64::Engine as _;
use notedthat_core::{KbSlug, Storage, testing::InMemoryStorage};
use notedthat_webdav::{router::build_router, state::WebDavState};
use std::{collections::BTreeMap, sync::Arc};

// ---------------------------------------------------------------------------
// Test helpers
// ---------------------------------------------------------------------------

async fn start_webdav_server() -> (tokio::task::JoinHandle<()>, String, String, String) {
    let storage = Arc::new(InMemoryStorage::default());

    let kb_notes = KbSlug::try_new("notes").unwrap();
    storage
        .ensure_bucket(&kb_notes)
        .await
        .expect("ensure_bucket for notes");

    let (tx, _rx) = notedthat_indexer::index_queue(100);

    let mut declared_kbs = BTreeMap::new();
    declared_kbs.insert("notes".to_string(), KbSlug::try_new("notes").unwrap());
    declared_kbs.insert("scratch".to_string(), KbSlug::try_new("scratch").unwrap());

    let username = "test-user".to_string();
    let password = "test-pass".to_string();

    let state = WebDavState {
        authenticator: Arc::new(
            notedthat_core::Authenticator::new("test-service-token")
                .with_basic(username.clone(), password.clone()),
        ),
        storage: storage as Arc<dyn notedthat_core::Storage>,
        staging_config: notedthat_core::StagingConfig::default(),
        access_policies: Arc::new(notedthat_core::signed_in_policies(&declared_kbs)),
        declared_kbs: Arc::new(declared_kbs),
        indexer_tx: tx.clone(),
        events: None,
        index_health: Arc::new(notedthat_indexer::IndexHealth::new()),
    };

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    let url = format!("http://{addr}");

    let app = build_router(state);
    let handle = tokio::spawn(async move {
        axum::serve(listener, app).await.expect("serve");
    });

    // Brief pause so axum's accept loop is ready.
    tokio::time::sleep(std::time::Duration::from_millis(100)).await;

    (handle, url, username, password)
}

fn basic_auth(user: &str, pass: &str) -> String {
    let encoded = base64::engine::general_purpose::STANDARD.encode(format!("{user}:{pass}"));
    format!("Basic {encoded}")
}

fn webdav_method(name: &'static [u8]) -> reqwest::Method {
    reqwest::Method::from_bytes(name).expect("valid method name")
}

// ---------------------------------------------------------------------------
// 1. OPTIONS
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_options_returns_dav_1() {
    let (handle, url, username, password) = start_webdav_server().await;

    let client = reqwest::Client::new();
    let resp = client
        .request(reqwest::Method::OPTIONS, format!("{url}/webdav"))
        .header("Authorization", basic_auth(&username, &password))
        .send()
        .await
        .expect("OPTIONS request");

    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    let dav = resp
        .headers()
        .get("dav")
        .expect("DAV header must be present");
    let dav_value = dav.to_str().unwrap();
    assert_eq!(
        dav_value, "1",
        "DAV header must be exactly '1', not '1,2,3'"
    );

    handle.abort();
}

// ---------------------------------------------------------------------------
// 2. Request without auth returns 401
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_request_without_auth_returns_401() {
    let (handle, url, _username, _password) = start_webdav_server().await;

    let client = reqwest::Client::new();
    let resp = client
        .get(format!("{url}/webdav/notes/anything.md"))
        .send()
        .await
        .expect("GET without auth");

    assert_eq!(resp.status(), StatusCode::UNAUTHORIZED);
    assert!(
        resp.headers().contains_key("www-authenticate"),
        "WWW-Authenticate header must be present on 401"
    );

    handle.abort();
}

// ---------------------------------------------------------------------------
// 3. PROPFIND root lists declared KBs
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_propfind_root_lists_kbs() {
    let (handle, url, username, password) = start_webdav_server().await;

    let client = reqwest::Client::new();
    let resp = client
        .request(webdav_method(b"PROPFIND"), format!("{url}/webdav"))
        .header("Authorization", basic_auth(&username, &password))
        .header("Depth", "1")
        .send()
        .await
        .expect("PROPFIND /");

    assert_eq!(resp.status().as_u16(), 207, "expected 207 Multi-Status");
    let body = resp.text().await.expect("body text");
    assert!(
        body.contains("notes"),
        "root PROPFIND response should mention 'notes' KB; body: {body}"
    );

    handle.abort();
}

// ---------------------------------------------------------------------------
// 4. PROPFIND on KB lists objects
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_propfind_kb_lists_objects() {
    let (handle, url, username, password) = start_webdav_server().await;

    let client = reqwest::Client::new();

    // PUT a file so there is something to list.
    let put_resp = client
        .put(format!("{url}/webdav/notes/listed-file.md"))
        .header("Authorization", basic_auth(&username, &password))
        .header("Content-Type", "text/markdown")
        .body("# Listed")
        .send()
        .await
        .expect("PUT listed-file.md");
    assert_eq!(put_resp.status(), StatusCode::CREATED);

    // PROPFIND the KB.
    let resp = client
        .request(webdav_method(b"PROPFIND"), format!("{url}/webdav/notes/"))
        .header("Authorization", basic_auth(&username, &password))
        .header("Depth", "1")
        .send()
        .await
        .expect("PROPFIND /notes/");

    assert_eq!(resp.status().as_u16(), 207, "expected 207 Multi-Status");
    let body = resp.text().await.expect("body text");
    assert!(
        body.contains("listed-file.md"),
        "PROPFIND /notes/ should list 'listed-file.md'; body: {body}"
    );

    handle.abort();
}

// ---------------------------------------------------------------------------
// 5. PROPFIND Depth: infinity → 403 propfind-finite-depth (RFC 4918 §9.1.1)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_propfind_depth_infinity_returns_403() {
    let (handle, url, username, password) = start_webdav_server().await;

    let client = reqwest::Client::new();
    let resp = client
        .request(webdav_method(b"PROPFIND"), format!("{url}/webdav"))
        .header("Authorization", basic_auth(&username, &password))
        .header("Depth", "infinity")
        .send()
        .await
        .expect("PROPFIND Depth: infinity");

    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    let body = resp.text().await.expect("body");
    assert!(body.contains("<D:propfind-finite-depth/>"), "{body}");

    // RFC 4918 §9.1: a PROPFIND without Depth is an infinite one.
    let resp = client
        .request(webdav_method(b"PROPFIND"), format!("{url}/webdav"))
        .header("Authorization", basic_auth(&username, &password))
        .send()
        .await
        .expect("PROPFIND without Depth");
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    handle.abort();
}

#[tokio::test]
async fn test_propfind_of_a_file_ignores_a_missing_or_infinite_depth() {
    // RFC 4918 §10.2: a resource without members ignores Depth, so a file answers
    // as it would at `Depth: 0`. Its folder is still refused.
    let (handle, url, username, password) = start_webdav_server().await;
    let client = reqwest::Client::new();
    client
        .put(format!("{url}/webdav/notes/sub/a.md"))
        .header("Authorization", basic_auth(&username, &password))
        .body("# A")
        .send()
        .await
        .expect("PUT sub/a.md");
    let propfind = |path: &'static str, depth: Option<&'static str>| {
        let request = client
            .request(
                webdav_method(b"PROPFIND"),
                format!("{url}/webdav/notes/{path}"),
            )
            .header("Authorization", basic_auth(&username, &password));
        match depth {
            Some(depth) => request.header("Depth", depth),
            None => request,
        }
        .send()
    };

    for depth in [None, Some("infinity")] {
        let resp = propfind("sub/a.md", depth).await.expect("PROPFIND file");
        assert_eq!(resp.status(), StatusCode::MULTI_STATUS, "{depth:?}");
        let body = resp.text().await.expect("body");
        assert!(body.contains("a.md"), "{body}");

        let resp = propfind("sub/", depth).await.expect("PROPFIND folder");
        assert_eq!(resp.status(), StatusCode::FORBIDDEN, "{depth:?}");

        let resp = propfind("sub", depth)
            .await
            .expect("PROPFIND folder, no slash");
        assert_eq!(resp.status(), StatusCode::FORBIDDEN, "{depth:?}");

        let resp = propfind("absent.md", depth).await.expect("PROPFIND absent");
        assert_eq!(resp.status(), StatusCode::NOT_FOUND, "{depth:?}");
    }

    handle.abort();
}

// ---------------------------------------------------------------------------
// 6. PUT creates object and returns ETag
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_put_creates_object_and_returns_etag() {
    let (handle, url, username, password) = start_webdav_server().await;

    let client = reqwest::Client::new();
    let resp = client
        .put(format!("{url}/webdav/notes/new-object.md"))
        .header("Authorization", basic_auth(&username, &password))
        .header("Content-Type", "text/markdown")
        .body("# Hello WebDAV")
        .send()
        .await
        .expect("PUT new-object.md");

    assert_eq!(resp.status(), StatusCode::CREATED);
    assert!(
        resp.headers().contains_key("etag"),
        "ETag header must be present on 201 response"
    );

    handle.abort();
}

// ---------------------------------------------------------------------------
// 6b. PUT / MOVE onto .notedthat/manifest.json is checked like startup (#98)
// ---------------------------------------------------------------------------

fn manifest(description: &str) -> String {
    serde_json::json!({
        "notedthat_version": "0.7.2",
        "manifest_version": 1,
        "tenant_slug": "default",
        "kb_slug": "notes",
        "display_name": "Notes",
        "description": description,
        "created_at": 1_700_000_000,
        "access": [{ "who": "signed-in", "may": ["list", "read", "write", "delete", "search"] }]
    })
    .to_string()
}

/// The Basic credential is the service token's principal, which alone reaches
/// `.notedthat`, so `WebDAV` is a way to write the manifest — and the check lives
/// in the shared write path, so it refuses here what startup would refuse.
#[tokio::test]
async fn test_put_of_a_manifest_startup_would_refuse_is_400() {
    let (handle, url, username, password) = start_webdav_server().await;
    let client = reqwest::Client::new();

    let resp = client
        .put(format!("{url}/webdav/notes/.notedthat/manifest.json"))
        .header("Authorization", basic_auth(&username, &password))
        .header("Content-Type", "application/json")
        .body(manifest("two\nlines"))
        .send()
        .await
        .expect("PUT a bad manifest");
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let reason = resp.text().await.unwrap();
    assert!(reason.contains("description"), "{reason}");

    let resp = client
        .put(format!("{url}/webdav/notes/.notedthat/manifest.json"))
        .header("Authorization", basic_auth(&username, &password))
        .header("Content-Type", "application/json")
        .body(manifest("Engineering notes and ADRs."))
        .send()
        .await
        .expect("PUT the manifest startup would accept");
    assert_eq!(resp.status(), StatusCode::CREATED);

    handle.abort();
}

#[tokio::test]
async fn test_move_onto_the_manifest_key_is_checked_against_the_source() {
    let (handle, url, username, password) = start_webdav_server().await;
    let client = reqwest::Client::new();

    client
        .put(format!("{url}/webdav/notes/manifest.new.json"))
        .header("Authorization", basic_auth(&username, &password))
        .header("Content-Type", "application/json")
        .body(manifest("two\nlines"))
        .send()
        .await
        .expect("PUT the candidate");

    let resp = client
        .request(
            webdav_method(b"MOVE"),
            format!("{url}/webdav/notes/manifest.new.json"),
        )
        .header("Authorization", basic_auth(&username, &password))
        .header(
            "Destination",
            format!("{url}/webdav/notes/.notedthat/manifest.json"),
        )
        .send()
        .await
        .expect("MOVE onto the manifest key");
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

    // Nothing moved: the source is still there and the manifest is not.
    let source = client
        .get(format!("{url}/webdav/notes/manifest.new.json"))
        .header("Authorization", basic_auth(&username, &password))
        .send()
        .await
        .expect("GET the source");
    assert_eq!(source.status(), StatusCode::OK);
    let manifest = client
        .get(format!("{url}/webdav/notes/.notedthat/manifest.json"))
        .header("Authorization", basic_auth(&username, &password))
        .send()
        .await
        .expect("GET the manifest");
    assert_eq!(manifest.status(), StatusCode::NOT_FOUND);

    handle.abort();
}

// ---------------------------------------------------------------------------
// 7. PUT .md with Content-Type: application/octet-stream → MIME sniff
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_put_md_with_octet_stream_stored_as_text_markdown() {
    let (handle, url, username, password) = start_webdav_server().await;

    let client = reqwest::Client::new();

    // PUT with octet-stream Content-Type for a .md file.
    let put_resp = client
        .put(format!("{url}/webdav/notes/sniff-test.md"))
        .header("Authorization", basic_auth(&username, &password))
        .header("Content-Type", "application/octet-stream")
        .body("# MIME Sniff Test")
        .send()
        .await
        .expect("PUT sniff-test.md");
    assert_eq!(put_resp.status(), StatusCode::CREATED);

    // HEAD to verify the stored Content-Type was sniffed as text/markdown.
    let head_resp = client
        .head(format!("{url}/webdav/notes/sniff-test.md"))
        .header("Authorization", basic_auth(&username, &password))
        .send()
        .await
        .expect("HEAD sniff-test.md");

    assert_eq!(head_resp.status(), StatusCode::OK);
    let content_type = head_resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(
        content_type.contains("text/markdown"),
        "Content-Type after MIME sniff should be text/markdown; got: {content_type}"
    );

    handle.abort();
}

// ---------------------------------------------------------------------------
// 8. PUT 17 MiB body succeeds (the WebDAV router has no body size cap)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_put_17mib_body_succeeds() {
    let (handle, url, username, password) = start_webdav_server().await;

    // 17 MiB > the 16 MiB cap the HTTP API handlers enforce in `read_bounded_body`.
    // The WebDAV router has no body size cap, so this must succeed.
    let body_17mib = vec![b'x'; 17 * 1024 * 1024];

    let client = reqwest::Client::new();
    let resp = client
        .put(format!("{url}/webdav/notes/large-upload.bin"))
        .header("Authorization", basic_auth(&username, &password))
        .header("Content-Type", "application/octet-stream")
        .body(body_17mib)
        .send()
        .await
        .expect("PUT 17 MiB body");

    assert_eq!(
        resp.status(),
        StatusCode::CREATED,
        "17 MiB PUT must return 201 (WebDAV router has no body size cap)"
    );

    handle.abort();
}

// ---------------------------------------------------------------------------
// 9. PUT with wrong If-Match returns 412
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_put_with_if_match_wrong_etag_returns_412() {
    let (handle, url, username, password) = start_webdav_server().await;

    let client = reqwest::Client::new();

    // Create the object first so it exists.
    let first = client
        .put(format!("{url}/webdav/notes/conditional.md"))
        .header("Authorization", basic_auth(&username, &password))
        .header("Content-Type", "text/markdown")
        .body("initial content")
        .send()
        .await
        .expect("initial PUT");
    assert_eq!(first.status(), StatusCode::CREATED);

    // Attempt overwrite with an ETag that doesn't match.
    let resp = client
        .put(format!("{url}/webdav/notes/conditional.md"))
        .header("Authorization", basic_auth(&username, &password))
        .header("Content-Type", "text/markdown")
        .header("If-Match", "\"definitely-wrong-etag\"")
        .body("overwrite attempt")
        .send()
        .await
        .expect("PUT with wrong If-Match");

    assert_eq!(resp.status(), StatusCode::PRECONDITION_FAILED);

    handle.abort();
}

// ---------------------------------------------------------------------------
// 10. GET full body
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_get_full_body() {
    let (handle, url, username, password) = start_webdav_server().await;

    let client = reqwest::Client::new();
    let content = "# Full Body Test\nHello, World!\n";

    client
        .put(format!("{url}/webdav/notes/get-test.md"))
        .header("Authorization", basic_auth(&username, &password))
        .header("Content-Type", "text/markdown")
        .body(content)
        .send()
        .await
        .expect("PUT get-test.md");

    let resp = client
        .get(format!("{url}/webdav/notes/get-test.md"))
        .header("Authorization", basic_auth(&username, &password))
        .send()
        .await
        .expect("GET get-test.md");

    assert_eq!(resp.status(), StatusCode::OK);
    let body = resp.text().await.expect("body text");
    assert_eq!(body, content, "GET body must match what was PUT");

    handle.abort();
}

// ---------------------------------------------------------------------------
// 11. GET with Range header → 206 Partial Content
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_get_range() {
    let (handle, url, username, password) = start_webdav_server().await;

    let client = reqwest::Client::new();
    let content = "Hello, Range Requests!";

    client
        .put(format!("{url}/webdav/notes/range-test.md"))
        .header("Authorization", basic_auth(&username, &password))
        .header("Content-Type", "text/markdown")
        .body(content)
        .send()
        .await
        .expect("PUT range-test.md");

    let resp = client
        .get(format!("{url}/webdav/notes/range-test.md"))
        .header("Authorization", basic_auth(&username, &password))
        .header("Range", "bytes=0-4")
        .send()
        .await
        .expect("GET range-test.md with Range header");

    assert_eq!(resp.status(), StatusCode::PARTIAL_CONTENT);

    handle.abort();
}

// ---------------------------------------------------------------------------
// 12. HEAD returns metadata, no body
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_head_returns_metadata_no_body() {
    let (handle, url, username, password) = start_webdav_server().await;

    let client = reqwest::Client::new();

    client
        .put(format!("{url}/webdav/notes/head-test.md"))
        .header("Authorization", basic_auth(&username, &password))
        .header("Content-Type", "text/markdown")
        .body("# Head Test")
        .send()
        .await
        .expect("PUT head-test.md");

    let resp = client
        .head(format!("{url}/webdav/notes/head-test.md"))
        .header("Authorization", basic_auth(&username, &password))
        .send()
        .await
        .expect("HEAD head-test.md");

    assert_eq!(resp.status(), StatusCode::OK);
    assert!(
        resp.headers().contains_key("content-length"),
        "HEAD must return Content-Length header"
    );
    // reqwest does not read HEAD body; body length is 0 by protocol.
    assert_eq!(
        resp.content_length().unwrap_or(0),
        0,
        "HEAD response must carry no body bytes"
    );

    handle.abort();
}

// ---------------------------------------------------------------------------
// 13. DELETE is idempotent (both returns 204)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_delete_idempotent_returns_204() {
    let (handle, url, username, password) = start_webdav_server().await;

    let client = reqwest::Client::new();

    // First DELETE — object does not exist; still idempotent.
    let resp1 = client
        .delete(format!("{url}/webdav/notes/delete-me.md"))
        .header("Authorization", basic_auth(&username, &password))
        .send()
        .await
        .expect("first DELETE");

    // Second DELETE — same path, already gone.
    let resp2 = client
        .delete(format!("{url}/webdav/notes/delete-me.md"))
        .header("Authorization", basic_auth(&username, &password))
        .send()
        .await
        .expect("second DELETE");

    assert_eq!(
        resp1.status(),
        StatusCode::NO_CONTENT,
        "first DELETE must be 204"
    );
    assert_eq!(
        resp2.status(),
        StatusCode::NO_CONTENT,
        "second DELETE must be 204"
    );

    handle.abort();
}

// ---------------------------------------------------------------------------
// 14. MKCOL returns 201, but PROPFIND does not show empty folder
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_mkcol_returns_201_no_persistence() {
    let (handle, url, username, password) = start_webdav_server().await;

    let client = reqwest::Client::new();

    // MKCOL should succeed (create_dir always returns Ok in v1).
    let mkcol_resp = client
        .request(
            webdav_method(b"MKCOL"),
            format!("{url}/webdav/notes/newfolder/"),
        )
        .header("Authorization", basic_auth(&username, &password))
        .send()
        .await
        .expect("MKCOL /notes/newfolder/");

    assert_eq!(mkcol_resp.status(), StatusCode::CREATED);

    // PROPFIND /notes/ must NOT list "newfolder" — S3 has no empty-directory primitive.
    let propfind_resp = client
        .request(webdav_method(b"PROPFIND"), format!("{url}/webdav/notes/"))
        .header("Authorization", basic_auth(&username, &password))
        .header("Depth", "1")
        .send()
        .await
        .expect("PROPFIND /notes/ after MKCOL");

    assert_eq!(propfind_resp.status().as_u16(), 207);
    let body = propfind_resp.text().await.expect("body text");
    assert!(
        !body.contains("newfolder"),
        "PROPFIND must not show 'newfolder' — S3 collapses empty collections; body: {body}"
    );

    handle.abort();
}

// ---------------------------------------------------------------------------
// 15. MOVE single object succeeds
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_single_object_move_succeeds() {
    let (handle, url, username, password) = start_webdav_server().await;

    let client = reqwest::Client::new();

    client
        .put(format!("{url}/webdav/notes/move-source.md"))
        .header("Authorization", basic_auth(&username, &password))
        .header("Content-Type", "text/markdown")
        .body("# Move Me")
        .send()
        .await
        .expect("PUT move-source.md");

    let move_resp = client
        .request(
            webdav_method(b"MOVE"),
            format!("{url}/webdav/notes/move-source.md"),
        )
        .header("Authorization", basic_auth(&username, &password))
        .header("Destination", format!("{url}/webdav/notes/move-dest.md"))
        .send()
        .await
        .expect("MOVE move-source.md → move-dest.md");

    assert_eq!(move_resp.status(), StatusCode::CREATED);

    // Source must be gone.
    let get_src = client
        .get(format!("{url}/webdav/notes/move-source.md"))
        .header("Authorization", basic_auth(&username, &password))
        .send()
        .await
        .expect("GET move-source.md after MOVE");
    assert_eq!(
        get_src.status(),
        StatusCode::NOT_FOUND,
        "source must be absent after MOVE"
    );

    // Destination must be present with the correct body.
    let get_dst = client
        .get(format!("{url}/webdav/notes/move-dest.md"))
        .header("Authorization", basic_auth(&username, &password))
        .send()
        .await
        .expect("GET move-dest.md after MOVE");
    assert_eq!(get_dst.status(), StatusCode::OK);
    assert_eq!(get_dst.text().await.unwrap(), "# Move Me");

    handle.abort();
}

// ---------------------------------------------------------------------------
// 16. COPY single object succeeds (source and dest both present)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_single_object_copy_succeeds() {
    let (handle, url, username, password) = start_webdav_server().await;

    let client = reqwest::Client::new();

    client
        .put(format!("{url}/webdav/notes/copy-source.md"))
        .header("Authorization", basic_auth(&username, &password))
        .header("Content-Type", "text/markdown")
        .body("# Copy Me")
        .send()
        .await
        .expect("PUT copy-source.md");

    let copy_resp = client
        .request(
            webdav_method(b"COPY"),
            format!("{url}/webdav/notes/copy-source.md"),
        )
        .header("Authorization", basic_auth(&username, &password))
        .header("Destination", format!("{url}/webdav/notes/copy-dest.md"))
        .send()
        .await
        .expect("COPY copy-source.md → copy-dest.md");

    assert_eq!(copy_resp.status(), StatusCode::CREATED);

    // Source must still be present.
    let get_src = client
        .get(format!("{url}/webdav/notes/copy-source.md"))
        .header("Authorization", basic_auth(&username, &password))
        .send()
        .await
        .expect("GET copy-source.md after COPY");
    assert_eq!(
        get_src.status(),
        StatusCode::OK,
        "source must still be present after COPY"
    );

    // Destination must be present with the correct body.
    let get_dst = client
        .get(format!("{url}/webdav/notes/copy-dest.md"))
        .header("Authorization", basic_auth(&username, &password))
        .send()
        .await
        .expect("GET copy-dest.md after COPY");
    assert_eq!(get_dst.status(), StatusCode::OK);
    assert_eq!(get_dst.text().await.unwrap(), "# Copy Me");

    handle.abort();
}

#[tokio::test]
async fn test_move_honours_if_match_and_the_if_header() {
    let (handle, url, username, password) = start_webdav_server().await;
    let client = reqwest::Client::new();
    let put = client
        .put(format!("{url}/webdav/notes/guarded.md"))
        .header("Authorization", basic_auth(&username, &password))
        .body("# Guarded")
        .send()
        .await
        .expect("PUT guarded.md");
    let etag = put.headers()["etag"].to_str().unwrap().to_string();
    let move_with = |name: &'static str, value: String| {
        client
            .request(
                webdav_method(b"MOVE"),
                format!("{url}/webdav/notes/guarded.md"),
            )
            .header("Authorization", basic_auth(&username, &password))
            .header("Destination", format!("{url}/webdav/notes/moved.md"))
            .header(name, value)
            .send()
    };

    // A stale validator in either header refuses the MOVE (RFC 9110 §13.2.1,
    // RFC 4918 §10.4) and leaves the source in place.
    let stale = move_with("If-Match", "\"stale\"".into())
        .await
        .expect("MOVE");
    assert_eq!(stale.status(), StatusCode::PRECONDITION_FAILED);
    let stale = move_with("If", "([\"stale\"])".into()).await.expect("MOVE");
    assert_eq!(stale.status(), StatusCode::PRECONDITION_FAILED);

    let current = move_with("If", format!("([{etag}])")).await.expect("MOVE");
    assert_eq!(current.status(), StatusCode::CREATED);

    handle.abort();
}

// ---------------------------------------------------------------------------
// 17. MOVE of KB root (collection) returns 403 + <nt:no-collection-move/>
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_collection_move_returns_403_no_collection_move() {
    let (handle, url, username, password) = start_webdav_server().await;

    let client = reqwest::Client::new();

    let resp = client
        .request(webdav_method(b"MOVE"), format!("{url}/webdav/notes/"))
        .header("Authorization", basic_auth(&username, &password))
        .header("Destination", format!("{url}/webdav/notes/dest.md"))
        .send()
        .await
        .expect("MOVE /notes/ (collection)");

    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        resp.headers()["content-type"],
        "application/xml; charset=utf-8"
    );
    let body = resp.text().await.expect("body text");
    assert!(
        body.contains("no-collection-move"),
        "XML error must contain <nt:no-collection-move/>; body: {body}"
    );

    handle.abort();
}

// ---------------------------------------------------------------------------
// 17b. DELETE and MOVE of a folder (a key prefix) are refused with 403 (#281)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_folder_delete_and_move_are_refused_with_403() {
    let (handle, url, username, password) = start_webdav_server().await;
    let client = reqwest::Client::new();
    let auth = basic_auth(&username, &password);

    let put = client
        .put(format!("{url}/webdav/notes/folder/a.md"))
        .header("Authorization", &auth)
        .body("a")
        .send()
        .await
        .expect("PUT folder/a.md");
    assert_eq!(put.status(), StatusCode::CREATED);

    let resp = client
        .delete(format!("{url}/webdav/notes/folder/"))
        .header("Authorization", &auth)
        .send()
        .await
        .expect("DELETE folder/");
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    let body = resp.text().await.expect("body text");
    assert!(body.contains("no-collection-delete"), "body: {body}");

    let resp = client
        .request(webdav_method(b"MOVE"), format!("{url}/webdav/notes/folder"))
        .header("Authorization", &auth)
        .header("Destination", format!("{url}/webdav/notes/other"))
        .send()
        .await
        .expect("MOVE folder");
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    let body = resp.text().await.expect("body text");
    assert!(body.contains("no-collection-move"), "body: {body}");

    let still_there = client
        .get(format!("{url}/webdav/notes/folder/a.md"))
        .header("Authorization", &auth)
        .send()
        .await
        .expect("GET folder/a.md");
    assert_eq!(still_there.status(), StatusCode::OK);

    handle.abort();
}

// ---------------------------------------------------------------------------
// 18. MOVE across KBs returns 403 + <nt:cannot-modify-source/>
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_cross_kb_move_returns_403_cannot_modify_source() {
    let (handle, url, username, password) = start_webdav_server().await;

    let client = reqwest::Client::new();

    // PUT in "notes".
    client
        .put(format!("{url}/webdav/notes/cross-kb-source.md"))
        .header("Authorization", basic_auth(&username, &password))
        .header("Content-Type", "text/markdown")
        .body("# Cross KB")
        .send()
        .await
        .expect("PUT cross-kb-source.md");

    // MOVE to "scratch" (different KB) — must be rejected.
    let resp = client
        .request(
            webdav_method(b"MOVE"),
            format!("{url}/webdav/notes/cross-kb-source.md"),
        )
        .header("Authorization", basic_auth(&username, &password))
        .header(
            "Destination",
            format!("{url}/webdav/scratch/cross-kb-dest.md"),
        )
        .send()
        .await
        .expect("MOVE notes → scratch");

    assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        resp.headers()["content-type"],
        "application/xml; charset=utf-8"
    );
    let body = resp.text().await.expect("body text");
    assert!(
        body.contains("cannot-modify-source"),
        "XML error must contain <nt:cannot-modify-source/>; body: {body}"
    );

    handle.abort();
}

// ---------------------------------------------------------------------------
// 19. LOCK returns 405
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_lock_returns_405() {
    let (handle, url, username, password) = start_webdav_server().await;

    let client = reqwest::Client::new();
    let resp = client
        .request(
            webdav_method(b"LOCK"),
            format!("{url}/webdav/notes/any-file.md"),
        )
        .header("Authorization", basic_auth(&username, &password))
        .send()
        .await
        .expect("LOCK request");

    assert_eq!(resp.status(), StatusCode::METHOD_NOT_ALLOWED);

    handle.abort();
}

// ---------------------------------------------------------------------------
// 20. UNLOCK returns 405
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_unlock_returns_405() {
    let (handle, url, username, password) = start_webdav_server().await;

    let client = reqwest::Client::new();
    let resp = client
        .request(
            webdav_method(b"UNLOCK"),
            format!("{url}/webdav/notes/any-file.md"),
        )
        .header("Authorization", basic_auth(&username, &password))
        .send()
        .await
        .expect("UNLOCK request");

    assert_eq!(resp.status(), StatusCode::METHOD_NOT_ALLOWED);

    handle.abort();
}

// ---------------------------------------------------------------------------
// 21. PROPPATCH answers 207 and stores nothing (RFC 4918 §9.2)
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_proppatch_returns_207() {
    let (handle, url, username, password) = start_webdav_server().await;

    let client = reqwest::Client::new();
    client
        .put(format!("{url}/webdav/notes/patched.md"))
        .header("Authorization", basic_auth(&username, &password))
        .body("# Patched")
        .send()
        .await
        .expect("PUT patched.md");
    let proppatch = |body: &'static str| {
        client
            .request(
                webdav_method(b"PROPPATCH"),
                format!("{url}/webdav/notes/patched.md"),
            )
            .header("Authorization", basic_auth(&username, &password))
            .header("Content-Type", "application/xml")
            .body(body)
            .send()
    };

    // Windows Explorer's timestamps are accepted without being stored.
    let resp = proppatch(
        r#"<D:propertyupdate xmlns:D="DAV:" xmlns:Z="urn:schemas-microsoft-com:"><D:set><D:prop><Z:Win32LastModifiedTime>Mon, 01 Jan 2024 00:00:00 GMT</Z:Win32LastModifiedTime></D:prop></D:set></D:propertyupdate>"#,
    )
    .await
    .expect("PROPPATCH");
    assert_eq!(resp.status(), StatusCode::MULTI_STATUS);
    let body = resp.text().await.expect("body");
    assert!(body.contains("HTTP/1.1 200 OK"), "{body}");

    // Anything else is a protected property.
    let resp = proppatch(
        r#"<D:propertyupdate xmlns:D="DAV:"><D:set><D:prop><x:color xmlns:x="urn:x">red</x:color></D:prop></D:set></D:propertyupdate>"#,
    )
    .await
    .expect("PROPPATCH");
    assert_eq!(resp.status(), StatusCode::MULTI_STATUS);
    let body = resp.text().await.expect("body");
    assert!(body.contains("HTTP/1.1 403 Forbidden"), "{body}");
    assert!(body.contains("cannot-modify-protected-property"), "{body}");

    let resp = proppatch("not xml").await.expect("PROPPATCH");
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);

    handle.abort();
}

#[tokio::test]
async fn test_proppatch_of_a_folder_url_with_a_trailing_slash_returns_207() {
    // Windows Explorer sets its timestamps on a copied folder's canonical URL.
    let (handle, url, username, password) = start_webdav_server().await;

    let client = reqwest::Client::new();
    client
        .put(format!("{url}/webdav/notes/sub/child.md"))
        .header("Authorization", basic_auth(&username, &password))
        .body("# Child")
        .send()
        .await
        .expect("PUT sub/child.md");
    let resp = client
        .request(webdav_method(b"PROPPATCH"), format!("{url}/webdav/notes/sub/"))
        .header("Authorization", basic_auth(&username, &password))
        .header("Content-Type", "application/xml")
        .body(
            r#"<D:propertyupdate xmlns:D="DAV:" xmlns:Z="urn:schemas-microsoft-com:"><D:set><D:prop><Z:Win32LastModifiedTime>Mon, 01 Jan 2024 00:00:00 GMT</Z:Win32LastModifiedTime></D:prop></D:set></D:propertyupdate>"#,
        )
        .send()
        .await
        .expect("PROPPATCH");

    assert_eq!(resp.status(), StatusCode::MULTI_STATUS);
    let body = resp.text().await.expect("body");
    assert!(body.contains("/webdav/notes/sub/</D:href>"), "{body}");
    assert!(body.contains("HTTP/1.1 200 OK"), "{body}");

    handle.abort();
}

#[tokio::test]
async fn test_proppatch_of_a_missing_target_is_404_whatever_the_preconditions() {
    // RFC 9110 §13.2.1: a request that would be 404 without its preconditions ignores
    // them, so If-Match on a missing target is 404, not 412.
    let (handle, url, username, password) = start_webdav_server().await;
    let client = reqwest::Client::new();

    for (name, value) in [
        ("If-Match", "\"a\""),
        ("If-Match", "*"),
        ("If-None-Match", "*"),
        ("If", "([\"a\"])"),
    ] {
        let resp = client
            .request(
                webdav_method(b"PROPPATCH"),
                format!("{url}/webdav/notes/absent.md"),
            )
            .header("Authorization", basic_auth(&username, &password))
            .header(name, value)
            .body(
                r#"<D:propertyupdate xmlns:D="DAV:"><D:set><D:prop><D:displayname>x</D:displayname></D:prop></D:set></D:propertyupdate>"#,
            )
            .send()
            .await
            .expect("PROPPATCH");
        assert_eq!(resp.status(), StatusCode::NOT_FOUND, "{name}: {value}");
    }

    handle.abort();
}

// ---------------------------------------------------------------------------
// GET of a collection never answers a generated HTML index
// ---------------------------------------------------------------------------

#[tokio::test]
async fn test_get_of_a_collection_is_not_an_html_index() {
    let (handle, url, username, password) = start_webdav_server().await;
    let client = reqwest::Client::new();
    client
        .put(format!("{url}/webdav/notes/folder/listed.md"))
        .header("Authorization", basic_auth(&username, &password))
        .body("x")
        .send()
        .await
        .expect("PUT listed.md");

    for collection in ["/webdav/notes/", "/webdav/notes/folder/"] {
        let resp = client
            .get(format!("{url}{collection}"))
            .header("Authorization", basic_auth(&username, &password))
            .send()
            .await
            .expect("GET collection");

        let status = resp.status();
        let content_type = resp
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_owned();
        let body = resp.text().await.expect("body text");
        // What dav-server answers a collection GET with autoindex off. With it
        // on, this is `200 text/html` listing the collection.
        assert_eq!(status, StatusCode::METHOD_NOT_ALLOWED, "{collection}");
        assert!(!content_type.contains("text/html"), "{collection}");
        assert!(!body.contains("listed.md"), "{collection}: {body}");
    }

    handle.abort();
}
