//! The RFC 4918 `If` header on `PUT` and `DELETE` (#590).

use super::*;
use notedthat_core::StorageError;

const TARGET: &str = "/webdav/notes/a.md";

async fn storage_with_target() -> ScriptedStorage {
    let storage = empty_storage();
    storage
        .insert("notes", "a.md", Bytes::from_static(b"v1 body"), "\"v1\"")
        .await;
    storage
}

async fn send_with(
    storage: &ScriptedStorage,
    method: &str,
    uri: &str,
    headers: &[(&str, &str)],
) -> Response {
    let mut builder = HttpRequest::builder()
        .method(method)
        .uri(uri)
        .header("host", "dav.example");
    for (name, value) in headers {
        builder = builder.header(*name, *value);
    }
    let body = if method == "PUT" {
        Body::from("v2 body")
    } else {
        Body::empty()
    };
    app(storage.clone())
        .oneshot(builder.body(body).unwrap())
        .await
        .unwrap()
}

fn write_op(method: &str) -> StorageOp {
    match method {
        "PUT" => StorageOp::PutStagedObject,
        _ => StorageOp::DeleteObject,
    }
}

/// The conditionals the one write that reached the store carried.
fn written_conditionals(storage: &ScriptedStorage) -> ConditionalHeaders {
    let mut written = storage.calls().into_iter().filter_map(|call| match call {
        StorageCall::PutStagedObject { conditionals, .. }
        | StorageCall::DeleteObject { conditionals, .. } => Some(conditionals),
        _ => None,
    });
    let conditionals = written.next().expect("a write reached the store");
    assert!(written.next().is_none(), "one write");
    conditionals
}

/// A request whose `If` does not hold is refused before it writes.
async fn assert_refused(method: &str, headers: &[(&str, &str)], status: StatusCode) {
    let storage = storage_with_target().await;
    let resp = send_with(&storage, method, TARGET, headers).await;
    assert_eq!(resp.status(), status, "{method} {headers:?}");
    assert_eq!(storage.count(write_op(method)), 0, "{method} {headers:?}");
    assert_eq!(
        storage.get_stored("notes", "a.md").await.map(|o| o.bytes),
        Some(Bytes::from_static(b"v1 body")),
        "{method} {headers:?}"
    );
}

#[tokio::test]
async fn a_stale_entity_tag_in_if_is_412_without_a_write() {
    for method in ["PUT", "DELETE"] {
        assert_refused(
            method,
            &[("if", "([\"nope\"])")],
            StatusCode::PRECONDITION_FAILED,
        )
        .await;
    }
}

#[tokio::test]
async fn a_malformed_if_is_400_without_a_write() {
    for method in ["PUT", "DELETE"] {
        assert_refused(method, &[("if", "(")], StatusCode::BAD_REQUEST).await;
    }
}

/// No lock is ever held (D17), so a state token never holds. Flips under #206.
#[tokio::test]
async fn a_lock_token_in_if_is_412() {
    for method in ["PUT", "DELETE"] {
        assert_refused(
            method,
            &[("if", "(<urn:uuid:x>)")],
            StatusCode::PRECONDITION_FAILED,
        )
        .await;
    }
}

#[tokio::test]
async fn a_stale_if_match_beside_a_holding_if_is_412() {
    for method in ["PUT", "DELETE"] {
        assert_refused(
            method,
            &[("if", "([\"v1\"])"), ("if-match", "\"stale\"")],
            StatusCode::PRECONDITION_FAILED,
        )
        .await;
    }
}

#[tokio::test]
async fn a_tag_naming_the_target_with_a_stale_entity_tag_is_412() {
    for method in ["PUT", "DELETE"] {
        for tag in [
            "</webdav/notes/a.md> ([\"nope\"])",
            "<http://dav.example/webdav/notes/a.md> ([\"nope\"])",
        ] {
            assert_refused(method, &[("if", tag)], StatusCode::PRECONDITION_FAILED).await;
        }
    }
}

/// A tag names the target only on this host; elsewhere it is an absent resource.
#[tokio::test]
async fn a_tag_naming_the_target_on_another_host_is_412() {
    for method in ["PUT", "DELETE"] {
        assert_refused(
            method,
            &[(
                "if",
                "<http://elsewhere.example/webdav/notes/a.md> ([\"v1\"])",
            )],
            StatusCode::PRECONDITION_FAILED,
        )
        .await;
    }
}

#[tokio::test]
async fn a_tag_naming_another_resource_reads_as_absent() {
    for method in ["PUT", "DELETE"] {
        assert_refused(
            method,
            &[("if", "</webdav/notes/b.md> ([\"v1\"])")],
            StatusCode::PRECONDITION_FAILED,
        )
        .await;
    }
}

#[tokio::test]
async fn a_tag_naming_the_target_with_its_entity_tag_proceeds_pinned() {
    for (method, status) in [
        ("PUT", StatusCode::NO_CONTENT),
        ("DELETE", StatusCode::NO_CONTENT),
    ] {
        for value in [
            "([\"v1\"])",
            "</webdav/notes/a.md> ([\"v1\"])",
            "<http://dav.example:8080/webdav/notes/a.md> ([\"v1\"])",
        ] {
            let storage = storage_with_target().await;
            let resp = send_with(&storage, method, TARGET, &[("if", value)]).await;
            assert_eq!(resp.status(), status, "{method} {value}");
            assert_eq!(
                written_conditionals(&storage).if_match.as_deref(),
                Some("\"v1\""),
                "{method} {value}"
            );
        }
    }
}

#[tokio::test]
async fn a_negated_lock_token_proceeds_with_unchanged_conditionals() {
    for method in ["PUT", "DELETE"] {
        let storage = storage_with_target().await;
        let resp = send_with(&storage, method, TARGET, &[("if", "(Not <urn:uuid:x>)")]).await;
        assert_eq!(resp.status(), StatusCode::NO_CONTENT, "{method}");
        assert_eq!(
            written_conditionals(&storage),
            ConditionalHeaders::default(),
            "{method}"
        );
    }
}

/// Without `If` nothing changes: no lookup ahead of the write.
#[tokio::test]
async fn without_if_there_is_no_lookup() {
    let storage = storage_with_target().await;
    let resp = send_with(&storage, "PUT", TARGET, &[]).await;
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    assert_eq!(storage.ops(), vec![StorageOp::PutStagedObject]);

    let storage = storage_with_target().await;
    let resp = send_with(&storage, "DELETE", TARGET, &[]).await;
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    assert_eq!(storage.count(StorageOp::HeadObject), 0);
    assert_eq!(
        written_conditionals(&storage),
        ConditionalHeaders::default()
    );
}

/// A concurrent writer retags the target just before the write lands.
fn retag_before(storage: &ScriptedStorage, op: StorageOp) {
    storage.before(op, |store| {
        retag(store, "notes".into(), "a.md".into(), "\"v2\"")
    });
}

#[tokio::test]
async fn a_write_judged_on_an_entity_tag_cannot_land_on_a_changed_target() {
    for method in ["PUT", "DELETE"] {
        for value in ["([\"v1\"])", "(Not [\"v2\"])"] {
            let storage = storage_with_target().await;
            retag_before(&storage, write_op(method));
            let resp = send_with(&storage, method, TARGET, &[("if", value)]).await;
            assert_eq!(
                resp.status(),
                StatusCode::PRECONDITION_FAILED,
                "{method} {value}"
            );
            let stored = storage.get_stored("notes", "a.md").await.expect("kept");
            assert_eq!(
                stored.meta.etag.as_deref(),
                Some("\"v2\""),
                "{method} {value}"
            );
        }
    }
}

#[tokio::test]
async fn a_put_judged_on_an_absent_target_cannot_overwrite_a_new_one() {
    let storage = empty_storage();
    storage.before(StorageOp::PutStagedObject, |store| async move {
        store
            .seed("notes", "a.md", "racing writer", None, Some("\"race\""))
            .await;
    });
    let resp = send_with(&storage, "PUT", TARGET, &[("if", "(Not [\"x\"])")]).await;
    assert_eq!(resp.status(), StatusCode::PRECONDITION_FAILED);
    assert_eq!(
        written_conditionals(&storage).if_none_match.as_deref(),
        Some("*")
    );
    let stored = storage.get_stored("notes", "a.md").await.expect("kept");
    assert_eq!(stored.bytes, Bytes::from_static(b"racing writer"));
}

/// No backend can delete "only if still absent", so this one stays idempotent.
#[tokio::test]
async fn a_delete_judged_on_an_absent_target_is_204() {
    let storage = empty_storage();
    let resp = send_with(&storage, "DELETE", TARGET, &[("if", "(Not [\"x\"])")]).await;
    assert_eq!(resp.status(), StatusCode::NO_CONTENT);
    assert_eq!(
        written_conditionals(&storage),
        ConditionalHeaders::default()
    );
}

#[tokio::test]
async fn a_failed_lookup_answers_its_own_status_not_412() {
    for method in ["PUT", "DELETE"] {
        let storage = storage_with_target().await;
        storage.fail_next(StorageOp::HeadObject, 1, || {
            StorageError::BackendUnavailable {
                message: "down".into(),
            }
        });
        let resp = send_with(&storage, method, TARGET, &[("if", "([\"v1\"])")]).await;
        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE, "{method}");
        assert_eq!(storage.count(write_op(method)), 0, "{method}");

        // A declared knowledge base whose bucket is missing.
        let storage = ScriptedStorage::with_kbs([&kb_slug("notes")]);
        let resp = send_with(
            &storage,
            method,
            "/webdav/scratch/a.md",
            &[("if", "(Not [\"x\"])")],
        )
        .await;
        assert_eq!(resp.status(), StatusCode::NOT_FOUND, "{method}");
        assert_eq!(storage.count(write_op(method)), 0, "{method}");
    }
}
