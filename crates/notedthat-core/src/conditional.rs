//! Raw HTTP conditional request headers as received from the client.
//!
//! Per SPECIFICATIONS.md D9, `NotedThat` forwards these values to the S3 backend without
//! validation. Each field holds the raw header value as a string; the S3 adapter
//! performs any parsing (e.g., HTTP-date conversion for `If-*-Since`). The one
//! normalisation is on reads: [`ConditionalHeaders::for_read`] drops a date condition its
//! `ETag` counterpart supersedes (RFC 9110 §13.2.2). A header that cannot be carried at
//! all, being unreadable or repeated, is refused by
//! [`ConditionalHeaders::from_header_map`] rather than dropped.

use crate::Error;

/// Raw HTTP conditional request headers as received from the client.
///
/// This struct is a carrier per SPECIFICATIONS.md D9 — `NotedThat` forwards these
/// values to the S3 backend without validation, after the read-side precedence
/// normalisation of [`ConditionalHeaders::for_read`]. Each field holds the raw header
/// value as a string; the S3 adapter performs any parsing (e.g., HTTP-date conversion
/// for `If-*-Since`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConditionalHeaders {
    /// Value of the `If-Match` header, if present.
    pub if_match: Option<String>,
    /// Value of the `If-None-Match` header, if present.
    pub if_none_match: Option<String>,
    /// Value of the `If-Modified-Since` header, if present (raw HTTP-date string).
    pub if_modified_since: Option<String>,
    /// Value of the `If-Unmodified-Since` header, if present (raw HTTP-date string).
    pub if_unmodified_since: Option<String>,
}

impl ConditionalHeaders {
    /// Returns true if all four conditional header fields are None.
    pub fn is_empty(&self) -> bool {
        self.if_match.is_none()
            && self.if_none_match.is_none()
            && self.if_modified_since.is_none()
            && self.if_unmodified_since.is_none()
    }

    /// The headers a read evaluates, with each date condition its `ETag` counterpart
    /// supersedes removed.
    ///
    /// RFC 9110 §13.1.3 and §13.1.4: a recipient must ignore `If-Unmodified-Since` when
    /// the request carries `If-Match`, and `If-Modified-Since` when it carries
    /// `If-None-Match`. The `ETag` is the finer validator; HTTP-dates only resolve to a
    /// second, so a changed object and a same-second date would otherwise answer 304.
    /// Every backend reads through this, so they agree whatever S3 does on its own.
    #[must_use]
    pub fn for_read(&self) -> Self {
        Self {
            if_match: self.if_match.clone(),
            if_none_match: self.if_none_match.clone(),
            if_modified_since: self
                .if_modified_since
                .clone()
                .filter(|_| self.if_none_match.is_none()),
            if_unmodified_since: self
                .if_unmodified_since
                .clone()
                .filter(|_| self.if_match.is_none()),
        }
    }

    /// Extracts the four conditional headers from an HTTP `HeaderMap`.
    ///
    /// A header that is absent is `None`. One that is present must be readable text
    /// (visible ASCII) and sent once: a validator that cannot be read matches nothing,
    /// so dropping it would turn a conditional request into an unconditional one.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidInput`] when any of the four headers is not readable text or is
    /// sent on more than one line. A comma-separated list on one line is accepted.
    pub fn from_header_map(headers: &http::HeaderMap) -> Result<Self, Error> {
        Ok(Self {
            if_match: read_once(headers, &http::header::IF_MATCH, "If-Match")?,
            if_none_match: read_once(headers, &http::header::IF_NONE_MATCH, "If-None-Match")?,
            if_modified_since: read_once(
                headers,
                &http::header::IF_MODIFIED_SINCE,
                "If-Modified-Since",
            )?,
            if_unmodified_since: read_once(
                headers,
                &http::header::IF_UNMODIFIED_SINCE,
                "If-Unmodified-Since",
            )?,
        })
    }
}

/// The one value of the header `name`, if it is sent; `label` names it in the error.
fn read_once(
    headers: &http::HeaderMap,
    name: &http::HeaderName,
    label: &str,
) -> Result<Option<String>, Error> {
    let mut values = headers.get_all(name).iter();
    let Some(value) = values.next() else {
        return Ok(None);
    };
    if values.next().is_some() {
        return Err(Error::InvalidInput {
            message: format!("{label} header is repeated; send it once"),
        });
    }
    value
        .to_str()
        .map(|value| Some(value.to_string()))
        .map_err(|_| Error::InvalidInput {
            message: format!("{label} header is not readable text"),
        })
}

// Compile-time trait bound check: ConditionalHeaders must be Send + Sync + Clone + Debug
fn _assert_bounds()
where
    ConditionalHeaders: Send + Sync + Clone + std::fmt::Debug,
{
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_default_all_none() {
        let headers = ConditionalHeaders::default();
        assert_eq!(headers.if_match, None);
        assert_eq!(headers.if_none_match, None);
        assert_eq!(headers.if_modified_since, None);
        assert_eq!(headers.if_unmodified_since, None);
    }

    #[test]
    fn test_default_is_empty() {
        let headers = ConditionalHeaders::default();
        assert!(headers.is_empty());
    }

    #[test]
    fn test_is_empty_false_with_if_match() {
        let headers = ConditionalHeaders {
            if_match: Some("\"abc123\"".to_string()),
            if_none_match: None,
            if_modified_since: None,
            if_unmodified_since: None,
        };
        assert!(!headers.is_empty());
    }

    #[test]
    fn test_is_empty_false_with_if_none_match() {
        let headers = ConditionalHeaders {
            if_match: None,
            if_none_match: Some("\"xyz789\"".to_string()),
            if_modified_since: None,
            if_unmodified_since: None,
        };
        assert!(!headers.is_empty());
    }

    #[test]
    fn test_from_header_map_extracts_if_match() {
        let mut map = http::HeaderMap::new();
        map.insert(
            http::header::IF_MATCH,
            http::HeaderValue::from_static("\"etag-value\""),
        );
        let headers = ConditionalHeaders::from_header_map(&map).expect("readable");
        assert_eq!(headers.if_match, Some("\"etag-value\"".to_string()));
        assert_eq!(headers.if_none_match, None);
        assert_eq!(headers.if_modified_since, None);
        assert_eq!(headers.if_unmodified_since, None);
    }

    #[test]
    fn test_from_header_map_missing_headers() {
        let map = http::HeaderMap::new();
        let headers = ConditionalHeaders::from_header_map(&map).expect("readable");
        assert_eq!(headers, ConditionalHeaders::default());
    }

    #[test]
    fn test_from_header_map_empty_map_is_empty() {
        let map = http::HeaderMap::new();
        let headers = ConditionalHeaders::from_header_map(&map).expect("readable");
        assert!(headers.is_empty());
    }

    #[test]
    fn test_from_header_map_all_four_headers() {
        let mut map = http::HeaderMap::new();
        map.insert(
            http::header::IF_MATCH,
            http::HeaderValue::from_static("\"match-etag\""),
        );
        map.insert(
            http::header::IF_NONE_MATCH,
            http::HeaderValue::from_static("\"none-match-etag\""),
        );
        map.insert(
            http::header::IF_MODIFIED_SINCE,
            http::HeaderValue::from_static("Wed, 21 Oct 2015 07:28:00 GMT"),
        );
        map.insert(
            http::header::IF_UNMODIFIED_SINCE,
            http::HeaderValue::from_static("Wed, 21 Oct 2015 07:28:00 GMT"),
        );

        let headers = ConditionalHeaders::from_header_map(&map).expect("readable");
        assert_eq!(headers.if_match, Some("\"match-etag\"".to_string()));
        assert_eq!(
            headers.if_none_match,
            Some("\"none-match-etag\"".to_string())
        );
        assert_eq!(
            headers.if_modified_since,
            Some("Wed, 21 Oct 2015 07:28:00 GMT".to_string())
        );
        assert_eq!(
            headers.if_unmodified_since,
            Some("Wed, 21 Oct 2015 07:28:00 GMT".to_string())
        );
        assert!(!headers.is_empty());
    }

    #[test]
    fn test_from_header_map_refuses_an_unreadable_header() {
        for name in [
            http::header::IF_MATCH,
            http::header::IF_NONE_MATCH,
            http::header::IF_MODIFIED_SINCE,
            http::header::IF_UNMODIFIED_SINCE,
        ] {
            let mut map = http::HeaderMap::new();
            map.insert(
                name.clone(),
                http::HeaderValue::from_bytes(b"\"stale-\xff\"").expect("valid value"),
            );
            let error = ConditionalHeaders::from_header_map(&map).expect_err(name.as_str());
            assert!(
                matches!(&error, Error::InvalidInput { message } if message.contains("not readable text")),
                "{name}: {error:?}"
            );
        }
    }

    #[test]
    fn test_from_header_map_refuses_a_repeated_header() {
        let mut map = http::HeaderMap::new();
        map.append(
            http::header::IF_MATCH,
            http::HeaderValue::from_static("\"a\""),
        );
        map.append(
            http::header::IF_MATCH,
            http::HeaderValue::from_static("\"b\""),
        );
        let error = ConditionalHeaders::from_header_map(&map).expect_err("repeated");
        assert!(
            matches!(&error, Error::InvalidInput { message } if message.contains("repeated")),
            "{error:?}"
        );
    }

    #[test]
    fn test_from_header_map_accepts_a_list_on_one_line() {
        let mut map = http::HeaderMap::new();
        map.insert(
            http::header::IF_MATCH,
            http::HeaderValue::from_static("\"a\", \"b\""),
        );
        let headers = ConditionalHeaders::from_header_map(&map).expect("one line");
        assert_eq!(headers.if_match.as_deref(), Some("\"a\", \"b\""));
    }

    #[test]
    fn for_read_drops_each_date_its_etag_counterpart_supersedes() {
        let date = "Wed, 21 Oct 2015 07:28:00 GMT".to_string();
        let all = ConditionalHeaders {
            if_match: Some("\"a\"".into()),
            if_none_match: Some("\"b\"".into()),
            if_modified_since: Some(date.clone()),
            if_unmodified_since: Some(date.clone()),
        };
        let read = all.for_read();
        assert_eq!(read.if_match, all.if_match);
        assert_eq!(read.if_none_match, all.if_none_match);
        assert_eq!(read.if_modified_since, None);
        assert_eq!(read.if_unmodified_since, None);

        let dates_only = ConditionalHeaders {
            if_modified_since: Some(date.clone()),
            if_unmodified_since: Some(date),
            ..ConditionalHeaders::default()
        };
        assert_eq!(dates_only.for_read(), dates_only);
    }

    #[test]
    fn test_trait_bounds_send_sync_clone_debug() {
        // This test verifies at compile time that ConditionalHeaders implements
        // Send, Sync, Clone, and Debug. If it doesn't, this won't compile.
        fn assert_send_sync_clone_debug<T: Send + Sync + Clone + std::fmt::Debug>() {}
        assert_send_sync_clone_debug::<ConditionalHeaders>();
    }
}
