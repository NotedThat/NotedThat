//! Axum router wiring for the `WebDAV` surface.

use axum::{Router, middleware::from_fn, middleware::from_fn_with_state, routing::any};
use dav_server::DavHandler;
use notedthat_api_http::bounds::{RequestBounds, bound};
use std::sync::Arc;
use tower::ServiceBuilder;
use tower_http::{
    request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer},
    trace::TraceLayer,
};

use crate::{
    filesystem::WebDavStorage,
    middleware::{
        WEBDAV_PREFIX, basic_auth_middleware, intercept_lock_unlock, intercept_options,
        intercept_propfind_too_large, intercept_read_methods, intercept_write_methods,
    },
    propfind::PropfindListing,
    state::WebDavState,
};

/// Build the `WebDAV` router scoped to `/webdav` and its descendants, with no
/// effective request bounds.
///
/// For routers built outside a running server. The server calls
/// [`build_bounded_router`].
pub fn build_router(state: WebDavState) -> Router {
    build_bounded_router(state, &RequestBounds::unbounded())
}

/// Build the `WebDAV` router, holding every route to `bounds` (D71).
///
/// The layer is applied here, inside this stack, rather than by the caller with
/// `Router::route_layer`, because `route_layer` wraps the whole `MethodRouter` —
/// including the layers below — and would put the bound *outside*
/// `basic_auth_middleware`. An unauthenticated `PROPFIND` would then draw a permit
/// from the semaphore every surface shares before its credential was looked at, which
/// is the starvation the cap exists to prevent and the opposite of what D71 says.
/// Below the auth layer it is also below `SetRequestIdLayer`, so a refusal carries a
/// request id like every other.
pub fn build_bounded_router(state: WebDavState, bounds: &RequestBounds) -> Router {
    let storage_state = Arc::new(state.clone());
    let dav_handler = DavHandler::builder()
        .filesystem(Box::new(WebDavStorage::new(Arc::clone(&storage_state))))
        .autoindex(false)
        .strip_prefix(WEBDAV_PREFIX)
        .build_handler();

    let dav_service = move |req: axum::extract::Request| {
        let handler = dav_handler.clone();
        let storage_state = Arc::clone(&storage_state);
        async move {
            let listing = req.extensions().get::<PropfindListing>().cloned();
            // Always rebuild with the request's principal. The old third arm
            // reused a handler constructed without one, which was safe only
            // while the middleware authorized every request by itself — now
            // that rules are per key, the adapter has to know who is asking.
            let principal = crate::middleware::principal_of(&req);
            let request_config = DavHandler::builder()
                .filesystem(Box::new(WebDavStorage::with_propfind_listing(
                    storage_state,
                    listing,
                    principal,
                )))
                .strip_prefix(WEBDAV_PREFIX);
            handler.handle_with(request_config, req).await
        }
    };

    let dav_route = any(dav_service).layer(
        ServiceBuilder::new()
            .layer(SetRequestIdLayer::x_request_id(MakeRequestUuid))
            .layer(PropagateRequestIdLayer::x_request_id())
            .layer(from_fn_with_state(state.clone(), basic_auth_middleware))
            // Below auth, deliberately — see this function's doc comment.
            .layer(from_fn_with_state(bounds.clone(), bound))
            .layer(TraceLayer::new_for_http())
            .layer(from_fn_with_state(
                state.clone(),
                intercept_propfind_too_large,
            ))
            .layer(from_fn_with_state(state.clone(), intercept_read_methods))
            .layer(from_fn_with_state(state, intercept_write_methods))
            .layer(from_fn(intercept_options))
            .layer(from_fn(intercept_lock_unlock)),
    );

    Router::new()
        .route(WEBDAV_PREFIX, dav_route.clone())
        .route("/webdav/", dav_route.clone())
        .route("/webdav/{*path}", dav_route)
}
