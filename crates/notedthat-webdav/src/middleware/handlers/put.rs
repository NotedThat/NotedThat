use axum::extract::Request;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use notedthat_core::{ConditionalHeaders, StageError, StagedBody};

use crate::filesystem::DavTarget;
use crate::if_header::IfHeader;
use crate::state::WebDavState;

use super::super::errors::{Retry, write_error_response};
use super::super::helpers::response_with_optional_etag;
use super::super::path_validation::parse_webdav_uri_path;
use super::{TargetWrite, apply_if_header};

fn content_length(headers: &HeaderMap) -> Result<Option<u64>, ()> {
    let mut values = headers.get_all("content-length").iter();
    let first = values.next();
    if values.next().is_some() {
        return Err(());
    }
    first
        .map(|value| {
            value
                .to_str()
                .map_err(|_| ())?
                .parse::<u64>()
                .map_err(|_| ())
        })
        .transpose()
}

pub(crate) async fn handle_put(state: WebDavState, req: Request) -> Response {
    let uri_path = req.uri().path().to_string();
    let Ok(target) = parse_webdav_uri_path(&uri_path, &state.declared_kbs) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let (kb, path) = match target {
        DavTarget::Object(kb, path) => (kb, path),
        DavTarget::Root | DavTarget::KbRoot(_) => return StatusCode::BAD_REQUEST.into_response(),
        DavTarget::NonDeclaredKb => return StatusCode::FORBIDDEN.into_response(),
    };
    // A folder may be named `search`; a file may not (#279).
    if path.is_reserved() {
        return StatusCode::BAD_REQUEST.into_response();
    }
    let Ok(if_header) = IfHeader::from_headers(req.headers()) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let content_type = req
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let Ok(conditionals) = ConditionalHeaders::from_header_map(req.headers()) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Ok(expected_len) = content_length(req.headers()) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    if expected_len.is_some_and(|length| length > notedthat_write::MAX_UPLOAD_BYTES) {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    }
    // Judged before the body is staged, so a refused PUT never spools it.
    let conditionals = match apply_if_header(
        &state,
        req.headers(),
        if_header.as_ref(),
        (&kb, &path),
        TargetWrite::Put,
        conditionals,
    )
    .await
    {
        Ok(conditionals) => conditionals,
        Err(status) => return status.into_response(),
    };
    let body = match StagedBody::stage_stream(
        req.into_body().into_data_stream(),
        expected_len,
        notedthat_write::MAX_UPLOAD_BYTES,
        &state.staging_config,
    )
    .await
    {
        Ok(body) => body,
        Err(StageError::TooLarge { .. }) => {
            return StatusCode::PAYLOAD_TOO_LARGE.into_response();
        }
        Err(StageError::LengthMismatch { .. } | StageError::Read { .. }) => {
            return StatusCode::BAD_REQUEST.into_response();
        }
        Err(StageError::Write { .. } | StageError::Config { .. }) => {
            return StatusCode::INSUFFICIENT_STORAGE.into_response();
        }
    };
    match notedthat_write::commit(
        state.storage.as_ref(),
        &state.sinks(),
        &kb,
        &path,
        body,
        content_type.as_deref(),
        conditionals,
    )
    .await
    {
        // The backend says whether the write replaced an object, decided under the
        // same lock as the write itself, so a concurrent PUT cannot make it lie.
        Ok(outcome) => response_with_optional_etag(
            if outcome.created {
                StatusCode::CREATED
            } else {
                StatusCode::NO_CONTENT
            },
            outcome.etag,
        ),
        // A manifest startup would refuse answers 400 with the reason (#98).
        Err(error) => write_error_response(
            error,
            Retry {
                queue_full: "object stored; indexer queue full — retry to re-enqueue",
                publish_failed: "object stored; change event not published. Retry PUT to publish.",
            },
        ),
    }
}
