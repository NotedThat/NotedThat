//! Wire-level proof that the two answers S3 gives a conditional `PutObject` besides
//! `412` are reported as what they mean, not as an internal error (#586).
//!
//! The stubbed bodies follow the error shape the AWS documentation gives for
//! conditional writes; they were not recorded from a live bucket.

use aws_sdk_s3::config::retry::RetryConfig;
use aws_sdk_s3::config::{BehaviorVersion, Credentials, Region};
use bytes::Bytes;
use notedthat_core::{
    ConditionalHeaders, CopyObjectOptions, KbSlug, ObjectPath, Storage, StorageError, TenantSlug,
};
use notedthat_storage_s3::S3Storage;
use wiremock::matchers::method;
use wiremock::{Mock, MockServer, ResponseTemplate};

fn error_body(code: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
         <Error><Code>{code}</Code><Message>stub</Message></Error>"
    )
}

/// A store whose one `PUT` S3 answers with `status` and `code`, and the server
/// that has to outlive the request.
async fn refusing_store(status: u16, code: &str) -> (MockServer, S3Storage) {
    let server = MockServer::start().await;
    Mock::given(method("HEAD"))
        .respond_with(ResponseTemplate::new(200).insert_header("etag", "\"old\""))
        .mount(&server)
        .await;
    Mock::given(method("PUT"))
        .respond_with(
            ResponseTemplate::new(status).set_body_raw(error_body(code), "application/xml"),
        )
        .expect(1)
        .mount(&server)
        .await;
    let sdk_config = aws_sdk_s3::config::Builder::new()
        .behavior_version(BehaviorVersion::latest())
        .endpoint_url(server.uri())
        .force_path_style(true)
        .region(Region::new("us-east-1"))
        .credentials_provider(Credentials::new("key", "secret", None, None, "test"))
        .retry_config(RetryConfig::disabled())
        .build();
    let storage = S3Storage::new(
        aws_sdk_s3::Client::from_conf(sdk_config),
        TenantSlug::try_new("test").expect("tenant slug"),
    );
    (server, storage)
}

/// The error of one `PUT` that S3 answers with `status` and `code`.
async fn put_error(status: u16, code: &str, conditionals: ConditionalHeaders) -> StorageError {
    let (_server, storage) = refusing_store(status, code).await;
    storage
        .put_object(
            &KbSlug::try_new("notes").expect("kb slug"),
            &ObjectPath::try_from_str("a.md").expect("object path"),
            Bytes::from_static(b"body"),
            Some("text/markdown"),
            conditionals,
        )
        .await
        .expect_err("the PUT is refused")
}

/// The error of one copy that S3 answers with `status` and `code`.
async fn copy_error(status: u16, code: &str) -> StorageError {
    let (_server, storage) = refusing_store(status, code).await;
    storage
        .copy_object(
            &KbSlug::try_new("notes").expect("kb slug"),
            &ObjectPath::try_from_str("a.md").expect("object path"),
            &ObjectPath::try_from_str("b.md").expect("object path"),
            CopyObjectOptions::default(),
        )
        .await
        .expect_err("the copy is refused")
}

fn if_match() -> ConditionalHeaders {
    ConditionalHeaders {
        if_match: Some("\"old\"".into()),
        ..ConditionalHeaders::default()
    }
}

/// The object named by `If-Match` was deleted meanwhile: the precondition failed.
#[tokio::test]
async fn a_404_to_an_if_match_put_is_a_failed_precondition() {
    let error = put_error(404, "NoSuchKey", if_match()).await;
    assert!(
        matches!(error, StorageError::PreconditionFailed),
        "{error:?}"
    );
}

/// A concurrent conditional write won the race: S3 asks the caller to retry.
#[tokio::test]
async fn a_409_to_a_put_is_a_retryable_backend_answer() {
    let error = put_error(409, "ConditionalRequestConflict", if_match()).await;
    assert!(
        matches!(error, StorageError::BackendUnavailable { .. }),
        "{error:?}"
    );
}

/// Without a precondition a 404 says nothing about one, so it stays what it was.
#[tokio::test]
async fn a_404_to_an_unconditional_put_is_not_a_failed_precondition() {
    let error = put_error(404, "NoSuchKey", ConditionalHeaders::default()).await;
    assert!(
        !matches!(error, StorageError::PreconditionFailed),
        "{error:?}"
    );
}

/// A missing bucket is also a 404, and it is checked before the `If-Match` rule.
#[tokio::test]
async fn a_missing_bucket_on_an_if_match_put_stays_a_missing_bucket() {
    let error = put_error(404, "NoSuchBucket", if_match()).await;
    assert!(
        matches!(error, StorageError::BucketNotFound { .. }),
        "{error:?}"
    );
}

/// Only `ConditionalRequestConflict` is known to be retryable; another 409 is not.
#[tokio::test]
async fn a_409_with_another_code_to_a_put_is_not_a_retryable_backend_answer() {
    let error = put_error(409, "OperationAborted", if_match()).await;
    assert!(
        !matches!(error, StorageError::BackendUnavailable { .. }),
        "{error:?}"
    );
}

/// The copy maps the conflict the same way the put does.
#[tokio::test]
async fn a_409_to_a_copy_is_a_retryable_backend_answer() {
    let error = copy_error(409, "ConditionalRequestConflict").await;
    assert!(
        matches!(error, StorageError::BackendUnavailable { .. }),
        "{error:?}"
    );
}

#[tokio::test]
async fn a_409_with_another_code_to_a_copy_is_not_a_retryable_backend_answer() {
    let error = copy_error(409, "OperationAborted").await;
    assert!(
        !matches!(error, StorageError::BackendUnavailable { .. }),
        "{error:?}"
    );
}
