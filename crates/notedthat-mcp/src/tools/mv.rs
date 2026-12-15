use super::args::{parse_kb, parse_object_path};
use crate::client::NotedThatClient;
use crate::error::{McpToolError, map_response};
use rmcp::{
    ErrorData as McpError,
    model::{CallToolResult, ContentBlock},
};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct MoveArgs {
    pub kb: String,
    pub from: String,
    pub to: String,
    pub if_match: Option<String>,
}

pub(super) async fn run(
    client: &NotedThatClient,
    args: MoveArgs,
) -> Result<CallToolResult, McpError> {
    let kb = parse_kb(&args.kb)?;
    let from = parse_object_path(&args.from, "from path")?;
    let to = parse_object_path(&args.to, "to path")?;
    if from == to {
        return Err(McpToolError::InvalidRequest(
            "from and to paths resolve to the same object".into(),
        )
        .into());
    }

    // NOTE: url::push() uses PATH_SEGMENT encoding and leaves : @ [ ] ^ | ! $ & ' ( ) * + , ; = and sub-delims unencoded; ObjectPath accepts these.
    let get_url = client.api_v1_url(&["knowledgebases", kb.as_str(), from.as_str()]);
    let mut get_req = client.authorized(client.http.get(get_url));
    if let Some(ref if_match) = args.if_match {
        get_req = get_req.header("If-Match", if_match.as_str());
    }
    let get_resp = get_req.send().await.map_err(McpToolError::Transport)?;
    let get_resp = map_response(get_resp).await.map_err(McpError::from)?;

    let content_type = get_resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .map(String::from);
    let source_etag = get_resp
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .map(String::from);
    // The copy runs through this process, so the read budget bounds a move
    // too — but "read it in slices" is no way to finish a move. Say what is.
    let body_bytes = client
        .read_body_bounded(get_resp)
        .await
        .map_err(|error| match error {
            McpToolError::ResponseTooLarge { limit, total } => {
                let size = total.map_or_else(
                    || "the object is larger than".to_string(),
                    |n| format!("the object is {n} bytes, over"),
                );
                McpToolError::InvalidRequest(format!(
                    "move: {size} this server's read budget of {limit} bytes; a move copies the \
                     object through this process, so raise NOTEDTHAT_MCP_MAX_READ_BYTES or move \
                     it over WebDAV, where MOVE is server-side"
                ))
            }
            other => other,
        })
        .map_err(McpError::from)?;

    let put_url = client.api_v1_url(&["knowledgebases", kb.as_str(), to.as_str()]);
    let mut put_req = client.authorized(client.http.put(put_url)).body(body_bytes);
    if let Some(ct) = content_type {
        put_req = put_req.header("Content-Type", ct);
    }
    let put_resp = put_req.send().await.map_err(McpToolError::Transport)?;
    map_response(put_resp).await.map_err(McpError::from)?;

    let del_url = client.api_v1_url(&["knowledgebases", kb.as_str(), from.as_str()]);
    let mut del_req = client.authorized(client.http.delete(del_url));
    if let Some(etag) = &source_etag {
        del_req = del_req.header("If-Match", etag);
    }
    let deleted = match del_req.send().await {
        Ok(del_resp) => map_response(del_resp).await.map(drop),
        Err(error) => Err(McpToolError::Transport(error)),
    };
    match deleted {
        Ok(()) => {}
        // The source is now newer than the copy: deleting it by hand would
        // lose the newer version, so the way through is to move again. The
        // stale copy goes first: a create-only move refuses an existing `to`.
        Err(McpToolError::PreconditionFailed) => {
            let msg = format!(
                "MOVE not completed: source changed after it was copied, so {} was not deleted and {} holds the older version; delete {}, then run move again to copy the current source",
                args.from, args.to, args.to
            );
            return Err(McpToolError::InvalidRequest(msg).into());
        }
        // Whether the delete landed, or the source changed meanwhile, is not
        // known here, so the advice pins the delete to the version copied.
        Err(error) => {
            let pin = source_etag.map_or_else(
                || "after checking it still matches the destination".to_string(),
                |etag| {
                    format!(
                        "with delete and if_match {etag}, which refuses a source that changed since"
                    )
                },
            );
            let msg = format!(
                "MOVE partially completed: destination created at {} but source deletion failed: {}; remove source at {} {}",
                args.to, error, args.from, pin
            );
            return Err(McpToolError::InternalError(msg).into());
        }
    }

    Ok(CallToolResult::success(vec![ContentBlock::text(format!(
        "moved {} -> {}",
        args.from, args.to
    ))]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::NotedThatClient;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{header, method, path},
    };

    fn client(url: &str) -> NotedThatClient {
        NotedThatClient::new(url, "tok").unwrap()
    }

    /// An object over the read budget cannot be moved through this process,
    /// and the error says so — not "read it in slices", which cannot finish a
    /// move. Nothing is written or deleted.
    #[tokio::test]
    async fn an_oversized_source_is_refused_with_a_move_specific_message() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v1/knowledgebases/notes/big.md"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(vec![b'x'; 2048]))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("PUT"))
            .respond_with(ResponseTemplate::new(201))
            .expect(0)
            .mount(&server)
            .await;
        Mock::given(method("DELETE"))
            .respond_with(ResponseTemplate::new(204))
            .expect(0)
            .mount(&server)
            .await;
        let c = client(&server.uri()).with_max_read_bytes(1024);
        let error = run(
            &c,
            MoveArgs {
                kb: "notes".into(),
                from: "big.md".into(),
                to: "moved.md".into(),
                if_match: None,
            },
        )
        .await
        .unwrap_err();
        assert_eq!(error.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        assert!(
            error
                .message
                .starts_with("move: the object is 2048 bytes, over"),
            "{}",
            error.message
        );
        assert!(error.message.contains("WebDAV"), "{}", error.message);
        assert!(!error.message.contains("slices"), "{}", error.message);
        server.verify().await;
    }

    #[tokio::test]
    async fn happy_move_three_calls() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v1/knowledgebases/notes/a.md"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("Content-Type", "text/markdown")
                    .insert_header("ETag", "\"etag1\"")
                    .set_body_bytes(b"# a".to_vec()),
            )
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("PUT"))
            .and(path("/api/v1/knowledgebases/notes/b.md"))
            .respond_with(ResponseTemplate::new(201).insert_header("ETag", "\"etag2\""))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("DELETE"))
            .and(path("/api/v1/knowledgebases/notes/a.md"))
            .respond_with(ResponseTemplate::new(204))
            .expect(1)
            .mount(&server)
            .await;
        let c = client(&server.uri());
        let args = MoveArgs {
            kb: "notes".into(),
            from: "a.md".into(),
            to: "b.md".into(),
            if_match: None,
        };
        let result = run(&c, args).await.unwrap();
        assert_ne!(result.content.len(), 0);
        server.verify().await;
    }

    #[tokio::test]
    async fn same_normalized_paths_are_invalid_without_outbound_requests() {
        for (from, to) in [("a.md", "a.md"), ("a.md", "/a.md")] {
            let server = MockServer::start().await;
            let c = client(&server.uri());
            let args = MoveArgs {
                kb: "notes".into(),
                from: from.into(),
                to: to.into(),
                if_match: None,
            };

            let error = run(&c, args).await.unwrap_err();

            assert_eq!(error.code, rmcp::model::ErrorCode::INVALID_PARAMS);
            assert!(
                error.message.contains("paths resolve to the same object"),
                "unexpected error: {error:?}"
            );
            assert!(
                server
                    .received_requests()
                    .await
                    .expect("request log")
                    .is_empty(),
                "self-move must not send HTTP requests"
            );
        }
    }

    #[tokio::test]
    async fn source_not_found_no_put_or_delete() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v1/knowledgebases/notes/missing.md"))
            .respond_with(
                ResponseTemplate::new(404)
                    .set_body_json(serde_json::json!({"error":"not_found","message":"missing"})),
            )
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("PUT"))
            .respond_with(ResponseTemplate::new(500))
            .expect(0)
            .mount(&server)
            .await;
        Mock::given(method("DELETE"))
            .respond_with(ResponseTemplate::new(500))
            .expect(0)
            .mount(&server)
            .await;
        let c = client(&server.uri());
        let args = MoveArgs {
            kb: "notes".into(),
            from: "missing.md".into(),
            to: "b.md".into(),
            if_match: None,
        };
        assert!(run(&c, args).await.is_err());
        server.verify().await;
    }

    #[tokio::test]
    async fn partial_failure_message_contains_paths_not_request_id() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v1/knowledgebases/notes/a.md"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("ETag", "\"etag1\"")
                    .set_body_bytes(b"x".to_vec()),
            )
            .mount(&server)
            .await;
        Mock::given(method("PUT"))
            .and(path("/api/v1/knowledgebases/notes/b.md"))
            .respond_with(ResponseTemplate::new(201))
            .mount(&server)
            .await;
        Mock::given(method("DELETE"))
            .and(path("/api/v1/knowledgebases/notes/a.md"))
            .respond_with(ResponseTemplate::new(500).set_body_json(serde_json::json!({
                "error":"internal_error","message":"disk error","request_id":"SECRET_REQ"
            })))
            .mount(&server)
            .await;
        let c = client(&server.uri());
        let args = MoveArgs {
            kb: "notes".into(),
            from: "a.md".into(),
            to: "b.md".into(),
            if_match: None,
        };
        let err = run(&c, args).await.unwrap_err();
        let msg = err.message.to_string();
        assert!(msg.contains("MOVE partially completed"), "message: {msg}");
        assert!(msg.contains("a.md"), "message: {msg}");
        assert!(msg.contains("b.md"), "message: {msg}");
        // The source may have changed since the copy: the advice is a delete
        // pinned to the copied version, never an unconditional one.
        assert!(msg.contains("if_match \"etag1\""), "message: {msg}");
        assert!(!msg.contains("SECRET_REQ"), "request_id leaked: {msg}");
    }

    #[tokio::test]
    async fn changed_source_after_copy_returns_partial_move_error_without_deletion() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v1/knowledgebases/notes/a.md"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("ETag", "\"source-etag\"")
                    .set_body_bytes(b"source".to_vec()),
            )
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("PUT"))
            .and(path("/api/v1/knowledgebases/notes/b.md"))
            .respond_with(ResponseTemplate::new(201))
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("DELETE"))
            .and(path("/api/v1/knowledgebases/notes/a.md"))
            .and(header("If-Match", "\"source-etag\""))
            .respond_with(ResponseTemplate::new(412).set_body_json(serde_json::json!({
                "error": "precondition_failed",
                "message": "source changed",
            })))
            .expect(1)
            .mount(&server)
            .await;
        let c = client(&server.uri());
        let args = MoveArgs {
            kb: "notes".into(),
            from: "a.md".into(),
            to: "b.md".into(),
            if_match: None,
        };

        let error = run(&c, args).await.unwrap_err();

        // The source is the newer version: the caller must not be told to delete it.
        assert_eq!(error.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        assert!(error.message.contains("source changed"), "{error:?}");
        assert!(!error.message.contains("remove source"), "{error:?}");
        // A create-only move refuses an existing destination, so the stale
        // copy has to go before the retry.
        assert!(
            error.message.contains("delete b.md, then run move again"),
            "{error:?}"
        );
        server.verify().await;
    }

    #[tokio::test]
    async fn a_delete_that_never_answers_still_names_both_paths() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/api/v1/knowledgebases/notes/a.md"))
            .respond_with(ResponseTemplate::new(200).set_body_bytes(b"x".to_vec()))
            .mount(&server)
            .await;
        Mock::given(method("PUT"))
            .and(path("/api/v1/knowledgebases/notes/b.md"))
            .respond_with(ResponseTemplate::new(201))
            .mount(&server)
            .await;
        // No DELETE mock would answer 404, which is a response; a delay past
        // the client's timeout is a send that fails.
        Mock::given(method("DELETE"))
            .respond_with(ResponseTemplate::new(204).set_delay(std::time::Duration::from_secs(60)))
            .mount(&server)
            .await;
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_millis(200))
            .build()
            .unwrap();
        let mut c = client(&server.uri());
        c.http = http;
        let args = MoveArgs {
            kb: "notes".into(),
            from: "a.md".into(),
            to: "b.md".into(),
            if_match: None,
        };

        let msg = run(&c, args).await.unwrap_err().message.to_string();

        assert!(msg.contains("MOVE partially completed"), "message: {msg}");
        assert!(msg.contains("a.md"), "message: {msg}");
        assert!(msg.contains("b.md"), "message: {msg}");
        // No ETag on the source, so there is nothing to pin a delete to.
        assert!(
            msg.contains("still matches the destination"),
            "message: {msg}"
        );
    }

    #[tokio::test]
    async fn nested_from_and_to_paths_are_encoded_once() {
        let server = MockServer::start().await;
        // GET source: from = "docs/rfc/7231.md" → encoded once as docs%2Frfc%2F7231.md
        Mock::given(method("GET"))
            .and(path("/api/v1/knowledgebases/notes/docs%2Frfc%2F7231.md"))
            .respond_with(
                ResponseTemplate::new(200)
                    .insert_header("Content-Type", "text/markdown")
                    .insert_header("ETag", "\"etag1\"")
                    .set_body_bytes(b"# RFC 7231".to_vec()),
            )
            .expect(1)
            .mount(&server)
            .await;
        // PUT destination: to = "archive/rfc/7231.md" → encoded once as archive%2Frfc%2F7231.md
        Mock::given(method("PUT"))
            .and(path("/api/v1/knowledgebases/notes/archive%2Frfc%2F7231.md"))
            .respond_with(ResponseTemplate::new(201).insert_header("ETag", "\"etag2\""))
            .expect(1)
            .mount(&server)
            .await;
        // DELETE source: from = "docs/rfc/7231.md" → encoded once as docs%2Frfc%2F7231.md
        Mock::given(method("DELETE"))
            .and(path("/api/v1/knowledgebases/notes/docs%2Frfc%2F7231.md"))
            .respond_with(ResponseTemplate::new(204))
            .expect(1)
            .mount(&server)
            .await;
        let c = client(&server.uri());
        let args = MoveArgs {
            kb: "notes".into(),
            from: "docs/rfc/7231.md".into(),
            to: "archive/rfc/7231.md".into(),
            if_match: None,
        };
        let result = run(&c, args).await.unwrap();
        assert_ne!(result.content.len(), 0);
        server.verify().await;
    }
}
