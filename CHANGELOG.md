# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

NotedThat uses ecosystem-level Semantic Versioning: all 12 crates share a single
version; any breaking change in any crate increments the ecosystem major version.
See [RELEASING.md](RELEASING.md) for the full versioning policy.

## [Unreleased]

## [0.15.0](https://github.com/NotedThat/NotedThat/compare/v0.14.0...v0.15.0) - 2026-12-15

### Added

- *(mcp)* flag a read whose invalid UTF-8 was replaced

### Fixed

- *(storage-s3)* map a conditional put's 404 and 409 instead of answering 500 ([#628](https://github.com/NotedThat/NotedThat/pull/628))
- *(storage-fs)* remove crash-leftover temp files when the root is opened
- *(api-http)* answer a bad query string with the JSON error envelope
- *(webdav)* advertise the write methods a caller holds in OPTIONS
- *(webdav)* answer 400, not 413, when a PROPPATCH body cannot be read
- *(mcp)* cap the search kb list at 64 and stop at the first failure
- *(mcp)* tell move's caller to retry, not delete, a source that changed
- *(server)* redact the embedder URL in config Debug
- *(config)* [**breaking**] refuse a WebDAV username containing ':' at startup

### Other

- *(storage-fs)* count pending fs events per knowledge base instead of scanning
- *(webdav)* replace the router's source-grep tests with a request test
- *(openapi)* declare the 400 on the index health and reconcile routes
- *(api-http)* drop the four DefaultBodyLimit layers no handler reads
- *(api)* say queue.depth counts events being indexed as well as waiting
- *(mcp)* read the write outcome in one helper for append, write and edit
- *(mcp)* document the panics of the test-support client

## [0.14.0](https://github.com/NotedThat/NotedThat/compare/v0.12.3...v0.14.0) - 2026-11-11

### Added

- *(metrics)* gate the alerts' new-series arm on the process start time
- *(metrics)* export MCP session gauges and alert at 80% of the pool
- *(core)* [**breaking**] report whether delete_object found an object
- *(nats)* [**breaking**] shared connection with auth, TLS and stream settings; public event contract
- *(readiness)* probe every knowledge base's bucket, not only the first
- *(api)* generate an OpenAPI 3.1 document for /api/v1

### Fixed

- *(deps)* [**breaking**] bump rmcp to 3.9
- *(mcp)* report the API Content-Type on resources/read
- *(indexer)* [**breaking**] enforce a positive index concurrency and cover the scheduler
- *(api)* [**breaking**] answer 204 when PUT replaces an object
- *(indexer)* report an object whose chunks carry no mime as changed
- name a key's content type from one shared, case-insensitive table
- *(core)* [**breaking**] report an invalid listing cursor as a 400, not a backend outage
- *(core)* keep NamedTempFile's handle instead of reopening the staging file
- *(storage-s3)* log BucketAlreadyExists as a warning instead of "owned by us"
- *(errors)* [**breaking**] answer every storage condition from one status table per surface
- *(api)* bound Last-Modified before formatting it
- *(storage-s3)* percent-encode every reserved byte in the copy source
- *(storage-s3)* redact the secret access key in S3Config and S3Settings Debug
- *(indexer)* re-index an object whose chunks carry no mime instead of skipping it
- *(indexer)* redact the API key in the embedder and Qdrant config Debug
- *(indexer)* treat an object that chunks to nothing as tombstoned
- *(indexer)* a tombstone whose re-read fails still removes its points
- *(indexer)* stamp last-seen only with the state the write path announced
- *(indexer)* a live-key tombstone that fails to index says so
- *(indexer)* [**breaking**] every index event looks again at storage before acting
- *(write)* store a .txt written without a type as text/plain
- [**breaking**] decide the charset label from the bytes at write time, not at read
- *(write)* [**breaking**] report a replace's size from its own write, not a second HEAD
- *(api)* [**breaking**] answer 428 when a required If-Match is missing
- *(nats)* enforce TLS with a pinned CA, install a rustls provider, and floor the duplicate window
- *(nats)* send URL credentials and leave unconfigured stream settings alone
- *(core)* [**breaking**] reserve only root object keys, not folders of the same name
- *(events)* skip an undecodable NATS event instead of ending the stream
- *(api-http)* omit the replace ETag header when the write returned none
- *(webdav)* clamp a modification time past year 9999 instead of panicking
- send fixed text for broker and transport failures and log the detail
- *(api-http)* answer 400, not 413, for a request body that cannot be read
- *(api-http)* [**breaking**] answer path rejections on search and replace in the error envelope
- *(api-http)* [**breaking**] resolve object requests in one extractor and read bodies through one cap
- *(api)* send application/octet-stream on HEAD for an untyped object
- *(api-http)* declare the OpenAPI parameter sets as crate-private markers
- *(api-http)* declare the OpenAPI-only types without dead_code suppressions
- *(api-http)* build the OpenAPI fixtures from AppState::for_tests and regenerate the document
- *(api)* pin the OpenAPI info.version to the API version and renumber to D77
- *(api-http)* [**breaking**] spell an insert point's byte range as */N with X-Insert-Offset
- *(webdav)* refuse an unbounded PROPFIND only on a collection
- *(api)* send Last-Modified on a 304 only when there is no ETag
- *(server)* place OAuth metadata between host and path per RFC 9728
- *(api)* honour If-Range and advertise Accept-Ranges
- *(api)* send ETag and Last-Modified on 304 Not Modified
- *(webdav)* compare the Destination and Host authorities as parsed hosts
- *(webdav)* authorize the COPY/MOVE destination, not only the source
- *(webdav)* list a missing MOVE/COPY source's prefix only once
- *(webdav)* refuse a folder that shadows a file of the same name
- *(webdav)* [**breaking**] refuse folder DELETE, MOVE and COPY with 403
- *(webdav)* serve DAV:error bodies as application/xml
- *(mcp)* keep reserved keys out of resources/list; document WebDAV DELETE
- *(core)* [**breaking**] reserve the root object keys that API routes shadow
- *(webdav)* answer 500 for a non-transient PROPFIND listing failure and log its cause
- *(webdav)* answer 5xx instead of an empty 207 when a PROPFIND listing fails
- *(webdav)* take COPY and MOVE's 201 or 204 from the backend
- *(webdav)* answer PROPPATCH on a folder URL ending in a slash
- *(webdav)* [**breaking**] answer PROPPATCH with 207 Multi-Status instead of 405
- *(webdav)* honour If, If-Match and If-None-Match on COPY and MOVE
- *(webdav)* [**breaking**] treat a missing Depth as infinity and refuse it with 403
- *(mcp)* read a session-less body under the request bounds
- *(mcp)* refuse session-less requests other than initialize
- *(mcp)* wait for the keeper ping's answer so a silent client times out
- *(mcp)* redact the bearer in NotedThatClient Debug
- *(api-http)* end an event stream when its credential expires
- *(mcp)* read an insert point's offset from X-Insert-Offset
- *(config)* [**breaking**] blank numeric settings mean the default and zero is rejected
- *(server)* redact the token, WebDAV password and API keys in config Debug
- *(server)* [**breaking**] refuse to start on a malformed RUST_LOG
- *(core)* have the stub token verifier refuse from valid_until
- *(server)* end an event stream when jsonwebtoken first refuses its token

### Other

- fix the clippy 1.99 lints that fail CI on stable
- use the larger Duration units clippy 1.95 asks for
- release v0.13.0
- Merge pull request #324 from NotedThat/fix/startup-error-once-301
- restructure shared test support so nothing is dead
- keep the credentials fixtures send explicit
- build every fixture Config from Config::for_tests
- *(indexer)* drive one file through Pipeline over ScriptedStorage
- *(core)* add the shared setting parsers to notedthat_core::setting
- *(core)* pin InvalidCursor as a storage outcome, not an error
- *(indexer)* [**breaking**] derive thiserror for StorageError and ProvisionError
- *(core)* derive Deserialize via try_from for KbSlug, TenantSlug and ObjectPath
- *(storage)* make put_object a provided method over put_staged_object
- *(core)* [**breaking**] replace search::ObjectKey with ObjectPath
- *(operations)* state /metrics, session binding and the conditional-write check as current
- use KbManifest::KEY instead of private manifest-key copies
- *(core)* parse each reconcile key once
- *(config)* [**breaking**] declare each setting name once and drop the test-only from_env adapters
- read the clock through core's unix_seconds_i64
- Merge pull request #378 from NotedThat/feat/alerting-rules-186
- *(config)* parse adapter settings with the shared notedthat_core::setting parsers
- *(storage-s3)* pin the S3 InvalidArgument to InvalidCursor mapping on listing
- *(storage-s3)* collect get_object from get_object_stream
- *(storage-s3)* cover the malformed list_objects pages
- *(storage-s3)* find the hex digit to flip instead of a flag loop
- *(storage-fs)* read entry types without an lstat per sibling
- *(indexer)* run the empty-mime reindex test over ScriptedStorage
- *(indexer)* drive per-file indexing tests through Pipeline
- *(indexer)* delete worker_integration's private MockStorage
- *(indexer)* run the per-file worker tests over ScriptedStorage
- *(indexer)* [**breaking**] split IndexerWorker into scheduler and Pipeline
- *(indexer)* type the indexing pipeline's failures
- *(indexer)* [**breaking**] drop the raw-channel IndexQueueSender adapter
- *(indexer)* [**breaking**] drop the never-built QdrantWrapperError::Operation
- *(indexer)* say where the embedder error text really goes
- *(deps)* bump sha2 to 0.11, base64 to 0.23 and testcontainers to 0.28
- *(indexer)* describe the index queue in the event module doc
- *(indexer)* build search errors through their SearchError constructors
- *(indexer)* compare the length in the not-empty assert clippy 1.99 rejects
- say the shared extension table names MCP fallback types for text only
- *(write)* name every extension sniff_content_type infers
- *(write)* check index health when the queue is full or closed
- *(write)* reuse manifest::check_size in commit_copy
- *(write)* send to the index queue through one helper
- *(write)* find replace matches with memchr::memmem
- correct the try_update version in the fetch_update note
- Merge pull request #359 from NotedThat/refactor/cas-rewrite-295
- Merge pull request #339 from NotedThat/fix/delete-cancel-tombstone-277
- correct four # Errors and # Panics sections from review
- *(write)* document errors on the commit paths
- Merge pull request #328 from NotedThat/test/scripted-storage-298
- *(write)* stop reading a discarded 512-byte prefix on every staged upload
- *(nats)* spell a 15-minute retention with Duration::from_mins
- *(nats)* finish the new-crate checklist
- *(events)* unset every inventoried variable in the from_env test
- Merge pull request #312 from NotedThat/fix/unused-deps-302
- *(nats)* give a restricted consumer its own inbox prefix
- *(deps)* bump reqwest to 0.13 and tower-http to 0.7
- *(api-http)* drop the conditional-write paragraph from the HEAD handler
- *(api-http)* say that /browse has search
- *(api-http)* percent-encode paths with the percent-encoding crate
- Merge pull request #375 from NotedThat/fix/reserved-root-keys-279
- Merge pull request #377 from NotedThat/refactor/indexer-worker-fifo-panic-254-255-257
- Merge pull request #329 from NotedThat/fix/embedding-endpoint-v1-271
- Merge pull request #376 from NotedThat/fix/events-mime-essence-370
- Merge pull request #374 from NotedThat/fix/events-stream-expiry-355
- Merge pull request #323 from NotedThat/fix/range-parsing-edge-cases-288
- Merge pull request #327 from NotedThat/fix/untyped-attachments-278
- Merge pull request #372 from NotedThat/fix/head-content-type-354
- Merge pull request #322 from NotedThat/fix/redact-5xx-bodies-282
- Merge pull request #318 from NotedThat/fix/mime-filter-essence-286
- Merge pull request #317 from NotedThat/refactor/app-state-for-tests-297
- document the RFC 9110, 6585, 4918 and 9728 conformance changes
- *(webdav)* split the copy/move precondition check
- *(webdav)* name Copy and Move instead of a delete_source flag
- Merge pull request #332 from NotedThat/fix/propfind-list-errors-274
- *(webdav)* assert the member a served PROPFIND listing must show
- *(deps)* drop async-trait from notedthat-webdav
- *(deps)* drop six unused dependencies
- *(mcp)* derive the object-path encode set from NON_ALPHANUMERIC ([#404](https://github.com/NotedThat/NotedThat/pull/404))
- *(mcp)* drive keep_alive under paused time
- Merge pull request #361 from NotedThat/refactor/range-span-299
- Merge pull request #356 from NotedThat/fix/metis-comments-306
- Merge pull request #353 from NotedThat/fix/subscriptions-token-refresh-291
- *(server)* name each server setting once as a const
- *(server)* parse the backend selectors and metrics switch with notedthat_core::setting
- *(server)* [**breaking**] hold config timeouts as Duration and reuse the indexer's QdrantConfig
- *(server)* pin that each MCP POST answer stream ends with its answer
- *(server)* pin that an MCP tool call fits in a single request permit
- *(server)* name the config defaults instead of repeating literals
- *(server)* reuse the config number parsers instead of inline copies
- Merge pull request #362 from NotedThat/fix/fs-watch-startup-race-341
- Merge pull request #352 from NotedThat/fix/stalled-upload-status-line-340
- Merge pull request #338 from NotedThat/fix/jsonwebtoken-nbf-280
- Merge pull request #321 from NotedThat/fix/config-tests-env-leak-285
- Merge pull request #311 from NotedThat/fix/304-forbid-dead-code
- Merge pull request #360 from NotedThat/fix/drain-timeout-single-source-293
- Merge pull request #313 from NotedThat/test/296-config-for-tests
- *(server)* say when Config::for_tests panics
- *(server)* add Config::for_tests baseline
- Merge pull request #273 from NotedThat/fix/rfc-conformance-244
- *(server)* expect 204 when the Authelia e2e overwrites a seeded file

## [0.13.0](https://github.com/NotedThat/NotedThat/compare/v0.12.3...v0.13.0) - 2026-09-30

### Added

- *(api)* generate an OpenAPI 3.1 document for /api/v1
- *(nats)* [**breaking**] shared connection with auth, TLS and stream settings; public event contract

### Fixed

- *(indexer)* [**breaking**] enforce a positive index concurrency and cover the scheduler
- *(api)* [**breaking**] answer 204 when PUT replaces an object
- *(api)* pin the OpenAPI info.version to the API version and renumber to D77
- *(server)* place OAuth metadata between host and path per RFC 9728
- *(api)* honour If-Range and advertise Accept-Ranges
- *(api)* send ETag and Last-Modified on 304 Not Modified
- *(core)* ignore date preconditions superseded by an ETag condition
- *(storage-s3)* never fail a write over the HEAD that picks 201 or 204
- *(api)* send Last-Modified on a 304 only when there is no ETag
- *(api-http)* match the events mime filter on the media-type essence
- *(indexer)* merge short, heading-only and blank chunks
- *(api)* [**breaking**] answer 428 when a required If-Match is missing
- *(nats)* enforce TLS with a pinned CA, install a rustls provider, and floor the duplicate window
- *(nats)* send URL credentials and leave unconfigured stream settings alone
- *(core)* [**breaking**] reserve only root object keys, not folders of the same name
- *(events)* skip an undecodable NATS event instead of ending the stream
- *(api)* send application/octet-stream on HEAD for an untyped object
- *(api-http)* declare the OpenAPI parameter sets as crate-private markers
- *(api-http)* declare the OpenAPI-only types without dead_code suppressions
- *(api-http)* build the OpenAPI fixtures from AppState::for_tests and regenerate the document
- *(api-http)* [**breaking**] spell an insert point's byte range as */N with X-Insert-Offset
- *(webdav)* refuse an unbounded PROPFIND only on a collection
- *(mcp)* keep reserved keys out of resources/list; document WebDAV DELETE
- *(core)* [**breaking**] reserve the root object keys that API routes shadow
- *(webdav)* answer 500 for a non-transient PROPFIND listing failure and log its cause
- *(webdav)* answer 5xx instead of an empty 207 when a PROPFIND listing fails
- *(webdav)* take COPY and MOVE's 201 or 204 from the backend
- *(webdav)* answer PROPPATCH on a folder URL ending in a slash
- *(webdav)* [**breaking**] answer PROPPATCH with 207 Multi-Status instead of 405
- *(webdav)* honour If, If-Match and If-None-Match on COPY and MOVE
- *(webdav)* [**breaking**] treat a missing Depth as infinity and refuse it with 403
- *(api-http)* end an event stream when its credential expires
- *(mcp)* read an insert point's offset from X-Insert-Offset
- *(core)* have the stub token verifier refuse from valid_until
- *(server)* end an event stream when jsonwebtoken first refuses its token

### Other

- Merge pull request #324 from NotedThat/fix/startup-error-once-301
- restructure shared test support so nothing is dead
- keep the credentials fixtures send explicit
- build every fixture Config from Config::for_tests
- Merge pull request #375 from NotedThat/fix/reserved-root-keys-279
- Merge pull request #374 from NotedThat/fix/events-stream-expiry-355
- Merge pull request #323 from NotedThat/fix/range-parsing-edge-cases-288
- Merge pull request #327 from NotedThat/fix/untyped-attachments-278
- *(events)* say index_failed omits mime when no type is named
- *(events)* say an outcome's mime falls back to the key's suffix type
- Merge pull request #356 from NotedThat/fix/metis-comments-306
- Merge pull request #328 from NotedThat/test/scripted-storage-298
- Merge pull request #318 from NotedThat/fix/mime-filter-essence-286
- *(core)* stop calling conditional headers forwarded verbatim
- *(storage-s3)* document S3Config::from_env errors
- *(deps)* drop six unused dependencies
- Merge pull request #358 from NotedThat/fix/fs-read-one-handle-294
- Merge pull request #377 from NotedThat/refactor/indexer-worker-fifo-panic-254-255-257
- Merge pull request #329 from NotedThat/fix/embedding-endpoint-v1-271
- Merge pull request #314 from NotedThat/fix/placeholder-lint-allows-300
- Merge pull request #326 from NotedThat/fix/collection-not-found-287
- *(indexer)* assert the D72 character bound on the adversarial corpus
- *(indexer)* [**breaking**] remove the unused reference chunker and text-splitter
- Merge pull request #349 from NotedThat/fix/mixed-etag-reindex-276
- Merge pull request #311 from NotedThat/fix/304-forbid-dead-code
- Merge pull request #251 from NotedThat/fix/crlf-paragraph-breaks
- Merge pull request #319 from NotedThat/docs/stale-worker-comments-305
- *(indexer)* name IndexerWorker::handle as where terminal failures are logged
- Merge pull request #310 from NotedThat/fix/stale-lockfile-283
- *(deps)* refresh Cargo.lock and raise the MSRV to 1.94.1
- Merge pull request #273 from NotedThat/fix/rfc-conformance-244
- *(indexer)* state what D72's chunk merging guarantees
- Merge pull request #359 from NotedThat/refactor/cas-rewrite-295
- Merge pull request #339 from NotedThat/fix/delete-cancel-tombstone-277
- correct four # Errors and # Panics sections from review
- *(write)* document errors on the commit paths
- *(write)* stop reading a discarded 512-byte prefix on every staged upload
- *(nats)* spell a 15-minute retention with Duration::from_mins
- *(nats)* finish the new-crate checklist
- *(events)* unset every inventoried variable in the from_env test
- Merge pull request #312 from NotedThat/fix/unused-deps-302
- *(nats)* give a restricted consumer its own inbox prefix
- Merge pull request #376 from NotedThat/fix/events-mime-essence-370
- Merge pull request #372 from NotedThat/fix/head-content-type-354
- Merge pull request #322 from NotedThat/fix/redact-5xx-bodies-282
- Merge pull request #317 from NotedThat/refactor/app-state-for-tests-297
- document the RFC 9110, 6585, 4918 and 9728 conformance changes
- Merge pull request #332 from NotedThat/fix/propfind-list-errors-274
- *(webdav)* assert the member a served PROPFIND listing must show
- *(deps)* drop async-trait from notedthat-webdav
- Merge pull request #361 from NotedThat/refactor/range-span-299
- Merge pull request #353 from NotedThat/fix/subscriptions-token-refresh-291
- Merge pull request #362 from NotedThat/fix/fs-watch-startup-race-341
- Merge pull request #352 from NotedThat/fix/stalled-upload-status-line-340
- Merge pull request #338 from NotedThat/fix/jsonwebtoken-nbf-280
- Merge pull request #321 from NotedThat/fix/config-tests-env-leak-285
- Merge pull request #360 from NotedThat/fix/drain-timeout-single-source-293
- Merge pull request #313 from NotedThat/test/296-config-for-tests
- *(server)* say when Config::for_tests panics
- *(server)* add Config::for_tests baseline
- *(server)* expect 204 when the Authelia e2e overwrites a seeded file

## [0.12.3](https://github.com/NotedThat/NotedThat/compare/v0.12.2...v0.12.3) - 2026-09-28

### Added

- *(indexer)* configure parallel file indexing

### Fixed

- *(indexer)* retain queue permits while handling events

### Other

- Merge pull request #238 from NotedThat/feat/index-concurrency
- *(metrics)* catalogue indexer in-flight gauge
- *(indexer)* remove unused queue allocations

## [0.12.2](https://github.com/NotedThat/NotedThat/compare/v0.12.1...v0.12.2) - 2026-09-28

### Other

- Merge pull request #232 from NotedThat/feat/browse-search-228

## [0.12.1](https://github.com/NotedThat/NotedThat/compare/v0.12.0...v0.12.1) - 2026-09-28

### Fixed

- *(api)* declare UTF-8 for textual object reads

## [0.12.0](https://github.com/NotedThat/NotedThat/compare/v0.11.0...v0.12.0) - 2026-09-26

### Added

- *(server)* settings for request timeouts and the in-flight cap ([#192](https://github.com/NotedThat/NotedThat/pull/192))
- *(api-http)* bound a request's time to response head and the requests in flight ([#192](https://github.com/NotedThat/NotedThat/pull/192))
- *(storage-s3)* [**breaking**] ask the probe both halves of the question
- *(storage-s3)* [**breaking**] ask a bucket whether it enforces conditional writes
- *(server)* bound every route that answers once, leave the streams out by routing ([#192](https://github.com/NotedThat/NotedThat/pull/192))
- *(server)* [**breaking**] refuse to start on a bucket that does not enforce conditional writes
- *(server)* time out a connection that does not send its request head ([#192](https://github.com/NotedThat/NotedThat/pull/192))

### Fixed

- *(bounds)* stop the deadline eating uploads, and put it behind auth
- *(api-http)* spell the unbounded timeout in hours, as clippy 1.98 asks
- *(mcp)* pin the owner set by type, and correct what a 404 promises
- *(test)* give the conditional-write E2E the request_bounds field

### Other

- Merge pull request #198 from NotedThat/feat/pin-base-image-digests
- declare rust-version 1.91.1 and prove it in CI
- renumber the request bounds decision to D71
- Merge pull request #196 from NotedThat/feat/s3-conditional-write-probe
- *(mcp)* pin the stalled tool call on the server's 504, not reqwest's
- *(mcp)* refuse a session to every other principal, anonymous included
- *(server)* the request bounds end to end ([#192](https://github.com/NotedThat/NotedThat/pull/192))

## [0.11.0](https://github.com/NotedThat/NotedThat/compare/v0.10.0...v0.11.0) - 2026-09-24

### Added

- *(server)* NOTEDTHAT_METRICS_ENABLED and NOTEDTHAT_METRICS_LISTEN_ADDR
- *(mcp)* [**breaking**] NOTEDTHAT_MCP_MAX_SESSIONS sizes the session bound
- *(core)* the metric names, labels and histogram buckets the catalogue is made of
- *(indexer,storage-fs)* index queue, reconciliation and watch metrics
- *(server)* meter the storage, vector store, embedder and event log
- *(api-http)* request, search and events metrics
- *(mcp)* [**breaking**] a session answers only to the principal that opened it
- *(server)* serve the Prometheus exposition on a listener of its own

### Fixed

- *(metrics)* count a call the caller gave up on, instead of losing it
- *(server)* four findings from the PR review
- *(mcp)* let rmcp answer a refused session, and say so when one is unowned
- *(server)* join the metrics listener on the way out of a failed run
- *(metrics)* an empty NOTEDTHAT_METRICS_LISTEN_ADDR is no address
- *(metrics)* use Waker::noop() in the cancellation test
- *(server)* install the recorder before anything has a measurement to record

### Other

- Merge pull request #181 from NotedThat/feat/mcp-session-binding
- the metrics facade and the Prometheus exporter as workspace dependencies
- renumber the metrics listener decision to D69
- *(mcp)* another principal is refused a session, and a refresh keeps one
- *(server)* the metrics listener, and that the exposition leaks no identifiers
- correct the max-sessions default and a misplaced doc comment

## [0.10.0](https://github.com/NotedThat/NotedThat/compare/v0.9.0...v0.10.0) - 2026-09-23

### Added

- *(mcp)* resources/subscribe, unsubscribe and listChanged fed by the object change events
- *(mcp)* [**breaking**] stateful streamable HTTP sessions at /mcp
- *(core)* reconcile — the two-cursor comparison and a backend-agnostic ETag walk
- *(storage-s3)* NOTEDTHAT_S3_RECONCILE switches the startup pass
- *(storage-s3)* list_objects reports each object's ETag
- *(api-http)* POST /knowledgebases/{kb}/index/reconcile for the service token
- *(mcp)* incremental SSE frame parser
- *(server)* reconcile every knowledge base against its bucket on the s3 backend

### Fixed

- address review on the s3 reconciliation pass
- *(mcp)* the keeper's stand-down tests and releases under one lock
- *(mcp)* stand the keeper down when the last subscription goes
- *(mcp)* address review on subscriptions and the stateful transport

### Other

- *(mcp)* one MCP session client for every HTTP suite
- record D67 — s3 reconciliation on startup and on demand
- Merge pull request #173 from NotedThat/feat/s3-reconcile
- *(storage-fs)* reconcile is a thin wrapper over core's comparison
- record MCP resource subscriptions on stateful sessions as D66
- *(server)* the s3 pass indexes, forgets and reports, with and without Docker

## [0.9.0](https://github.com/NotedThat/NotedThat/compare/v0.8.0...v0.9.0) - 2026-09-22

### Added

- [**breaking**] /readyz reports storage, search and events from a background prober
- *(core)* add object.indexed and object.index_failed events and the indexer source
- *(core)* [**breaking**] add Storage::probe for readiness checks
- *(indexer)* publish object.indexed and object.index_failed when an upsert or refresh completes
- *(indexer)* [**breaking**] add VectorStore::probe backed by Qdrant health_check
- *(api-http)* select and gate the index outcome events on the events stream
- *(api-http)* /readyz says degraded at the top when a check is

### Fixed

- *(storage)* the readiness probes answer through the same bucket lookup as every operation
- *(core)* a display_name is not blank and carries no control characters; pin the two live read-path branches
- *(server)* shutdown interrupts a readiness probe in flight; a gone bucket is degraded, not unready
- *(write)* a refused publish still enqueues the index work
- *(write)* publish the change event before enqueueing the index work
- *(server)* a readiness probe that hangs is waited for, not restarted every tick
- *(server)* [**breaking**] refuse to start when a Qdrant collection cannot be provisioned

### Other

- renumber the index outcome events decision to D65
- *(core)* one rule for the manifest's two free-text fields
- *(core)* [**breaking**] validate manifest display_name on load; remove the unused Kb struct
- *(events)* a verdict for a newer version supersedes an older write; publish-first leaves a refused write unindexed
- *(events)* round-trip the index outcome events through both logs
- index freshness has an address — GET …/index (D62), not a process-wide probe
- *(webdav)* [**breaking**] port WebDavFile read-path tests to StorageReadFile and delete the dead module
- *(mcp)* tell agents a write is searchable once object.indexed arrives
- *(server)* a write is announced, then indexed, then searchable

## [0.8.0](https://github.com/NotedThat/NotedThat/compare/v0.7.2...v0.8.0) - 2026-09-21

### Added

- [**breaking**] remove the notedthat-mcp-stdio binary; MCP is streamable HTTP only
- *(api-http)* expose index health at GET /knowledgebases/{kb}/index; add MCP index_status
- *(server,mcp-stdio)* NOTEDTHAT_MCP_MAX_READ_BYTES
- *(mcp)* admit the anonymous caller where the manifests admit one
- *(api-http)* a manifest is validated when it is written, not only at the next boot
- *(core)* [**breaking**] carry a description in the knowledge base manifest and list knowledge bases as objects
- *(indexer)* keep a per-knowledge-base index health record
- *(mcp)* return the read's own ETag and totals as structured content

### Fixed

- *(api-http)* reconcile counts go only to a caller who may list the whole knowledge base
- *(search)* [**breaking**] refuse unknown body keys; expose every filter over MCP
- *(core)* the in-memory storage double refuses an unprovisioned knowledge base
- *(core)* forbid hyphens in tenant slugs so bucket names are injective
- *(api-http)* a refused Range header says why
- *(core)* [**breaking**] reject multi-range byte reads and carry one range through Storage
- *(storage-s3)* map NoSuchBucket to BucketNotFound
- *(storage-fs)* an unreadable knowledge-base directory is unavailable, not gone
- *(storage-fs)* answer a missing knowledge-base directory with BucketNotFound
- *(indexer)* a reconciliation pass over one prefix says so
- *(indexer)* pending counts queued and in-flight work, from two monotonic counters
- *(write)* the manifest is validated wherever its bytes are stored
- *(api-http)* the failure summary and a pass's scope follow the list grant
- *(api-http)* a bucket-not-found reached through CoreError names no bucket
- *(api-http)* a missing bucket's 404 names neither the bucket nor the tenant
- *(mcp)* an over-budget move says how to move, not how to read
- *(mcp)* read's slice end comes from the body; structuredContent carries the text
- *(mcp)* bound every object read by the client's read budget
- *(mcp)* a newer adapter still lists a server that sends bare slugs
- *(server,mcp-stdio)* an empty NOTEDTHAT_MCP_MAX_READ_BYTES is the default

### Other

- rebase over #153–#157 — client_for as the Caller match, the read-budget e2e cases on McpSession, eleven tools
- *(notedthat)* McpSession builds every request the same way
- *(mcp)* read metadata end to end; oversized reads are redirected to slices
- *(mcp)* assert the anonymous listing by slug; renumber the decision to D59
- *(search)* match backticked field names so the accepted-key assertions are not vacuous
- renumber the tenant-slug decision to D58
- *(storage-fs)* a refused write is best-effort, not a guarantee
- *(storage)* a missing bucket is BucketNotFound on every backend
- Merge pull request #151 from NotedThat/fix/reject-multi-range-reads
- dev-dependencies on workspace crates carry no version; name an unpublished crate up front
- *(write)* the test-support dev-dependency on core carries no version
- *(api-http)* the missing-bucket fixture from #152 carries index_health
- *(api-http)* the missing-bucket fixture from #152 carries kb_details
- *(api-http,webdav)* a manifest startup would refuse is refused on every surface
- *(api-http)* describe MCP and WebDAV in /llms.txt, not only the HTTP API
- *(mcp)* say what a client actually receives for an unknown search argument
- *(mcp)* the filter parity check round-trips the API's filter through the tool type
- *(server)* cargo install notedthat installs one binary
- *(server)* the env-key inventory counts NOTEDTHAT_MCP_ANONYMOUS and NOTEDTHAT_MCP_MAX_READ_BYTES

## [0.7.2](https://github.com/NotedThat/NotedThat/compare/v0.7.1...v0.7.2) - 2026-09-21

### Other

- Merge pull request #150 from NotedThat/chore/inherit-workspace-metadata
- inherit homepage and authors from the workspace in every crate

## [0.7.1](https://github.com/NotedThat/NotedThat/compare/v0.7.0...v0.7.1) - 2026-09-21

### Added

- *(server)* NOTEDTHAT_EVENTS_BACKEND selector, NATS adapter and wiring
- *(api-http)* stream object change events over SSE per knowledge base
- *(indexer)* announce detected fs changes from the worker, once
- *(write)* publish object change events beside the index enqueue
- *(events)* notedthat-events crate with the memory ring adapter
- *(core)* object change event types and the EventPublisher trait

### Fixed

- *(events)* never skip an event on reconnect; a position ahead of the log is gone

### Other

- Merge pull request #141 from NotedThat/feat/object-change-events
- *(events)* renumber the decision to D55 and pin the crate at the workspace version
- *(events)* one integration suite over the memory ring and a real JetStream stream
- object change events — endpoint, backend selector, D54, overlay, example
- *(server)* two replicas on one NATS stream replay and expire events
- *(server)* events E2E over the memory log and the fs watcher

## [0.7.0](https://github.com/NotedThat/NotedThat/compare/v0.6.0...v0.7.0) - 2026-09-14

### Added

- *(mcp)* [**breaking**] search a list of knowledge bases in one call

### Fixed

- *(mcp)* drop the cap on the number of knowledge bases per search
- *(mcp)* cap and pace the multi-KB search fan-out

### Other

- Merge pull request #138 from NotedThat/feat/mcp-search-multi-kb
- *(mcp)* share the knowledge-base listing on the client

## [0.6.0](https://github.com/NotedThat/NotedThat/compare/v0.5.0...v0.6.0) - 2026-09-14

### Added

- *(server)* OIDC verifier with discovery, a cached JWKS and settings
- *(core)* [**breaking**] Authenticator with a pluggable bearer-token verifier
- *(core)* [**breaking**] deny rules (`may_not`) with deny-overrides evaluation
- *(core)* [**breaking**] identity-bearing principals and group/user rule subjects
- *(mcp)* act as the calling identity on the API
- *(server)* trust an internal CA for the issuer via NOTEDTHAT_OIDC_CA_CERT

### Fixed

- *(mcp)* refuse an HTTP call without a caller token instead of acting as the server

### Other

- *(server)* Authelia-backed OIDC e2e, Compose overlay and manual QA

## [0.5.0](https://github.com/NotedThat/NotedThat/compare/v0.4.0...v0.5.0) - 2026-09-10

### Added

- *(api-http)* add no-JavaScript, grant-filtered `/browse` search
- *(core)* [**breaking**] replace manifest public_read with path-scoped access rules
- *(core)* add the manifest access policy model
- *(core)* add glob key patterns for access rules
- *(api-http)* serve an HTML browse surface at /browse

### Fixed

- *(core)* drop the manual counter from the glob literal matcher
- *(api-http)* [**breaking**] answer an anonymous denial with the undeclared-slug 404
- *(api-http)* render a truncated browse folder instead of denying it
- *(api-http)* scan a browse page from the grant rather than the root
- *(api-http)* compare a listing prefix against the grant on a segment boundary
- *(mcp)* map HTTP 403 to a forbidden tool error

### Other

- renumber this branch's decisions around main's D50
- *(core)* share the directory rollup between surfaces
- *(api-http)* make the route backstop cover the credentialed principal
- *(api-http)* mark the browse page title raw, and sanitise it
- describe access rules and the browse surface
- *(server)* assert the concealed 404 on the cross-surface access suite
- *(server)* browse a knowledge base end to end

## [0.4.0](https://github.com/NotedThat/NotedThat/compare/v0.3.1...v0.4.0) - 2026-09-10

### Added

- *(storage-fs)* make watching configurable
- *(storage-fs)* watch the tree for out-of-band changes
- *(storage-fs)* reconcile a knowledge base against its index
- *(indexer)* [**breaking**] skip re-indexing an object whose content has not changed
- *(indexer)* [**breaking**] report which objects a collection has indexed
- *(server)* index changes made to the filesystem tree directly

### Fixed

- *(storage-fs)* charge pending capacity to the knowledge base that pays for it
- *(storage-fs)* drop a removed directory's descendants from the watch set
- *(storage-fs)* stop reconciliation reporting the manifest every pass
- *(indexer)* tell a missing collection apart from an empty one

### Other

- *(storage-s3)* say where this crate's backend tests went
- *(storage)* cover list_objects pagination, and stop over-promising the rest
- *(storage)* run one integration suite against both real backends
- Merge pull request #119 from NotedThat/feat/file-watch
- say what these four comments' code actually does
- record filesystem watching and its limits
- *(indexer)* pin the order indexed_objects returns

## [0.3.1](https://github.com/NotedThat/NotedThat/compare/v0.3.0...v0.3.1) - 2026-09-09

### Added

- *(server)* accept a command-line flag for every setting
- *(mcp-stdio)* accept --url and --token

### Other

- *(config)* document the command line and its precedence
- *(cli)* cover flag-over-environment precedence end to end
- *(config)* separate environment reading from validation

## [0.3.0](https://github.com/NotedThat/NotedThat/compare/v0.2.0...v0.3.0) - 2026-09-09

### Added

- *(server)* [**breaking**] select the storage backend from the environment

### Fixed

- *(storage-s3)* serve the first byte range and map a missing copy source

### Other

- *(release)* make notedthat the release facade
- drop two leftovers the filesystem review turned up
- *(storage-fs)* pin the SeaweedFS quirks the conformance suite found
- *(storage-fs)* assert the storage backends agree, and fix the substitute
- *(core)* share precondition and ETag logic across backends
- *(server)* run the API over the filesystem backend end to end

## [0.2.0](https://github.com/NotedThat/NotedThat/compare/v0.1.6...v0.2.0) - 2026-09-09

### Added

- *(notedthat)* [**breaking**] ship both binaries from a new distribution crate
- *(server)* [**breaking**] reject removed listener environment variables
- *(server)* [**breaking**] unify HTTP surfaces on one listener

### Fixed

- *(api-http)* restore observability on the unauthenticated root routes

### Other

- *(api-http)* declare each API route once
- *(api-http)* name the route prefixes once
- *(webdav)* cover COPY/MOVE destination confinement to /webdav
- *(mcp)* remove the unreachable SSE refusal predicate

### Added

- *(notedthat)* new distribution crate owning both published binaries;
  `cargo install notedthat` installs `notedthat-server` and `notedthat-mcp-stdio`.
- *(mcp-stdio)* `run()`, the MCP-over-stdio entry point, promoted from the binary
  into the library.

### Changed

- *(release)* `notedthat` is now the workspace's only cargo-dist app. Each target
  ships one `notedthat-<target>` archive carrying both binaries, behind a single
  `notedthat-installer.sh` / `.ps1`, replacing the per-binary archives and installers.

### Removed

- *(server)* **Breaking:** `notedthat-server` no longer has a binary target.
  Install the binary with `cargo install notedthat`.
- *(mcp-stdio)* **Breaking:** `notedthat-mcp-stdio` no longer has a binary target.
  `cargo install notedthat-mcp-stdio` no longer installs anything; use
  `cargo install notedthat`. The binary name is unchanged, so MCP client
  configuration needs no edits.
- *(server)* `build.rs`, which synthesized `CARGO_BIN_EXE_notedthat-mcp-stdio` for a
  cross-package dev-dependency. The suites that drive the binaries now live in the
  package that declares them, which also removes the server ↔ mcp-stdio
  dev-dependency cycle.

## [0.1.6](https://github.com/NotedThat/NotedThat/compare/v0.1.5...v0.1.6) - 2026-07-14

### Added

- *(api)* add LLM navigation document
- *(api)* enforce manifest-controlled public reads
- *(core)* add manifest public-read policy
- *(okf)* index concept metadata and expose search filters

### Fixed

- *(server)* drain indexer during container shutdown
- *(mcp)* prevent self-move deletion
- *(docker)* package MCP stdio and expose tuning
- *(docker)* use default upload staging directory
- *(indexer)* preserve streaming heading boundaries
- *(webdav)* infer MIME from COPY destination
- *(server)* configure shared disk-backed upload staging
- *(indexer)* stream snapshots and remove obsolete chunks after batches
- *(webdav)* protect mutations and reuse PROPFIND listings
- *(storage)* stage large bodies and use conditional native copies
- *(mcp)* return a ready future when listing tools
- *(indexer)* clear stale hits when replacement chunks exceed limits
- *(indexer)* backfill payload indexes on an existing collection
- *(indexer)* set an explicit Qdrant client timeout
- *(indexer)* keep the Qdrant message on write and DDL paths
- *(release)* define [profile.dist] required by cargo-dist
- *(server)* restore staging-first startup and gate the test seam
- *(ci)* restore the auto-release path
- harden public-read authorization boundaries

### Other

- clarify local deployment flows
- *(indexer)* await all expected payload indexes
- *(okf)* document search behavior and upgrade steps
- *(server)* isolate storage for multi-chunk integration tests
- wait on readiness signals in container-backed tests
- split HTTP/WebDAV modules and share storage test helpers
- document manifest-controlled public reads
- *(webdav)* replace the SeaweedFS testcontainer with InMemoryStorage
- *(indexer)* add a VectorStore seam and mock the Qdrant suites
- *(server)* run the E2E suites over injected in-process backends
- *(indexer)* pin InMemoryVectorStore against Qdrant with a conformance suite
- pin the stress skip set and close the release-plz index race
- correct what the converted suites actually run against

## [0.1.5](https://github.com/NotedThat/NotedThat/compare/v0.1.4...v0.1.5) - 2026-07-14

### Fixed

- *(release)* rewrite release.yml build job to match cargo-dist v0.32.0 schema

## [0.1.4](https://github.com/NotedThat/NotedThat/compare/v0.1.3...v0.1.4) - 2026-07-14

### Fixed

- *(server)* backtick WebDAV in main.rs docstring for clippy::doc-markdown
- *(release)* expand main.rs docstring to cross release-plz packaged-file filter

## [0.1.3](https://github.com/NotedThat/NotedThat/compare/v0.1.2...v0.1.3) - 2026-07-14

### Other

- *(clippy)* use assert_eq! for rust 1.97 manual_assert_eq lint

## [0.1.2](https://github.com/NotedThat/NotedThat/compare/v0.1.1...v0.1.2) - 2026-07-08

### Fixed

- *(release)* add description to 4 crates required by crates.io
- *(release)* add version specs to internal path deps for cargo publish

## [0.1.1](https://github.com/NotedThat/NotedThat/compare/v0.1.0...v0.1.1) - 2026-07-08

### Fixed

- *(write)* sniff .MD/.MARKDOWN as text/markdown (case-insensitive extension match)

### CI

- align release-plz jobs with upstream quickstart (drop wrong needs + concurrency)
- *(release)* invoke 'dist' instead of 'cargo dist' (cargo-dist executable renamed)

## [0.1.0](https://github.com/NotedThat/NotedThat/releases/tag/v0.1.0) - 2026-07-07

### Added

- *(storage-s3)* expose list continuation tokens
- *(storage-s3)* forward Range header to aws-sdk-s3, extract Content-Range/ETag
- *(storage-s3)* forward conditional headers and map 304/412/416 via SdkError inspection
- *(core)* extend Storage trait signatures for Range and ConditionalHeaders (BREAKING)
- *(storage-s3)* implement Storage trait against aws-sdk-s3 — closes #6
- *(indexer)* implement HybridSearcher::search with RRF fusion and error mapping
- *(indexer)* HybridSearcher struct scaffolding
- *(indexer)* translate SearchFilter to qdrant Filter
- *(indexer)* utf8-safe preview truncation
- *(indexer)* add Searcher trait
- *(indexer)* populate sparse_bm25 vector and extend payload (mime, tags, content_hash, text); add mime payload index
- *(indexer)* IndexerWorker task loop with Upsert/Tombstone handlers and drain-on-shutdown
- *(indexer)* QdrantProvisioner with idempotent ensure_collection and manifest cross-check
- *(indexer)* OpenAI-compatible embedder client with retry
- *(indexer)* thin QdrantClient wrapper and QdrantConfig
- *(indexer)* heading-aware markdown chunker with byte offsets
- *(indexer)* re-export Embedder and EmbedderError from lib.rs
- *(indexer)* add Embedder trait and EmbedderError enum
- *(indexer)* add Chunk type and stub chunker function
- *(indexer)* add IndexEvent enum for the async indexing queue
- *(write)* add replace() helper — server-side match/splice with two-ETag CAS (issue #39)
- *(write)* add ReplaceNoMatch + ReplaceAmbiguous WriteError variants + ReplaceOutcome (issue #39)
- *(write)* patch() bounded 2× retry on HEAD→GET / GET→PUT window 412
- *(write)* patch() primitive for line/byte/append splice with head_etag CAS anchor
- *(write)* WriteError PATCH variants + ApiError mapping
- *(api-http)* POST /replace/{*path} route + handler (issue #39)
- *(api-http)* add ReplaceAmbiguousBody for ambiguous_match count (issue #39)
- *(api-http)* PATCH error mapping + 416 line-mode headers
- *(api-http)* PATCH /api/v1/knowledgebases/{kb}/{path} route
- *(api-http)* 400/416 line-mode errors + X-Content-Range-Bytes on 416
- *(api-http)* emit Content-Range: lines + X-Content-Range-Bytes on line-mode 206
- *(api-http)* GET slices object with Range: lines=…
- *(server)* NOTEDTHAT_MAX_PATCHABLE_SIZE config (default 100 MiB)
- *(api)* accept opaque list cursor and return next_cursor
- *(api-http)* wire POST /search route with per-route body limit; promote lookup_kb to pub(crate)
- *(api-http)* search_kb handler with envelope-consistent errors
- *(api-http)* add searcher field to AppState
- *(api-http)* enqueue IndexEvent::Tombstone in DELETE handler
- *(api-http)* enqueue IndexEvent::Upsert in commit() after successful put
- *(api-http)* add AppState.indexer_tx and thread through test helpers
- *(api-http)* HEAD handler emits ETag and forwards conditionals
- *(api-http)* DELETE handler forwards If-Match and maps 412
- *(api-http)* extend InMemoryStorage mock with ETag, range slicing, precondition evaluation
- *(api-http)* extend commit() signature with ConditionalHeaders (BREAKING)
- *(api-http)* implement axum router with static Bearer auth — closes #7
- *(api-http)* add axum router skeleton, Bearer middleware, InMemoryStorage mock
- *(mcp-stdio)* fail-fast env var validation with specific error messages
- *(mcp-stdio)* stdio binary wiring with tracing→stderr
- *(server)* host mcp streamable http listener
- *(server)* add mcp http listener configuration
- *(server)* dual axum listeners with coordinated shutdown
- *(server)* add WebDAV config (listen addr + basic auth creds)
- *(server)* wire HybridSearcher construction
- *(server)* wire indexer worker with Qdrant provisioning and drain-then-signal shutdown
- *(server)* parse Qdrant and Embedding env vars
- *(server)* fail-fast startup + graceful shutdown — closes #8
- *(server)* Config struct with env parsing — partial closes #8
- `replace` MCP tool for content-based string replacement without byte/line coordinates (closes #39)
- `edit` MCP tool extended with optional byte-range args (`byte_start`, `byte_end`) alongside existing line-range args (closes #40)
- M9 milestone complete: MCP surface now exposes 10 tools total

### Fixed

- *(webdav)* map operation-specific indexer backpressure to 503
- *(storage-s3)* handle BucketAlreadyExists in ensure_bucket (SeaweedFS 4.18 with IAM)
- *(storage-s3)* add SeaweedFS IAM config to integration testcontainer (4.18 requires auth)
- add missing aws-sdk-s3 runtime features; fix clippy and fmt violations
- *(write)* surface indexer queue overflow with operation-specific WriteError variants
- *(m5)* address final wave review findings
- *(lint)* resolve clippy warnings across workspace
- *(indexer)* resolve clippy and rustfmt issues from F2 review
- satisfy clippy 1.96 (map_unwrap_or, duration_suboptimal_units)
- *(api-http)* POST to non-replace path returns 404 not 405; cargo fmt (issue #39)
- *(api-http)* map operation-specific indexer backpressure to 503
- *(api-http)* fix clippy lints in handler tests
- *(api-http)* fix cast_possible_wrap clippy lint in current_unix_seconds
- *(api-http)* fix clippy and fmt issues in M3 handler tests
- *(webdav,fmt)* add PROPFIND matrix coverage, fix stale doc comment, apply cargo fmt ([#36](https://github.com/NotedThat/NotedThat/pull/36))
- *(mcp-stdio-tests)* add m8 config fields to e2e test fixtures
- remaining clippy warnings for m8 delivery
- *(mcp-stdio)* clippy fixes in binary and test files
- *(server)* update stale M7 tool count to M9 (10 tools) in cross-surface E2E (issue #39)
- *(server)* resolve clippy warnings for m8 delivery
- *(mcp)* resolve clippy warnings for m8 delivery
- *(server)* add auth to WebDAV readiness probe in E2E test
- *(server)* resolve clippy warnings in cross-surface E2E test
- *(server)* resolve clippy warnings in run.rs (doc backticks + function length)
- *(server)* add SeaweedFS IAM config to e2e testcontainer (4.18 requires auth)
- *(server)* fix if_not_else and needless_pass_by_value clippy lints

### Other

- *(test)* update WebDAV test comments to use nt: namespace
- apply cargo fmt to storage-s3 integration tests
- *(storage-s3)* SeaweedFS integration tests for M3 scenarios
- apply cargo fmt across workspace
- add integration-test job with SeaweedFS testcontainer + integration tests
- fix clippy missing_docs, fmt, gitignore; commit Cargo.lock
- clean crate descriptions (remove phase-specific noise)
- *(storage-s3)* scaffold empty crate
- *(api)* paginate in-memory list storage with opaque cursors
- *(indexer)* searcher integration test with testcontainer
- *(indexer)* Qdrant testcontainer integration tests for provisioner + upsert + tombstone
- *(indexer)* worker E2E integration tests with chaos, backpressure, and drain-on-shutdown
- cargo fmt formatting adjustments
- *(indexer)* add crate deps and module skeleton
- *(indexer)* scaffold empty crate
- *(write)* RED replace() CAS + size cap + backpressure scenarios (issue #39)
- *(write)* RED replace() match/splice scenarios (issue #39)
- *(server)* E2E PATCH concurrency + append + size cap + ghost-state
- *(write)* extract shared commit() into notedthat-write crate
- *(api-http)* RED replace route 200/412/413/422/503 handler cases (issue #39)
- *(api-http)* RED replace route 400 handler cases (issue #39)
- *(api)* lock list cursor contract with 1500 object pagination
- *(api-http)* end-to-end search integration test
- *(api-http)* search handler unit tests
- cargo fmt formatting fixes across api-http, core, server
- *(api-http)* mock-based integration tests for M3 scenarios
- *(api-http)* scaffold empty crate
- *(mcp-stdio)* use multi-threaded runtime for fixture-backed e2e tests
- Merge pull request #42 from NotedThat/feat/publishing-infrastructure
- *(mcp-stdio)* fix Qdrant readiness and mock-embedder lifetime in e2e fixtures
- *(mcp-stdio)* expect exactly 10 tools including replace (issue #39)
- *(mcp-stdio)* expect edit and append tools
- *(server)* expose mcp stdio binary to integration tests
- *(mcp)* cross-surface indexer round-trip (MCP write → MCP search)
- *(mcp)* per-tool happy-path + error-path e2e
- *(mcp)* clean shutdown + stdin EOF exit
- *(mcp)* initialize + tools/list e2e assertions
- *(mcp)* integration test infrastructure (subprocess harness + fixtures in mcp-stdio crate)
- *(mcp-stdio)* verify stdout purity + clean EOF exit
- move notedthat-mcp-stdio from bin/ into crates/
- *(server)* give MCP HTTP listener its own port in webdav cross-surface fixture
- cross-ref sweep for M9 completion (issues #39 #40)
- *(server)* E2E concurrent replace race semantics (replace-vs-replace, replace-vs-PATCH, replace-vs-DELETE) (issue #39)
- *(server)* E2E replace no_match + ambiguous_match + 404 + If-Match guards (issue #39)
- *(server)* E2E cross-surface — HTTP write → MCP replace → HTTP GET (issue #39)
- *(server)* E2E replace happy + replace_all (issue #39)
- *(server)* support helpers for replace E2E (issue #39)
- *(server)* E2E line-range GET over SeaweedFS+Qdrant testcontainers
- *(server)* apply cargo fmt to config.rs test
- *(server)* prove mcp http and stdio search identity
- *(server)* cover mcp resources over http transport
- *(server)* cover mcp http auth failures and sse refusal
- *(server)* add mcp http e2e harness
- *(server)* verify three-listener graceful shutdown
- *(server)* keep readyz independent when mcp http disabled
- apply cargo fmt formatting
- *(server)* cross-surface E2E — WebDAV PUT becomes searchable via HTTP
- *(webdav)* scaffold real crate structure
- cargo fmt provision.rs
- *(server)* scaffold empty binary crate (facade)
