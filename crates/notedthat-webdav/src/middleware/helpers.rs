//! Small helpers shared by the write-method handlers.

use axum::http::uri::Authority;
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use notedthat_core::{KbSlug, ObjectPath};

use crate::dav_xml;
use crate::filesystem::DavTarget;

pub(super) enum TargetError {
    Collection,
    Forbidden,
}

impl TargetError {
    pub(super) fn into_response(self) -> Response {
        match self {
            Self::Collection => dav_xml::error(StatusCode::FORBIDDEN, "no-collection-move"),
            Self::Forbidden => StatusCode::FORBIDDEN.into_response(),
        }
    }
}

pub(super) fn object_target_or_collection_error(
    target: DavTarget,
) -> Result<(KbSlug, ObjectPath), TargetError> {
    match target {
        DavTarget::Object(kb, path) => Ok((kb, path)),
        DavTarget::Root | DavTarget::KbRoot(_) => Err(TargetError::Collection),
        DavTarget::NonDeclaredKb => Err(TargetError::Forbidden),
    }
}

/// Whether `uri` names this server: it carries no authority, or its host is the
/// request's `Host` (port ignored, case-insensitive).
///
/// `host()` drops the port and keeps an IPv6 literal whole, brackets included. An
/// absent `Host` never matches an authority.
///
/// # Errors
///
/// `Err(())` when `uri` carries an authority and the request's `Host` does not parse
/// as one.
pub(super) fn names_this_host(headers: &HeaderMap, uri: &Uri) -> Result<bool, ()> {
    let Some(authority) = uri.authority() else {
        return Ok(true);
    };
    let req_host = headers
        .get("host")
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    let req_authority = match req_host {
        "" => None,
        host => Some(host.parse::<Authority>().map_err(|_| ())?),
    };
    let req_host = req_authority.as_ref().map_or("", Authority::host);
    Ok(req_host.eq_ignore_ascii_case(authority.host()))
}

pub(super) fn response_with_optional_etag(status: StatusCode, etag: Option<String>) -> Response {
    let mut response = status.into_response();
    if let Some(etag) = etag
        && let Ok(value) = HeaderValue::from_str(&etag)
    {
        response.headers_mut().insert("etag", value);
    }
    response
}
