//! Per-method `WebDAV` write handlers (PUT / DELETE / MOVE / COPY / PROPPATCH).

use axum::extract::Request;
use axum::http::{HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use notedthat_core::{
    ConditionalHeaders, KbSlug, ObjectPath, ObjectState, StorageError, evaluate_write_preconditions,
};

use super::errors::{Retry, storage_status, write_error_response};
use super::helpers::names_this_host;
use super::path_validation::{parse_webdav_uri_path, parse_webdav_write_target};
use crate::dav_xml;
use crate::filesystem::{DavTarget, Named, name_in_storage};
use crate::if_header::{IfHeader, TargetVerdict};
use crate::state::WebDavState;

mod copy_move;
mod proppatch;
mod put;

pub(super) use copy_move::{handle_copy, handle_move};
pub(super) use proppatch::handle_proppatch;
pub(super) use put::handle_put;

/// The write a request makes to its one target.
#[derive(Clone, Copy, PartialEq, Eq)]
enum TargetWrite {
    Put,
    Delete,
}

/// Judges the `WebDAV` `If` header (RFC 4918 §10.4) of a request that writes one
/// object, and returns the conditionals the write must carry.
///
/// Without an `If` header this returns `conditionals` untouched and asks storage
/// nothing. Otherwise the target is looked up once, and `If-Match` / `If-None-Match`
/// and the `If` header are judged against what that finds. A request judged on the
/// target's state is pinned to it, so a concurrent change between the lookup and the
/// write fails the write instead of slipping under it: an existing target's `ETag`
/// becomes the write's only `If-Match`, and a PUT to an absent target becomes
/// create-only. A DELETE of an absent target stays unpinned; no backend can delete
/// "only if still absent".
///
/// # Errors
///
/// The status to answer instead: `412` when a precondition fails, the lookup's
/// status when it fails other than with a missing object, `500` when an object has
/// no `ETag`.
async fn apply_if_header(
    state: &WebDavState,
    headers: &HeaderMap,
    if_header: Option<&IfHeader>,
    (kb, path): (&KbSlug, &ObjectPath),
    write: TargetWrite,
    conditionals: ConditionalHeaders,
) -> Result<ConditionalHeaders, StatusCode> {
    let Some(if_header) = if_header else {
        return Ok(conditionals);
    };
    let current = match state
        .storage
        .head_object(kb, path, ConditionalHeaders::default())
        .await
    {
        Ok(meta) => Some(meta.etag.ok_or(StatusCode::INTERNAL_SERVER_ERROR)?),
        Err(StorageError::NotFound { .. }) => None,
        Err(error) => return Err(storage_status(&error)),
    };
    let object_state = current.as_deref().map(|etag| ObjectState {
        etag,
        // Write preconditions never read the dates (see `evaluate_write_preconditions`).
        last_modified: std::time::UNIX_EPOCH,
    });
    if evaluate_write_preconditions(object_state, &conditionals).is_err() {
        return Err(StatusCode::PRECONDITION_FAILED);
    }
    let verdict = if_header.evaluate_for_target(
        |tag| names_request_target(tag, headers, state, kb, path),
        current.as_deref(),
    );
    if verdict == TargetVerdict::Fails {
        return Err(StatusCode::PRECONDITION_FAILED);
    }
    // The client's own entity-tag conditions were just judged against this state too.
    let judged_on_state = verdict == TargetVerdict::HoldsOnETag
        || conditionals.if_match.is_some()
        || conditionals.if_none_match.is_some();
    Ok(match current {
        Some(etag) if judged_on_state => ConditionalHeaders {
            if_match: Some(etag),
            if_none_match: None,
            ..conditionals
        },
        None if judged_on_state && write == TargetWrite::Put => ConditionalHeaders {
            if_match: None,
            if_none_match: Some("*".to_string()),
            ..conditionals
        },
        _ => conditionals,
    })
}

/// Whether the `If` resource tag `tag` names `kb`/`path` on this server: an absolute
/// path, or an absolute URI whose host is the request's.
fn names_request_target(
    tag: &str,
    headers: &HeaderMap,
    state: &WebDavState,
    kb: &KbSlug,
    path: &ObjectPath,
) -> bool {
    let Ok(uri) = tag.parse::<Uri>() else {
        return false;
    };
    names_this_host(headers, &uri) == Ok(true)
        && matches!(
            parse_webdav_uri_path(uri.path(), &state.declared_kbs),
            Ok(DavTarget::Object(tag_kb, tag_path)) if &tag_kb == kb && &tag_path == path
        )
}

pub(super) async fn handle_delete(state: WebDavState, req: Request) -> Response {
    let uri_path = req.uri().path().to_string();
    let Ok((target, as_collection)) = parse_webdav_write_target(&uri_path, &state.declared_kbs)
    else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let (kb, path) = match target {
        DavTarget::Object(kb, path) => (kb, path),
        DavTarget::Root | DavTarget::KbRoot(_) => return StatusCode::BAD_REQUEST.into_response(),
        DavTarget::NonDeclaredKb => return StatusCode::FORBIDDEN.into_response(),
    };
    let Ok(if_header) = IfHeader::from_headers(req.headers()) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let Ok(conditionals) = ConditionalHeaders::from_header_map(req.headers()) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    // Folders are virtual (a key prefix), so a folder delete would be a bulk
    // delete: refused (#281). A missing key spelled as an object still goes
    // through `commit_delete`: idempotent, and the documented retry path. Only the
    // prefix is asked about: a folder hides an object of the same name, as listings do.
    match name_in_storage(state.storage.as_ref(), &kb, &path, true).await {
        Ok(Named::Folder) => {
            return dav_xml::error(StatusCode::FORBIDDEN, "no-collection-delete");
        }
        Ok(Named::Nothing) if as_collection => return StatusCode::NOT_FOUND.into_response(),
        Ok(Named::Object(_) | Named::Nothing) => {}
        Err(error) => return storage_status(&error).into_response(),
    }
    let conditionals = match apply_if_header(
        &state,
        req.headers(),
        if_header.as_ref(),
        (&kb, &path),
        TargetWrite::Delete,
        conditionals,
    )
    .await
    {
        Ok(conditionals) => conditionals,
        Err(status) => return status.into_response(),
    };

    match notedthat_write::commit_delete(
        state.storage.as_ref(),
        &state.sinks(),
        &kb,
        &path,
        conditionals,
    )
    .await
    {
        Ok(()) => StatusCode::NO_CONTENT.into_response(),
        Err(error) => write_error_response(
            error,
            Retry {
                queue_full: "deleted from storage; retry to clear from search index",
                publish_failed: "deleted from storage; change event not published. Retry DELETE to publish.",
            },
        ),
    }
}
