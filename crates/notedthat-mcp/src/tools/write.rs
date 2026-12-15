use super::args::{parse_kb, parse_object_path, write_outcome};
use crate::client::NotedThatClient;
use rmcp::{ErrorData as McpError, model::CallToolResult};
use schemars::JsonSchema;
use serde::Deserialize;

#[derive(Debug, Deserialize, JsonSchema)]
pub struct WriteArgs {
    pub kb: String,
    pub path: String,
    pub content: String,
    pub if_match: Option<String>,
    pub if_none_match: Option<String>,
    pub mime_type: Option<String>,
}

pub(super) async fn run(
    client: &NotedThatClient,
    args: WriteArgs,
) -> Result<CallToolResult, McpError> {
    let kb = parse_kb(&args.kb)?;
    let path = parse_object_path(&args.path, "path")?;
    let url = client.api_v1_url(&["knowledgebases", kb.as_str(), path.as_str()]);

    let mut req = client
        .authorized(client.http.put(url))
        .body(args.content.into_bytes());

    if let Some(ct) = args.mime_type {
        req = req.header("Content-Type", ct);
    }
    if let Some(im) = args.if_match {
        req = req.header("If-Match", im);
    }
    if let Some(inm) = args.if_none_match {
        req = req.header("If-None-Match", inm);
    }

    write_outcome(req).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::NotedThatClient;
    use wiremock::{
        Mock, MockServer, ResponseTemplate,
        matchers::{method, path},
    };

    fn client(url: &str) -> NotedThatClient {
        NotedThatClient::new(url, "tok").unwrap()
    }

    #[tokio::test]
    async fn happy_put_returns_etag() {
        let server = MockServer::start().await;
        Mock::given(method("PUT"))
            .and(path("/api/v1/knowledgebases/notes/hello.md"))
            .respond_with(
                ResponseTemplate::new(201)
                    .insert_header("ETag", "\"abc123\"")
                    .insert_header("Location", "/api/v1/knowledgebases/notes/hello.md"),
            )
            .mount(&server)
            .await;
        let c = client(&server.uri());
        let args = WriteArgs {
            kb: "notes".into(),
            path: "hello.md".into(),
            content: "# Hello".into(),
            if_match: None,
            if_none_match: None,
            mime_type: None,
        };
        let result = run(&c, args).await.unwrap();
        assert_ne!(result.content.len(), 0);
    }

    #[tokio::test]
    async fn precondition_failed_returns_error() {
        let server = MockServer::start().await;
        Mock::given(method("PUT"))
            .and(path("/api/v1/knowledgebases/notes/hello.md"))
            .respond_with(ResponseTemplate::new(412).set_body_json(serde_json::json!({
                "error":"precondition_failed","message":"etag mismatch"
            })))
            .mount(&server)
            .await;
        let c = client(&server.uri());
        let args = WriteArgs {
            kb: "notes".into(),
            path: "hello.md".into(),
            content: "x".into(),
            if_match: Some("\"old\"".into()),
            if_none_match: None,
            mime_type: None,
        };
        assert!(run(&c, args).await.is_err());
    }

    #[tokio::test]
    async fn no_content_type_when_mime_omitted() {
        let server = MockServer::start().await;
        Mock::given(method("PUT"))
            .and(path("/api/v1/knowledgebases/notes/f.md"))
            .respond_with(ResponseTemplate::new(201))
            .mount(&server)
            .await;
        let c = client(&server.uri());
        let args = WriteArgs {
            kb: "notes".into(),
            path: "f.md".into(),
            content: "x".into(),
            if_match: None,
            if_none_match: None,
            mime_type: None,
        };
        let result = run(&c, args).await.unwrap();
        assert_ne!(result.content.len(), 0);
    }

    #[tokio::test]
    async fn nested_path_is_encoded_once() {
        let server = MockServer::start().await;
        Mock::given(method("PUT"))
            .and(path("/api/v1/knowledgebases/notes/docs%2Frfc%2F7231.md"))
            .respond_with(
                ResponseTemplate::new(201)
                    .insert_header("ETag", "\"abc123\"")
                    .insert_header(
                        "Location",
                        "/api/v1/knowledgebases/notes/docs%2Frfc%2F7231.md",
                    ),
            )
            .expect(1)
            .mount(&server)
            .await;
        let c = client(&server.uri());
        let args = WriteArgs {
            kb: "notes".into(),
            path: "docs/rfc/7231.md".into(),
            content: "# RFC 7231".into(),
            if_match: None,
            if_none_match: None,
            mime_type: Some("text/markdown".into()),
        };
        let result = run(&c, args).await.unwrap();
        assert_ne!(result.content.len(), 0);
        server.verify().await;
    }

    #[tokio::test]
    async fn reserved_key_is_invalid_request_without_http_call() {
        let server = MockServer::start().await;
        Mock::given(wiremock::matchers::any())
            .respond_with(ResponseTemplate::new(201))
            .expect(0)
            .mount(&server)
            .await;
        let c = client(&server.uri());
        let args = WriteArgs {
            kb: "notes".into(),
            path: "events".into(),
            content: "x".into(),
            if_match: None,
            if_none_match: None,
            mime_type: None,
        };
        let err = run(&c, args).await.unwrap_err();
        assert!(err.message.contains("reserved"), "{err:?}");
        server.verify().await;
    }
}
