//! Configuration for `notedthat-server`.
//!
//! Every setting arrives from one of two places: the command line, or the
//! process environment. [`crate::cli::ServerCli`] resolves which — the flag wins
//! — and hands the raw values here; nothing in this module reads the
//! environment itself. See `docs/CONFIGURATION.md` for the full reference.

use crate::cli::{
    API_TOKEN_ENV, EMBEDDING_API_KEY_ENV, EMBEDDING_BATCH_SIZE_ENV, EMBEDDING_DIMENSIONS_ENV,
    EMBEDDING_ENDPOINT_URL_ENV, EMBEDDING_MAX_INPUT_TOKENS_ENV, EMBEDDING_MAX_RETRIES_ENV,
    EMBEDDING_MODEL_ENV, EMBEDDING_TIMEOUT_MS_ENV, EVENTS_BACKEND_ENV, HEADER_READ_TIMEOUT_MS_ENV,
    INDEX_CONCURRENCY_ENV, KBS_ENV, LISTEN_ADDR_ENV, MAX_PATCHABLE_SIZE_ENV,
    MAX_REQUESTS_IN_FLIGHT_ENV, MCP_ANONYMOUS_ENV, MCP_HTTP_BIND_ENV, MCP_HTTP_ENABLED_ENV,
    MCP_MAX_READ_BYTES_ENV, MCP_MAX_SESSIONS_ENV, METRICS_ENABLED_ENV, METRICS_LISTEN_ADDR_ENV,
    OIDC_AUDIENCE_ENV, OIDC_GROUPS_CLAIM_ENV, OIDC_HTTP_TIMEOUT_MS_ENV, OIDC_ISSUER_ENV,
    OIDC_RESOURCE_ENV, OIDC_USERNAME_CLAIM_ENV, QDRANT_CONNECT_TIMEOUT_MS_ENV,
    QDRANT_TIMEOUT_MS_ENV, READY_PROBE_INTERVAL_MS_ENV, REQUEST_TIMEOUT_MS_ENV,
    STORAGE_BACKEND_ENV, ServerCli, WEBDAV_LISTEN_ADDR_ENV, WEBDAV_PASSWORD_ENV,
    WEBDAV_REQUEST_TIMEOUT_MS_ENV, WEBDAV_USERNAME_ENV,
};
use crate::oidc::OidcSettings;
use notedthat_core::setting::{parse_bool, parse_choice, utf8};
use notedthat_core::{Error, KbSlug, StagingConfig, TenantSlug, setting};
use notedthat_events::{MemoryConfig, MemorySettings, NatsConfig, NatsSettings};
use notedthat_indexer::QdrantConfig;
use notedthat_nats::NatsConnectSettings;
use notedthat_storage_fs::FsSettings;
use notedthat_storage_s3::S3Settings;
use notedthat_write::MAX_UPLOAD_BYTES;
use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::net::SocketAddr;
use std::num::NonZeroUsize;
use std::str::FromStr;
use std::time::Duration;

/// Which storage backend the server runs on.
///
/// Parsed separately from its configuration so the selection can be named in an error
/// message before any backend configuration is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum StorageBackendKind {
    /// An S3-compatible object store.
    S3,
    /// A local filesystem tree.
    Fs,
}

impl StorageBackendKind {
    /// The `NOTEDTHAT_STORAGE_BACKEND` value that selects this backend.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::S3 => "s3",
            Self::Fs => "fs",
        }
    }
}

impl std::fmt::Display for StorageBackendKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The selected storage backend together with the configuration it needs.
///
/// An enum rather than one `Option` per backend, so "exactly one backend is configured"
/// is a property of the type and [`crate::run`] has no unreachable error arm.
#[derive(Debug, Clone)]
pub enum StorageConfig {
    /// S3-compatible object store (the default).
    S3(notedthat_storage_s3::S3Config),
    /// Local filesystem tree.
    Fs(notedthat_storage_fs::FsConfig),
}

impl StorageConfig {
    /// Which backend this is.
    #[must_use]
    pub fn kind(&self) -> StorageBackendKind {
        match self {
            Self::S3(_) => StorageBackendKind::S3,
            Self::Fs(_) => StorageBackendKind::Fs,
        }
    }
}

/// Which object change event log the server publishes to (`NOTEDTHAT_EVENTS_BACKEND`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum EventsBackendKind {
    /// No log: writes are not announced and the events route answers 404.
    None,
    /// A process-local ring — replay across reconnects, not restarts or replicas.
    Memory,
    /// A NATS `JetStream` stream shared by every replica.
    Nats,
}

impl EventsBackendKind {
    /// The `NOTEDTHAT_EVENTS_BACKEND` value that selects this backend.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Memory => "memory",
            Self::Nats => "nats",
        }
    }
}

impl std::fmt::Display for EventsBackendKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Whether `/mcp` admits a request that presents no credential (`NOTEDTHAT_MCP_ANONYMOUS`).
///
/// The MCP surface acts as its caller on the loopback API, so an anonymous caller is bound
/// by the manifests' `anyone` rules exactly as a direct anonymous request is. What this
/// setting decides is only whether such a request is let in at all, because the alternative
/// — a `401` with the bearer challenge — is what an OAuth-capable MCP client needs to see
/// before it will sign in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum McpAnonymous {
    /// Admit anonymous callers when at least one declared knowledge base grants `anyone`
    /// something; otherwise `401`. The default.
    #[default]
    Auto,
    /// Always `401` a missing credential, whatever the manifests grant — for a deployment
    /// with public knowledge bases and an identity provider whose operator wants OAuth
    /// clients challenged on connect rather than signed in by hand.
    Never,
}

impl McpAnonymous {
    /// The `NOTEDTHAT_MCP_ANONYMOUS` value that selects this mode.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Never => "never",
        }
    }
}

impl std::fmt::Display for McpAnonymous {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The selected events backend together with the configuration it needs.
#[derive(Debug, Clone)]
#[expect(
    clippy::large_enum_variant,
    reason = "built once at startup, and boxing the NATS variant would change a public type"
)]
pub enum EventsConfig {
    /// No event log (the default).
    None,
    /// The in-process ring.
    Memory(MemoryConfig),
    /// A NATS `JetStream` stream.
    Nats(NatsConfig),
}

impl EventsConfig {
    /// Which backend this is.
    #[must_use]
    pub fn kind(&self) -> EventsBackendKind {
        match self {
            Self::None => EventsBackendKind::None,
            Self::Memory(_) => EventsBackendKind::Memory,
            Self::Nats(_) => EventsBackendKind::Nats,
        }
    }
}

/// Every setting owned by one storage backend, paired with its backend and with
/// whether this run supplied it at all.
///
/// A setting whose owner is not the selected backend is a startup error rather than an
/// ignored setting — silently ignoring `NOTEDTHAT_FS_ROOT` under the default `s3` backend
/// is how an operator ends up believing their bytes are on a disk they are not on. Same
/// reasoning as [`REMOVED_LISTENER_ENV_VARS`] (D39), applied to backend selection.
///
/// "Supplied" means presence, not value, and spans both sources: `--s3-region ""` and
/// `NOTEDTHAT_S3_REGION=` both count, matching how an empty variable counted when the
/// environment was the only source.
///
/// Deliberately confined to settings this server reads. `AWS_*` is not listed:
/// `S3Config::build_client` uses a static credential provider and never consults the
/// ambient credential chain, so rejecting an `AWS_ACCESS_KEY_ID` on a shared runner would
/// be a pure false positive.
///
/// The names are asserted against each adapter's own inventory — `S3_ENV_VARS` and
/// `FS_ENV_VARS` — by a test, so this table cannot drift from what those adapters read.
fn backend_owned_settings(cli: &ServerCli) -> Vec<(&'static str, StorageBackendKind, bool)> {
    use StorageBackendKind::{Fs, S3};
    vec![
        (
            notedthat_storage_s3::S3_REGION_ENV,
            S3,
            cli.s3_region.is_some(),
        ),
        (
            notedthat_storage_s3::S3_ACCESS_KEY_ID_ENV,
            S3,
            cli.s3_access_key_id.is_some(),
        ),
        (
            notedthat_storage_s3::S3_SECRET_ACCESS_KEY_ENV,
            S3,
            cli.s3_secret_access_key.is_some(),
        ),
        (
            notedthat_storage_s3::S3_ENDPOINT_URL_ENV,
            S3,
            cli.s3_endpoint_url.is_some(),
        ),
        (
            notedthat_storage_s3::S3_FORCE_PATH_STYLE_ENV,
            S3,
            cli.s3_force_path_style.is_some(),
        ),
        (
            notedthat_storage_s3::S3_RECONCILE_ENV,
            S3,
            cli.s3_reconcile.is_some(),
        ),
        (
            notedthat_storage_s3::S3_ALLOW_UNENFORCED_CONDITIONAL_WRITES_ENV,
            S3,
            cli.s3_allow_unenforced_conditional_writes.is_some(),
        ),
        (notedthat_storage_fs::FS_ROOT_ENV, Fs, cli.fs_root.is_some()),
        (
            notedthat_storage_fs::FS_METADATA_ENV,
            Fs,
            cli.fs_metadata.is_some(),
        ),
        (
            notedthat_storage_fs::FS_FILE_MODE_ENV,
            Fs,
            cli.fs_file_mode.is_some(),
        ),
        (
            notedthat_storage_fs::FS_DIR_MODE_ENV,
            Fs,
            cli.fs_dir_mode.is_some(),
        ),
        (
            notedthat_storage_fs::FS_ALLOW_LOSSY_NAMES_ENV,
            Fs,
            cli.fs_allow_lossy_names.is_some(),
        ),
        (
            notedthat_storage_fs::FS_WATCH_ENV,
            Fs,
            cli.fs_watch.is_some(),
        ),
        (
            notedthat_storage_fs::FS_WATCH_DEBOUNCE_MS_ENV,
            Fs,
            cli.fs_watch_debounce_ms.is_some(),
        ),
    ]
}

/// The `NOTEDTHAT_EVENTS_*` and `NOTEDTHAT_NATS_*` settings, each with the events
/// backend that reads it. Same purpose and same guard as [`backend_owned_settings`].
fn events_owned_settings(cli: &ServerCli) -> Vec<(&'static str, EventsBackendKind, bool)> {
    use EventsBackendKind::{Memory, Nats};
    vec![
        (
            notedthat_events::EVENTS_MEMORY_CAPACITY_ENV,
            Memory,
            cli.events_memory_capacity.is_some(),
        ),
        (notedthat_nats::NATS_URL_ENV, Nats, cli.nats_url.is_some()),
        (
            notedthat_nats::NATS_CREDS_FILE_ENV,
            Nats,
            cli.nats_creds_file.is_some(),
        ),
        (
            notedthat_nats::NATS_NKEY_SEED_FILE_ENV,
            Nats,
            cli.nats_nkey_seed_file.is_some(),
        ),
        (
            notedthat_nats::NATS_TOKEN_ENV,
            Nats,
            cli.nats_token.is_some(),
        ),
        (
            notedthat_nats::NATS_TLS_CA_FILE_ENV,
            Nats,
            cli.nats_tls_ca_file.is_some(),
        ),
        (
            notedthat_nats::NATS_TLS_CERT_FILE_ENV,
            Nats,
            cli.nats_tls_cert_file.is_some(),
        ),
        (
            notedthat_nats::NATS_TLS_KEY_FILE_ENV,
            Nats,
            cli.nats_tls_key_file.is_some(),
        ),
        (
            notedthat_nats::NATS_TLS_REQUIRED_ENV,
            Nats,
            cli.nats_tls_required.is_some(),
        ),
        (
            notedthat_nats::NATS_REPLICAS_ENV,
            Nats,
            cli.nats_replicas.is_some(),
        ),
        (
            notedthat_nats::NATS_STORAGE_ENV,
            Nats,
            cli.nats_storage.is_some(),
        ),
        (
            notedthat_nats::NATS_DUPLICATE_WINDOW_SECS_ENV,
            Nats,
            cli.nats_duplicate_window_secs.is_some(),
        ),
        (
            notedthat_events::NATS_STREAM_ENV,
            Nats,
            cli.nats_stream.is_some(),
        ),
        (
            notedthat_events::NATS_MAX_AGE_SECS_ENV,
            Nats,
            cli.nats_max_age_secs.is_some(),
        ),
    ]
}

/// Parse the backend selector, returning `None` when it was not supplied.
///
/// Strict, unlike `NOTEDTHAT_LOG_FORMAT`, which silently falls back on an unrecognised
/// value. That one can afford leniency because a mis-parse announces itself immediately:
/// the wrong log format is visible in the first line of output. A backend selector
/// cannot: `NOTEDTHAT_STORAGE_BACKEND=fs3` would fall back to `s3`, start cleanly,
/// provision buckets and serve a knowledge base that looks empty because the operator's
/// data is on disk. Nothing later in the run would say so. Every `NOTEDTHAT_S3_*` switch
/// is strict for the same reason — `NOTEDTHAT_S3_FORCE_PATH_STYLE=yes` used to become
/// `false`, and the `SeaweedFS` or `MinIO` deployment it was set for then failed with DNS
/// errors naming nothing.
fn parse_storage_backend(supplied: Option<&OsStr>) -> Result<Option<StorageBackendKind>, Error> {
    parse_choice(
        STORAGE_BACKEND_ENV,
        utf8(STORAGE_BACKEND_ENV, supplied)?,
        |value| match value {
            "s3" => Some(StorageBackendKind::S3),
            "fs" => Some(StorageBackendKind::Fs),
            _ => None,
        },
        "\"s3\" or \"fs\"",
    )
}

/// Parse the events backend selector, returning `None` when it was not supplied.
///
/// Strict for the same reason as [`parse_storage_backend`]: a mis-spelled selector
/// that fell back to `none` would start cleanly and simply never announce anything.
fn parse_events_backend(supplied: Option<&OsStr>) -> Result<Option<EventsBackendKind>, Error> {
    parse_choice(
        EVENTS_BACKEND_ENV,
        utf8(EVENTS_BACKEND_ENV, supplied)?,
        |value| match value {
            "none" => Some(EventsBackendKind::None),
            "memory" => Some(EventsBackendKind::Memory),
            "nats" => Some(EventsBackendKind::Nats),
            _ => None,
        },
        "\"none\", \"memory\" or \"nats\"",
    )
}

/// Parse `NOTEDTHAT_MCP_ANONYMOUS`.
///
/// An empty or blank value is the default, as it is for the sibling
/// `NOTEDTHAT_MCP_HTTP_*` settings: Compose passes every MCP variable through as `${VAR-}`,
/// so an operator who never set it hands the server an empty string. Anything else that is
/// not a mode is refused, as the backend selectors are — the wrong spelling of `never` must
/// not quietly become `auto`.
fn parse_mcp_anonymous(supplied: Option<&str>) -> Result<McpAnonymous, Error> {
    let value = supplied.map(str::trim).unwrap_or_default();
    if value.is_empty() {
        return Ok(McpAnonymous::default());
    }
    match value.to_ascii_lowercase().as_str() {
        "auto" => Ok(McpAnonymous::Auto),
        "never" => Ok(McpAnonymous::Never),
        other => Err(Error::Config {
            message: format!(
                "{} is invalid: expected \"auto\" or \"never\", got \"{other}\"",
                setting(MCP_ANONYMOUS_ENV)
            ),
        }),
    }
}

/// The default metrics bind: loopback, and deliberately so.
const DEFAULT_METRICS_LISTEN_ADDR: &str = "127.0.0.1:9090";

/// Parse `NOTEDTHAT_METRICS_ENABLED` and `NOTEDTHAT_METRICS_LISTEN_ADDR` into
/// the one thing the server needs: where to serve the exposition, if anywhere.
///
/// Strict like every other selector (§6.5): a value that is neither `true` nor
/// `false` refuses startup rather than reading as off, because a deployment
/// that believes it is being scraped and is not looks exactly like a healthy
/// one until someone needs the graph. An empty value is refused for the same
/// reason — it says nothing about which was meant.
///
/// The address is refused when metrics are off, in the spirit of
/// [`reject_unselected_settings`]: an operator who set a bind address has
/// decided they want this served, and silently ignoring it would leave them
/// waiting on a port nothing listens to.
///
/// The default is loopback, unlike [`Config::listen_addr`]'s `0.0.0.0`. The
/// exposition carries no bearer and answers anyone who can reach it, so the
/// safe bind is the one that reaches nobody, and exposing it is an edit an
/// operator makes on purpose (D69).
fn parse_metrics(
    enabled: Option<&str>,
    listen_addr: Option<&str>,
) -> Result<Option<SocketAddr>, Error> {
    let supplied = enabled.map(str::trim);
    // Named apart from the generic refusal: an empty value is almost always a
    // variable that was passed through without one, and "must not be empty"
    // points at that, where quoting `""` back does not.
    if supplied == Some("") {
        return Err(Error::Config {
            message: format!("{} must not be empty", setting(METRICS_ENABLED_ENV)),
        });
    }
    // Absent and `false` are the same state — off — and the refusal below is
    // what tells the two apart, where the difference is worth a word.
    let enabled = parse_bool(METRICS_ENABLED_ENV, supplied, false)?;

    // Normalised once, before either branch reads it. The enabled path below
    // used to trim and filter while this one tested the raw value, so the same
    // empty string was the default with metrics on and a startup refusal with
    // them off — and off is the default. Compose passes an unset variable
    // through as `${VAR-}`, which arrives as the empty string, so an operator
    // who never configured an address would be refused for one, exactly as
    // `NOTEDTHAT_MCP_ANONYMOUS` next door is careful not to do. The refusal is
    // for an address that really was supplied and really would be ignored.
    let listen_addr = listen_addr.map(str::trim).filter(|value| !value.is_empty());

    if !enabled {
        if listen_addr.is_some() {
            return Err(Error::Config {
                message: format!(
                    "{enabled_name} {state}, but {addr_name} would be ignored: no metrics \
                     listener is opened. Unset it or set NOTEDTHAT_METRICS_ENABLED=true to \
                     start the server.",
                    enabled_name = setting(METRICS_ENABLED_ENV),
                    state = if supplied.is_some() {
                        "is false"
                    } else {
                        "is unset, so metrics are off"
                    },
                    addr_name = setting(METRICS_LISTEN_ADDR_ENV),
                ),
            });
        }
        return Ok(None);
    }

    let supplied = listen_addr.unwrap_or(DEFAULT_METRICS_LISTEN_ADDR);
    let addr: SocketAddr = supplied.parse().map_err(|e| Error::Config {
        message: format!("{} is invalid: {e}", setting(METRICS_LISTEN_ADDR_ENV)),
    })?;
    Ok(Some(addr))
}

/// Refuse to start when settings belonging to an unselected backend are supplied.
///
/// Reports every offender at once: the realistic case is a whole `NOTEDTHAT_S3_*` family
/// left behind by an operator switching to `fs`, and naming one per restart would take
/// five restarts.
///
/// The check runs when the selector is unset too, and says so. That is the highest-value
/// case: an operator who sets `NOTEDTHAT_FS_ROOT` and forgets the selector would
/// otherwise get a perfectly healthy S3 deployment with an unread root.
///
/// Generic over the selector so the storage and events backends share one message
/// shape. Offenders are grouped by the backend that owns them, since with three
/// events backends the unselected ones are not a single "other".
fn reject_unselected_settings<K: Copy + Eq + Ord + std::fmt::Display>(
    selector: &'static str,
    selected: Option<K>,
    default: K,
    table: Vec<(&'static str, K, bool)>,
) -> Result<(), Error> {
    let effective = selected.unwrap_or(default);
    let mut by_owner: BTreeMap<K, Vec<String>> = BTreeMap::new();
    for (name, owner, supplied) in table {
        if supplied && owner != effective {
            by_owner.entry(owner).or_default().push(setting(name));
        }
    }

    if by_owner.is_empty() {
        return Ok(());
    }

    let selection = match selected {
        Some(kind) => format!("{} is {kind}", setting(selector)),
        None => format!(
            "{} is unset, so the default {default} backend is selected",
            setting(selector)
        ),
    };
    let complaints: Vec<String> = by_owner
        .iter()
        .map(|(owner, names)| {
            format!(
                "these settings belong to the {owner} backend and would be ignored: {}",
                names.join(", ")
            )
        })
        .collect();
    let fixes: Vec<String> = by_owner
        .keys()
        .map(|owner| format!("{selector}={owner}"))
        .collect();
    Err(Error::Config {
        message: format!(
            "{selection}, but {}. Unset them or set {} to start the server.",
            complaints.join("; "),
            fixes.join(" or ")
        ),
    })
}

/// An S3 storage config pointed at an unroutable address.
///
/// For tests that inject their own [`crate::run::Backends`] and never build a client
/// from it. A regression that *does* reach for it fails loudly rather than quietly
/// talking to something real.
#[cfg(any(test, feature = "test-support"))]
#[must_use]
pub fn unroutable_storage_placeholder() -> StorageConfig {
    StorageConfig::S3(notedthat_storage_s3::S3Config {
        endpoint_url: Some("http://127.0.0.1:1".to_string()),
        region: "us-east-1".to_string(),
        access_key_id: "any".to_string(),
        secret_access_key: "any".to_string(),
        force_path_style: true,
        reconcile_on_startup: true,
        allow_unenforced_conditional_writes: false,
    })
}

#[cfg(any(test, feature = "test-support"))]
impl Config {
    /// A complete config for tests that inject their own [`crate::run::Backends`].
    ///
    /// Storage, Qdrant and the embedder all point at unroutable addresses, so a
    /// test that reaches for a real backend fails loudly. A fixture overrides
    /// `listen_addr`, `kbs` and whatever else it actually varies, and takes the
    /// rest with `..Config::for_tests()`, so a new field is added here once.
    ///
    /// # Panics
    ///
    /// Panics if `"notes"` is no longer a valid [`KbSlug`], which would mean
    /// the slug rules changed and this default must change with them.
    #[must_use]
    pub fn for_tests() -> Self {
        Self {
            api_token: "e2e-test-token".to_string(),
            kbs: BTreeMap::from([(
                "notes".to_string(),
                KbSlug::try_new("notes").expect("valid KB slug"),
            )]),
            tenant_slug: TenantSlug::default(),
            listen_addr: SocketAddr::from(([127, 0, 0, 1], 0)),
            storage: unroutable_storage_placeholder(),
            events: EventsConfig::None,
            log_format: LogFormat::Pretty,
            qdrant: QdrantConfig {
                url: "http://127.0.0.1:1".to_string(),
                api_key: None,
                timeout: notedthat_indexer::qdrant::DEFAULT_TIMEOUT,
                connect_timeout: notedthat_indexer::qdrant::DEFAULT_CONNECT_TIMEOUT,
            },
            embedder: EmbedderConfig {
                // The embedder appends only /embeddings, so this is the
                // versioned API base URL.
                endpoint_url: "http://127.0.0.1:1/v1".to_string(),
                model: "test-model".to_string(),
                api_key: "test-key".to_string(),
                dimensions: 4,
                batch_size: EmbedderConfig::DEFAULT_BATCH_SIZE,
                timeout: EmbedderConfig::DEFAULT_TIMEOUT,
                max_retries: EmbedderConfig::DEFAULT_MAX_RETRIES,
                max_input_tokens: EmbedderConfig::DEFAULT_MAX_INPUT_TOKENS,
            },
            index_concurrency: DEFAULT_INDEX_CONCURRENCY,
            webdav_username: "e2e-webdav-user".to_string(),
            webdav_password: "e2e-webdav-pass".to_string(),
            mcp_http_allowed_origins: vec!["null".to_string()],
            mcp_http_allowed_hosts: vec![
                "127.0.0.1".to_string(),
                "localhost".to_string(),
                "::1".to_string(),
            ],
            mcp_anonymous: McpAnonymous::default(),
            max_patchable_size: 10 * 1024 * 1024,
            mcp_max_read_bytes: notedthat_mcp::DEFAULT_MAX_READ_BYTES,
            mcp_max_sessions: notedthat_mcp::DEFAULT_MAX_SESSIONS,
            ready_probe_interval: Config::DEFAULT_READY_PROBE_INTERVAL,
            metrics_listen_addr: None,
            request_bounds: RequestBoundsConfig::default(),
            staging: StagingConfig::default(),
            oidc: None,
        }
    }
}

/// Files indexed at once when `NOTEDTHAT_INDEX_CONCURRENCY` is unset or blank.
pub const DEFAULT_INDEX_CONCURRENCY: NonZeroUsize = NonZeroUsize::new(8).unwrap();

/// Server-wide configuration.
#[derive(Clone)]
pub struct Config {
    /// Static Bearer token for API authentication (`NOTEDTHAT_API_TOKEN`).
    pub api_token: String,
    /// Declared knowledge bases, as a sorted map of slug string → [`KbSlug`].
    pub kbs: BTreeMap<String, KbSlug>,
    /// Tenant slug — always `"default"`: single-tenant in practice (SPECIFICATIONS.md D1, D11).
    pub tenant_slug: TenantSlug,
    /// Socket address the HTTP server binds to (`NOTEDTHAT_LISTEN_ADDR`; default `0.0.0.0:8080`).
    pub listen_addr: SocketAddr,
    /// The selected storage backend and its configuration
    /// (`NOTEDTHAT_STORAGE_BACKEND`; default `s3`).
    pub storage: StorageConfig,
    /// The selected object change event log and its configuration
    /// (`NOTEDTHAT_EVENTS_BACKEND`; default `none`).
    pub events: EventsConfig,
    /// Log output format (`NOTEDTHAT_LOG_FORMAT`; `pretty` or `json`).
    pub log_format: LogFormat,
    /// Qdrant client configuration (`NOTEDTHAT_QDRANT_URL` required;
    /// `NOTEDTHAT_QDRANT_API_KEY`, `NOTEDTHAT_QDRANT_TIMEOUT_MS` default 30 000,
    /// `NOTEDTHAT_QDRANT_CONNECT_TIMEOUT_MS` default 10 000).
    pub qdrant: QdrantConfig,
    /// Embedder configuration.
    pub embedder: EmbedderConfig,
    /// Complete file handlers allowed to execute at once
    /// (`NOTEDTHAT_INDEX_CONCURRENCY`; default [`DEFAULT_INDEX_CONCURRENCY`]).
    pub index_concurrency: NonZeroUsize,
    /// `WebDAV` Basic authentication username (`NOTEDTHAT_WEBDAV_USERNAME`; required).
    pub webdav_username: String,
    /// `WebDAV` Basic authentication password (`NOTEDTHAT_WEBDAV_PASSWORD`; required).
    pub webdav_password: String,
    /// Allowed origins for MCP HTTP CORS (`NOTEDTHAT_MCP_HTTP_ALLOWED_ORIGINS`; empty → `["null"]`).
    pub mcp_http_allowed_origins: Vec<String>,
    /// Allowed hosts for MCP HTTP Host header validation (`NOTEDTHAT_MCP_HTTP_ALLOWED_HOSTS`; empty → `["127.0.0.1", "localhost", "::1"]`).
    pub mcp_http_allowed_hosts: Vec<String>,
    /// Whether `/mcp` admits anonymous callers (`NOTEDTHAT_MCP_ANONYMOUS`; default `auto`).
    pub mcp_anonymous: McpAnonymous,
    /// Maximum patchable object size in bytes (`NOTEDTHAT_MAX_PATCHABLE_SIZE`; default 100 MiB).
    pub max_patchable_size: u64,
    /// Most bytes one MCP object read may fetch (`NOTEDTHAT_MCP_MAX_READ_BYTES`; default 16 MiB,
    /// the API body cap). Larger objects are read in slices.
    pub mcp_max_read_bytes: u64,
    /// Most MCP sessions this process holds at once (`NOTEDTHAT_MCP_MAX_SESSIONS`; default 256).
    /// An `initialize` past the bound is refused `503` with `Retry-After: 5` (D38).
    pub mcp_max_sessions: usize,
    /// How often `/readyz`'s poller probes the storage backend and Qdrant;
    /// also each probe's deadline (`NOTEDTHAT_READY_PROBE_INTERVAL_MS`;
    /// default 5000 ms).
    pub ready_probe_interval: Duration,
    /// Where the Prometheus exposition is served, or `None` while metrics are
    /// off (`NOTEDTHAT_METRICS_ENABLED`, `NOTEDTHAT_METRICS_LISTEN_ADDR`; D69).
    ///
    /// One field rather than a flag beside an address, so "enabled, and here"
    /// and "off" are the only two states anything downstream can see. The pair
    /// of settings is reconciled once, in [`Self::from_cli`]; an address
    /// supplied while the feature is off refuses startup rather than arriving
    /// here as a value nobody reads.
    pub metrics_listen_addr: Option<SocketAddr>,
    /// How long one request may take and how many may run at once on the
    /// product listener (D71).
    pub request_bounds: RequestBoundsConfig,
    /// Shared private staging directory for uploads and index snapshots (`NOTEDTHAT_UPLOAD_TMP_DIR`).
    pub staging: StagingConfig,
    /// Identity-provider settings (`NOTEDTHAT_OIDC_*`); `None` when no issuer is set.
    pub oidc: Option<OidcSettings>,
}

/// Limits on one request to the product listener (D71).
///
/// Both request limits end when the response head is produced, not when the
/// body has been sent: a large download or a streamed MCP result is not cut
/// short, and the expensive part of every bounded route runs before its head.
/// `GET /mcp` and the API events route are exempt from both, by being routed
/// outside the layer that enforces them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RequestBoundsConfig {
    /// Longest a request may take to produce its response head
    /// (`NOTEDTHAT_REQUEST_TIMEOUT_MS`; default 30 s). Past it: `504`.
    pub request_timeout: Duration,
    /// The same bound for `/webdav` (`NOTEDTHAT_WEBDAV_REQUEST_TIMEOUT_MS`;
    /// default 120 s), because `PROPFIND` walks a whole collection first.
    pub webdav_request_timeout: Duration,
    /// Most requests in flight at once across every bounded route
    /// (`NOTEDTHAT_MAX_REQUESTS_IN_FLIGHT`; default 512). Past it: `503` with
    /// `Retry-After: 5`.
    pub max_requests_in_flight: usize,
    /// Longest a connection may take to send a complete request head
    /// (`NOTEDTHAT_HEADER_READ_TIMEOUT_MS`; default 30 s). Past it the
    /// connection is closed; there is no request to answer.
    ///
    /// hyper starts this clock whenever the connection is waiting for a head,
    /// which includes a kept-alive connection idling between requests, so it
    /// is also how long an idle connection stays open.
    pub header_read_timeout: Duration,
}

impl RequestBoundsConfig {
    /// Default for [`Self::request_timeout`].
    pub const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
    /// Default for [`Self::webdav_request_timeout`]: the proxy timeout
    /// `docs/CONFIGURATION.md` has long recommended for a large `PROPFIND`.
    pub const DEFAULT_WEBDAV_REQUEST_TIMEOUT: Duration = Duration::from_mins(2);
    /// Default for [`Self::max_requests_in_flight`].
    pub const DEFAULT_MAX_REQUESTS_IN_FLIGHT: usize = 512;
    /// Default for [`Self::header_read_timeout`]: hyper's own, once a timer
    /// lets it enforce one.
    pub const DEFAULT_HEADER_READ_TIMEOUT: Duration = Duration::from_secs(30);

    /// Takes the four settings rather than the whole [`ServerCli`], which
    /// [`Config::from_cli`] has partly moved out of by the time it gets here.
    fn from_settings(
        request_timeout_ms: Option<&str>,
        webdav_request_timeout_ms: Option<&str>,
        max_requests_in_flight: Option<&str>,
        header_read_timeout_ms: Option<&str>,
    ) -> Result<Self, Error> {
        let max_requests_in_flight = positive(
            MAX_REQUESTS_IN_FLIGHT_ENV,
            max_requests_in_flight,
            Self::DEFAULT_MAX_REQUESTS_IN_FLIGHT,
        )?;
        // A semaphore holds at most this many permits; asking for more panics
        // at startup rather than refusing it with a name attached.
        if max_requests_in_flight > tokio::sync::Semaphore::MAX_PERMITS {
            return Err(Error::Config {
                message: format!(
                    "{} must be at most {}",
                    setting(MAX_REQUESTS_IN_FLIGHT_ENV),
                    tokio::sync::Semaphore::MAX_PERMITS
                ),
            });
        }
        Ok(Self {
            request_timeout: parse_duration_ms(
                REQUEST_TIMEOUT_MS_ENV,
                request_timeout_ms,
                Self::DEFAULT_REQUEST_TIMEOUT,
            )?,
            webdav_request_timeout: parse_duration_ms(
                WEBDAV_REQUEST_TIMEOUT_MS_ENV,
                webdav_request_timeout_ms,
                Self::DEFAULT_WEBDAV_REQUEST_TIMEOUT,
            )?,
            max_requests_in_flight,
            header_read_timeout: parse_duration_ms(
                HEADER_READ_TIMEOUT_MS_ENV,
                header_read_timeout_ms,
                Self::DEFAULT_HEADER_READ_TIMEOUT,
            )?,
        })
    }
}

impl Default for RequestBoundsConfig {
    fn default() -> Self {
        Self {
            request_timeout: Self::DEFAULT_REQUEST_TIMEOUT,
            webdav_request_timeout: Self::DEFAULT_WEBDAV_REQUEST_TIMEOUT,
            max_requests_in_flight: Self::DEFAULT_MAX_REQUESTS_IN_FLIGHT,
            header_read_timeout: Self::DEFAULT_HEADER_READ_TIMEOUT,
        }
    }
}

/// A supplied value, trimmed, or `None` when it is absent, empty or blank —
/// Compose passes an unset variable through as `${VAR-}`, an empty string, so
/// every numeric setting reads blank as its default.
fn non_blank(supplied: Option<&str>) -> Option<&str> {
    supplied.map(str::trim).filter(|value| !value.is_empty())
}

/// Settings removed when the API, `WebDAV`, and MCP surfaces moved onto one
/// listener, each paired with the setup that replaces it.
///
/// Leaving one of these set is a silent exposure change on upgrade — a
/// `WebDAV` listener that was bound to loopback becomes reachable at `/webdav` on the
/// public listener, and `NOTEDTHAT_MCP_HTTP_ENABLED=false` no longer disables
/// `/mcp`. Per D39 the server refuses to start instead, naming the replacement.
///
/// [`ServerCli`] still accepts each one as a hidden flag for the same reason it is
/// checked here: an operator who reaches for the removed setting deserves the
/// replacement, not "unexpected argument".
const REMOVED_LISTENER_ENV_VARS: [(&str, &str); 3] = [
    (
        WEBDAV_LISTEN_ADDR_ENV,
        "WebDAV is always served at /webdav on NOTEDTHAT_LISTEN_ADDR",
    ),
    (
        MCP_HTTP_BIND_ENV,
        "MCP HTTP is always served at /mcp on NOTEDTHAT_LISTEN_ADDR",
    ),
    (
        MCP_HTTP_ENABLED_ENV,
        "MCP HTTP is always served at /mcp on NOTEDTHAT_LISTEN_ADDR",
    ),
];

/// Tracing output format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogFormat {
    /// Human-readable multi-line output (default).
    Pretty,
    /// Machine-readable JSON (one line per event).
    Json,
}

impl Config {
    /// Default for [`Self::max_patchable_size`]: 100 MiB.
    pub const DEFAULT_MAX_PATCHABLE_SIZE: u64 = 100 * 1024 * 1024;
    /// Default for [`Self::ready_probe_interval`].
    pub const DEFAULT_READY_PROBE_INTERVAL: Duration = Duration::from_secs(5);

    /// Validate the settings this run supplied, from either source.
    ///
    /// # Errors
    ///
    /// Returns `Err(Error::Config { .. })` if any required setting is missing,
    /// if any value is invalid (empty token, bad slug, duplicate slug, etc.), or
    /// if any [`REMOVED_LISTENER_ENV_VARS`] entry was supplied.
    #[allow(clippy::too_many_lines)]
    pub fn from_cli(mut cli: ServerCli) -> Result<Self, Error> {
        let removed = [
            cli.webdav_listen_addr.is_some(),
            cli.mcp_http_bind.is_some(),
            cli.mcp_http_enabled.is_some(),
        ];
        for ((key, replacement), supplied) in REMOVED_LISTENER_ENV_VARS.iter().zip(removed) {
            if supplied {
                return Err(Error::Config {
                    message: format!(
                        "{key} was removed: {replacement}. Unset {key} to start the server."
                    ),
                });
            }
        }

        // Borrows the whole CLI, so it runs before the field-by-field moves below.
        let oidc = parse_oidc(&cli)?;

        let api_token = cli.api_token.take().ok_or_else(|| Error::Config {
            message: format!("{} is required", setting(API_TOKEN_ENV)),
        })?;
        if api_token.trim().is_empty() {
            return Err(Error::Config {
                message: format!("{} must not be empty", setting(API_TOKEN_ENV)),
            });
        }

        let kbs_raw = cli.kbs.take().ok_or_else(|| Error::Config {
            message: format!("{} is required", setting(KBS_ENV)),
        })?;
        if kbs_raw.trim().is_empty() {
            return Err(Error::Config {
                message: format!(
                    "{} must declare at least one knowledge base",
                    setting(KBS_ENV)
                ),
            });
        }

        let mut kbs = BTreeMap::new();
        for token in kbs_raw.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let slug = KbSlug::try_new(token).map_err(|e| Error::Config {
                message: format!("invalid KB slug {token:?}: {e}"),
            })?;
            if kbs.insert(slug.as_str().to_string(), slug).is_some() {
                return Err(Error::Config {
                    message: format!("duplicate KB slug in {}: {token:?}", setting(KBS_ENV)),
                });
            }
        }
        if kbs.is_empty() {
            return Err(Error::Config {
                message: format!(
                    "{} must declare at least one knowledge base",
                    setting(KBS_ENV)
                ),
            });
        }

        // Single-tenant in practice (SPECIFICATIONS.md D1, D11): there is no
        // NOTEDTHAT_TENANT_SLUG, so the slug is always "default" (docs/CONFIGURATION.md).
        let tenant_slug = TenantSlug::default();

        // Taken, not moved: the backend-rejection check below needs the whole
        // `cli` by reference, and reordering the two would change which error an
        // operator sees when both are wrong.
        let listen_addr_str = cli
            .listen_addr
            .take()
            .unwrap_or_else(|| "0.0.0.0:8080".to_string());
        let listen_addr: SocketAddr = listen_addr_str.parse().map_err(|e| Error::Config {
            message: format!("{} is invalid: {e}", setting(LISTEN_ADDR_ENV)),
        })?;

        let selected = parse_storage_backend(cli.storage_backend.as_deref())?;
        reject_unselected_settings(
            STORAGE_BACKEND_ENV,
            selected,
            StorageBackendKind::S3,
            backend_owned_settings(&cli),
        )?;
        let selected_events = parse_events_backend(cli.events_backend.as_deref())?;
        reject_unselected_settings(
            EVENTS_BACKEND_ENV,
            selected_events,
            EventsBackendKind::None,
            events_owned_settings(&cli),
        )?;
        let storage = match selected.unwrap_or(StorageBackendKind::S3) {
            StorageBackendKind::S3 => {
                StorageConfig::S3(notedthat_storage_s3::S3Config::from_settings(S3Settings {
                    region: cli.s3_region,
                    access_key_id: cli.s3_access_key_id,
                    secret_access_key: cli.s3_secret_access_key,
                    endpoint_url: cli.s3_endpoint_url,
                    force_path_style: cli.s3_force_path_style,
                    reconcile: cli.s3_reconcile,
                    allow_unenforced_conditional_writes: cli.s3_allow_unenforced_conditional_writes,
                })?)
            }
            StorageBackendKind::Fs => {
                StorageConfig::Fs(notedthat_storage_fs::FsConfig::from_settings(FsSettings {
                    root: cli.fs_root,
                    metadata: cli.fs_metadata,
                    file_mode: cli.fs_file_mode,
                    dir_mode: cli.fs_dir_mode,
                    allow_lossy_names: cli.fs_allow_lossy_names,
                    watch: cli.fs_watch,
                    watch_debounce_ms: cli.fs_watch_debounce_ms,
                })?)
            }
        };

        let events = match selected_events.unwrap_or(EventsBackendKind::None) {
            EventsBackendKind::None => EventsConfig::None,
            EventsBackendKind::Memory => {
                EventsConfig::Memory(MemoryConfig::from_settings(&MemorySettings {
                    capacity: cli.events_memory_capacity,
                })?)
            }
            EventsBackendKind::Nats => {
                EventsConfig::Nats(NatsConfig::from_settings(NatsSettings {
                    connect: NatsConnectSettings {
                        url: cli.nats_url,
                        creds_file: cli.nats_creds_file,
                        nkey_seed_file: cli.nats_nkey_seed_file,
                        token: cli.nats_token,
                        tls_ca_file: cli.nats_tls_ca_file,
                        tls_cert_file: cli.nats_tls_cert_file,
                        tls_key_file: cli.nats_tls_key_file,
                        tls_required: cli.nats_tls_required,
                        replicas: cli.nats_replicas,
                        storage: cli.nats_storage,
                        duplicate_window_secs: cli.nats_duplicate_window_secs,
                    },
                    stream: cli.nats_stream,
                    max_age_secs: cli.nats_max_age_secs,
                })?)
            }
        };

        let log_format = match cli.log_format.as_deref() {
            Some("json") => LogFormat::Json,
            _ => LogFormat::Pretty,
        };

        let qdrant = qdrant_from_parts(
            cli.qdrant_url,
            cli.qdrant_api_key,
            cli.qdrant_timeout_ms.as_deref(),
            cli.qdrant_connect_timeout_ms.as_deref(),
        )?;
        let embedder = EmbedderConfig::from_parts(EmbedderParts {
            endpoint_url: cli.embedding_endpoint_url,
            model: cli.embedding_model,
            api_key: cli.embedding_api_key,
            dimensions: cli.embedding_dimensions,
            batch_size: cli.embedding_batch_size,
            timeout_ms: cli.embedding_timeout_ms,
            max_retries: cli.embedding_max_retries,
            max_input_tokens: cli.embedding_max_input_tokens,
        })?;
        // `optional_positive` has refused zero, so `NonZeroUsize::new` cannot fail.
        let index_concurrency =
            optional_positive::<usize>(INDEX_CONCURRENCY_ENV, cli.index_concurrency.as_deref())?
                .and_then(NonZeroUsize::new)
                .unwrap_or(DEFAULT_INDEX_CONCURRENCY);

        let webdav_username = cli.webdav_username.ok_or_else(|| Error::Config {
            message: format!("{} is required", setting(WEBDAV_USERNAME_ENV)),
        })?;
        if webdav_username.is_empty() {
            return Err(Error::Config {
                message: format!(
                    "{} is required and must not be empty",
                    setting(WEBDAV_USERNAME_ENV)
                ),
            });
        }
        if webdav_username.contains(':') {
            return Err(Error::Config {
                message: format!(
                    "{} must not contain ':' (HTTP Basic cannot carry it)",
                    setting(WEBDAV_USERNAME_ENV)
                ),
            });
        }

        let webdav_password = cli.webdav_password.ok_or_else(|| Error::Config {
            message: format!("{} is required", setting(WEBDAV_PASSWORD_ENV)),
        })?;
        if webdav_password.is_empty() {
            return Err(Error::Config {
                message: format!(
                    "{} is required and must not be empty",
                    setting(WEBDAV_PASSWORD_ENV)
                ),
            });
        }

        let mcp_http_allowed_origins =
            comma_list(cli.mcp_http_allowed_origins.as_deref(), &["null"]);
        let mcp_http_allowed_hosts = comma_list(
            cli.mcp_http_allowed_hosts.as_deref(),
            &["127.0.0.1", "localhost", "::1"],
        );
        let mcp_anonymous = parse_mcp_anonymous(cli.mcp_anonymous.as_deref())?;

        let max_patchable_size = positive(
            MAX_PATCHABLE_SIZE_ENV,
            cli.max_patchable_size.as_deref(),
            Self::DEFAULT_MAX_PATCHABLE_SIZE,
        )?;
        if max_patchable_size > MAX_UPLOAD_BYTES {
            return Err(Error::Config {
                message: format!(
                    "{} must not exceed MAX_UPLOAD_BYTES (5 GiB)",
                    setting(MAX_PATCHABLE_SIZE_ENV)
                ),
            });
        }

        let mcp_max_read_bytes = positive(
            MCP_MAX_READ_BYTES_ENV,
            cli.mcp_max_read_bytes.as_deref(),
            notedthat_mcp::DEFAULT_MAX_READ_BYTES,
        )?;
        // Neither `fs` nor `s3` owns this one, so it is deliberately absent
        // from `backend_owned_settings`: it bounds the transport, not a backend.
        let mcp_max_sessions = positive(
            MCP_MAX_SESSIONS_ENV,
            cli.mcp_max_sessions.as_deref(),
            notedthat_mcp::DEFAULT_MAX_SESSIONS,
        )?;
        let ready_probe_interval = parse_duration_ms(
            READY_PROBE_INTERVAL_MS_ENV,
            cli.ready_probe_interval_ms.as_deref(),
            Self::DEFAULT_READY_PROBE_INTERVAL,
        )?;

        // Like the session bound, these bound the transport rather than a
        // backend, so none of them is in `backend_owned_settings`.
        let request_bounds = RequestBoundsConfig::from_settings(
            cli.request_timeout_ms.as_deref(),
            cli.webdav_request_timeout_ms.as_deref(),
            cli.max_requests_in_flight.as_deref(),
            cli.header_read_timeout_ms.as_deref(),
        )?;

        let metrics_listen_addr = parse_metrics(
            cli.metrics_enabled.as_deref(),
            cli.metrics_listen_addr.as_deref(),
        )?;

        let staging =
            StagingConfig::from_setting(cli.upload_tmp_dir).map_err(|error| Error::Config {
                message: error.to_string(),
            })?;

        Ok(Self {
            api_token,
            kbs,
            tenant_slug,
            listen_addr,
            storage,
            events,
            log_format,
            qdrant,
            embedder,
            index_concurrency,
            webdav_username,
            webdav_password,
            mcp_http_allowed_origins,
            mcp_http_allowed_hosts,
            mcp_anonymous,
            max_patchable_size,
            mcp_max_read_bytes,
            mcp_max_sessions,
            ready_probe_interval,
            metrics_listen_addr,
            request_bounds,
            staging,
            oidc,
        })
    }
}

/// The `NOTEDTHAT_OIDC_*` settings that only mean something once an issuer is set.
fn oidc_dependent_settings(cli: &ServerCli) -> [(&'static str, bool); 6] {
    [
        (OIDC_AUDIENCE_ENV, cli.oidc_audience.is_some()),
        (OIDC_USERNAME_CLAIM_ENV, cli.oidc_username_claim.is_some()),
        (OIDC_GROUPS_CLAIM_ENV, cli.oidc_groups_claim.is_some()),
        (OIDC_HTTP_TIMEOUT_MS_ENV, cli.oidc_http_timeout_ms.is_some()),
        (OIDC_RESOURCE_ENV, cli.oidc_resource.is_some()),
        (crate::cli::OIDC_CA_CERT_ENV, cli.oidc_ca_cert.is_some()),
    ]
}

/// Parse the identity-provider settings.
///
/// `NOTEDTHAT_OIDC_ISSUER` is the switch. Without it, any other `NOTEDTHAT_OIDC_*`
/// setting is refused rather than ignored, for the same reason a setting of
/// the unselected storage backend is: a deployment that sets an audience and
/// no issuer believed it had configured identity tokens, and silently running
/// without them is the wrong way to find out.
fn parse_oidc(cli: &ServerCli) -> Result<Option<OidcSettings>, Error> {
    let Some(issuer) = cli.oidc_issuer.as_deref().map(str::trim) else {
        let offenders: Vec<String> = oidc_dependent_settings(cli)
            .into_iter()
            .filter(|(_, supplied)| *supplied)
            .map(|(name, _)| setting(name))
            .collect();
        if offenders.is_empty() {
            return Ok(None);
        }
        return Err(Error::Config {
            message: format!(
                "{} is unset, so identity tokens are not accepted, but {} {} set; set the \
                 issuer or unset {}",
                setting(OIDC_ISSUER_ENV),
                offenders.join(", "),
                if offenders.len() == 1 { "is" } else { "are" },
                if offenders.len() == 1 { "it" } else { "them" },
            ),
        });
    };

    let issuer_url = absolute_http_url(OIDC_ISSUER_ENV, issuer)?;
    let audiences = comma_list(cli.oidc_audience.as_deref(), &[]);
    if audiences.is_empty() {
        return Err(Error::Config {
            message: format!(
                "{} is required when {} is set: name the audience the provider puts in \
                 its tokens, usually the client id",
                setting(OIDC_AUDIENCE_ENV),
                setting(OIDC_ISSUER_ENV),
            ),
        });
    }
    let claim = |var: &str, supplied: Option<&str>, default: &str| -> Result<String, Error> {
        match supplied.map(str::trim) {
            None => Ok(default.to_string()),
            Some("") => Err(Error::Config {
                message: format!("{} must not be empty", setting(var)),
            }),
            Some(name) => Ok(name.to_string()),
        }
    };
    let username_claim = claim(
        OIDC_USERNAME_CLAIM_ENV,
        cli.oidc_username_claim.as_deref(),
        OidcSettings::DEFAULT_USERNAME_CLAIM,
    )?;
    let groups_claim = claim(
        OIDC_GROUPS_CLAIM_ENV,
        cli.oidc_groups_claim.as_deref(),
        OidcSettings::DEFAULT_GROUPS_CLAIM,
    )?;
    let http_timeout = parse_duration_ms(
        OIDC_HTTP_TIMEOUT_MS_ENV,
        cli.oidc_http_timeout_ms.as_deref(),
        OidcSettings::DEFAULT_HTTP_TIMEOUT,
    )?;
    let resource = parse_oidc_resource(cli.oidc_resource.as_deref())?;

    let ca_cert = match cli.oidc_ca_cert.as_deref() {
        None => None,
        Some(path) if path.is_empty() => {
            return Err(Error::Config {
                message: format!(
                    "{} must not be empty",
                    setting(crate::cli::OIDC_CA_CERT_ENV)
                ),
            });
        }
        Some(path) => {
            let path = std::path::PathBuf::from(path);
            if !path.is_file() {
                return Err(Error::Config {
                    message: format!(
                        "{} is not a readable file: {}",
                        setting(crate::cli::OIDC_CA_CERT_ENV),
                        path.display()
                    ),
                });
            }
            Some(path)
        }
    };

    Ok(Some(OidcSettings {
        issuer: issuer_url.to_string(),
        audiences,
        username_claim,
        groups_claim,
        http_timeout,
        resource,
        ca_cert,
    }))
}

/// `NOTEDTHAT_OIDC_RESOURCE`: an absolute `http(s)` URL, trailing slash dropped.
///
/// RFC 9728 §1.2 forbids a fragment, and a query would have to ride along into the
/// metadata URL (§3.1), which this server routes by path alone, so both are refused.
fn parse_oidc_resource(raw: Option<&str>) -> Result<Option<String>, Error> {
    let Some(raw) = raw.map(str::trim) else {
        return Ok(None);
    };
    absolute_http_url(OIDC_RESOURCE_ENV, raw)?;
    if url::Url::parse(raw).is_ok_and(|url| url.query().is_some() || url.fragment().is_some()) {
        return Err(Error::Config {
            message: format!(
                "{} must not carry a query or a fragment",
                setting(OIDC_RESOURCE_ENV)
            ),
        });
    }
    Ok(Some(raw.trim_end_matches('/').to_string()))
}

/// Parse an `http(s)` URL setting, keeping the operator's spelling.
///
/// Returns the parsed URL only to prove it parses; the `Display` of a parsed
/// URL can differ from the input (a bare origin gains a trailing slash), and
/// the issuer has to be compared byte-for-byte with the provider's `iss`.
fn absolute_http_url(var: &str, raw: &str) -> Result<UrlSpelling, Error> {
    let parsed = url::Url::parse(raw).map_err(|error| Error::Config {
        message: format!("{} is not an absolute URL: {error}", setting(var)),
    })?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(Error::Config {
            message: format!("{} must use http or https", setting(var)),
        });
    }
    Ok(UrlSpelling(raw.to_string()))
}

/// A URL that parsed, kept in the operator's own spelling.
struct UrlSpelling(String);

impl std::fmt::Display for UrlSpelling {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Split a comma-separated allowlist, falling back to `default` when nothing usable
/// was supplied.
///
/// An empty or whitespace-only value means "not configured" rather than "allow
/// nothing", because both defaults here are the safe, loopback-only ones.
fn comma_list(supplied: Option<&str>, default: &[&str]) -> Vec<String> {
    match supplied {
        Some(s) if !s.trim().is_empty() => s
            .split(',')
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .collect(),
        _ => default.iter().map(|v| (*v).to_string()).collect(),
    }
}

/// Validate the Qdrant settings this run supplied.
///
/// Every field is written out rather than taken from `QdrantConfig::default()`,
/// whose loopback URL would make `NOTEDTHAT_QDRANT_URL` silently optional.
fn qdrant_from_parts(
    url: Option<String>,
    api_key: Option<String>,
    timeout_ms: Option<&str>,
    connect_timeout_ms: Option<&str>,
) -> Result<QdrantConfig, Error> {
    let url = url.ok_or_else(|| Error::Config {
        message: format!("{} is required", setting(crate::cli::QDRANT_URL_ENV)),
    })?;
    Ok(QdrantConfig {
        url,
        api_key,
        timeout: parse_duration_ms(
            QDRANT_TIMEOUT_MS_ENV,
            timeout_ms,
            notedthat_indexer::qdrant::DEFAULT_TIMEOUT,
        )?,
        connect_timeout: parse_duration_ms(
            QDRANT_CONNECT_TIMEOUT_MS_ENV,
            connect_timeout_ms,
            notedthat_indexer::qdrant::DEFAULT_CONNECT_TIMEOUT,
        )?,
    })
}

/// Parse an integer setting: blank is `None` (see [`non_blank`]), anything else
/// is trimmed and must parse.
fn parse_integer<T: FromStr>(
    var: &str,
    supplied: Option<&str>,
    kind: &str,
) -> Result<Option<T>, Error> {
    non_blank(supplied)
        .map(|raw| {
            raw.parse::<T>().map_err(|_| Error::Config {
                message: format!("{} must be a valid {kind} integer", setting(var)),
            })
        })
        .transpose()
}

/// [`parse_integer`] for a setting where zero means nothing, so is refused.
fn optional_positive<T: FromStr + Default + PartialEq>(
    var: &str,
    supplied: Option<&str>,
) -> Result<Option<T>, Error> {
    let value = parse_integer::<T>(var, supplied, "positive")?;
    if value == Some(T::default()) {
        return Err(Error::Config {
            message: format!("{} must be > 0", setting(var)),
        });
    }
    Ok(value)
}

/// [`optional_positive`], `default` when blank or absent.
fn positive<T: FromStr + Default + PartialEq>(
    var: &str,
    supplied: Option<&str>,
    default: T,
) -> Result<T, Error> {
    Ok(optional_positive(var, supplied)?.unwrap_or(default))
}

/// [`positive`] for a millisecond setting held as a [`Duration`].
fn parse_duration_ms(
    var: &str,
    supplied: Option<&str>,
    default: Duration,
) -> Result<Duration, Error> {
    Ok(optional_positive(var, supplied)?.map_or(default, Duration::from_millis))
}

/// The raw embedder settings, before validation.
///
/// A struct rather than eight positional arguments, because eight `Option<String>`
/// parameters in a row is a call site nothing can typecheck.
struct EmbedderParts {
    endpoint_url: Option<String>,
    model: Option<String>,
    api_key: Option<String>,
    dimensions: Option<String>,
    batch_size: Option<String>,
    timeout_ms: Option<String>,
    max_retries: Option<String>,
    max_input_tokens: Option<String>,
}

/// Embedder configuration.
#[derive(Clone)]
pub struct EmbedderConfig {
    /// OpenAI-compatible API base URL including its version segment, e.g.
    /// `https://api.openai.com/v1` (`EMBEDDING_ENDPOINT_URL`; required).
    pub endpoint_url: String,
    /// Embedding model name (`EMBEDDING_MODEL`; required).
    pub model: String,
    /// API key for the embedding endpoint (`EMBEDDING_API_KEY`; required).
    pub api_key: String,
    /// Output vector dimensions (`EMBEDDING_DIMENSIONS`; required).
    pub dimensions: u32,
    /// Number of texts per embedding batch (`EMBEDDING_BATCH_SIZE`; default `32`).
    pub batch_size: usize,
    /// HTTP request timeout (`EMBEDDING_TIMEOUT_MS`, in milliseconds; default `30000`).
    pub timeout: Duration,
    /// Maximum number of retries on transient failures (`EMBEDDING_MAX_RETRIES`; default `3`).
    pub max_retries: u32,
    /// Maximum tokens per input text (`EMBEDDING_MAX_INPUT_TOKENS`; default `8192`).
    pub max_input_tokens: usize,
}

impl EmbedderConfig {
    /// Default for [`Self::batch_size`].
    pub const DEFAULT_BATCH_SIZE: usize = 32;
    /// Default for [`Self::timeout`].
    pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
    /// Default for [`Self::max_retries`].
    pub const DEFAULT_MAX_RETRIES: u32 = 3;
    /// Default for [`Self::max_input_tokens`].
    pub const DEFAULT_MAX_INPUT_TOKENS: usize = 8192;

    /// Validate the embedder settings this run supplied.
    ///
    /// # Errors
    ///
    /// Returns `Err(Error::Config { .. })` if any required setting is missing or invalid,
    /// including an `EMBEDDING_ENDPOINT_URL` that is not an absolute http(s) URL.
    fn from_parts(parts: EmbedderParts) -> Result<Self, Error> {
        let endpoint_url = parts.endpoint_url.ok_or_else(|| Error::Config {
            message: format!("{} is required", setting(EMBEDDING_ENDPOINT_URL_ENV)),
        })?;
        // The embedder appends `/embeddings` to this URL's path and reqwest sends only http(s),
        // so a value it cannot parse (`api.openai.com`, no scheme) or with another scheme
        // (`htps://…`, `file:///v1`) could never index anything. Refuse it here, naming the
        // setting, rather than per write. The value is not echoed: its query or userinfo may
        // carry a credential.
        if !url::Url::parse(&endpoint_url).is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
        {
            return Err(Error::Config {
                message: format!(
                    "{} must be an absolute http(s) URL, e.g. https://api.openai.com/v1",
                    setting(EMBEDDING_ENDPOINT_URL_ENV)
                ),
            });
        }
        let model = parts.model.ok_or_else(|| Error::Config {
            message: format!("{} is required", setting(EMBEDDING_MODEL_ENV)),
        })?;
        let api_key = parts.api_key.ok_or_else(|| Error::Config {
            message: format!("{} is required", setting(EMBEDDING_API_KEY_ENV)),
        })?;
        let dimensions = optional_positive(EMBEDDING_DIMENSIONS_ENV, parts.dimensions.as_deref())?
            .ok_or_else(|| Error::Config {
                message: format!("{} is required", setting(EMBEDDING_DIMENSIONS_ENV)),
            })?;
        Ok(Self {
            endpoint_url,
            model,
            api_key,
            dimensions,
            batch_size: positive(
                EMBEDDING_BATCH_SIZE_ENV,
                parts.batch_size.as_deref(),
                Self::DEFAULT_BATCH_SIZE,
            )?,
            timeout: parse_duration_ms(
                EMBEDDING_TIMEOUT_MS_ENV,
                parts.timeout_ms.as_deref(),
                Self::DEFAULT_TIMEOUT,
            )?,
            // The one numeric setting where zero means something: no retries.
            max_retries: parse_integer(
                EMBEDDING_MAX_RETRIES_ENV,
                parts.max_retries.as_deref(),
                "non-negative",
            )?
            .unwrap_or(Self::DEFAULT_MAX_RETRIES),
            max_input_tokens: positive(
                EMBEDDING_MAX_INPUT_TOKENS_ENV,
                parts.max_input_tokens.as_deref(),
                Self::DEFAULT_MAX_INPUT_TOKENS,
            )?,
        })
    }
}

impl EmbedderConfig {
    /// The endpoint URL without userinfo, query or fragment, any of which may carry a
    /// credential (`?api-key=…`), for the log and the manifest's `endpoint_url_hint`.
    /// `None` when the URL does not parse.
    #[must_use]
    pub fn endpoint_url_redacted(&self) -> Option<String> {
        let mut url = url::Url::parse(&self.endpoint_url).ok()?;
        // Both setters only fail on a URL that cannot carry credentials, which has none to strip.
        let _ = url.set_username("");
        let _ = url.set_password(None);
        url.set_query(None);
        url.set_fragment(None);
        Some(url.as_str().trim_end_matches('/').to_string())
    }

    /// [`Self::endpoint_url_redacted`], when the URL's path is empty or `/`.
    ///
    /// Releases up to 0.12 appended `/v1/embeddings` themselves, so a value written for
    /// them (`https://api.openai.com`, `http://127.0.0.1:11434`) is a bare origin, and now
    /// reaches `/embeddings` at the root and gets a 404 on every write. Startup warns
    /// (`EMBEDDING_ENDPOINT_URL_NO_PATH`) instead of refusing, because a gateway may serve
    /// `/embeddings` at its root.
    #[must_use]
    pub fn endpoint_url_without_path(&self) -> Option<String> {
        let url = url::Url::parse(&self.endpoint_url).ok()?;
        if !matches!(url.path(), "" | "/") {
            return None;
        }
        self.endpoint_url_redacted()
    }
}

// `{:?}` of a configuration must not print a credential (#503). Each impl
// destructures without `..`, so a new field does not compile until it is
// decided how to print it.
impl std::fmt::Debug for Config {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self {
            api_token: _,
            kbs,
            tenant_slug,
            listen_addr,
            storage,
            events,
            log_format,
            qdrant,
            embedder,
            index_concurrency,
            webdav_username,
            webdav_password: _,
            mcp_http_allowed_origins,
            mcp_http_allowed_hosts,
            mcp_anonymous,
            max_patchable_size,
            mcp_max_read_bytes,
            mcp_max_sessions,
            ready_probe_interval,
            metrics_listen_addr,
            request_bounds,
            staging,
            oidc,
        } = self;
        f.debug_struct("Config")
            .field("api_token", &"<redacted>")
            .field("kbs", kbs)
            .field("tenant_slug", tenant_slug)
            .field("listen_addr", listen_addr)
            .field("storage", storage)
            .field("events", events)
            .field("log_format", log_format)
            .field(
                "qdrant",
                // The indexer's `QdrantConfig` derives `Debug`, so its key is masked here.
                &QdrantConfig {
                    api_key: qdrant.api_key.as_ref().map(|_| "<redacted>".into()),
                    ..qdrant.clone()
                },
            )
            .field("embedder", embedder)
            .field("index_concurrency", index_concurrency)
            .field("webdav_username", webdav_username)
            .field("webdav_password", &"<redacted>")
            .field("mcp_http_allowed_origins", mcp_http_allowed_origins)
            .field("mcp_http_allowed_hosts", mcp_http_allowed_hosts)
            .field("mcp_anonymous", mcp_anonymous)
            .field("max_patchable_size", max_patchable_size)
            .field("mcp_max_read_bytes", mcp_max_read_bytes)
            .field("mcp_max_sessions", mcp_max_sessions)
            .field("ready_probe_interval", ready_probe_interval)
            .field("metrics_listen_addr", metrics_listen_addr)
            .field("request_bounds", request_bounds)
            .field("staging", staging)
            .field("oidc", oidc)
            .finish()
    }
}

impl std::fmt::Debug for EmbedderConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self {
            endpoint_url,
            model,
            api_key: _,
            dimensions,
            batch_size,
            timeout,
            max_retries,
            max_input_tokens,
        } = self;
        f.debug_struct("EmbedderConfig")
            .field("endpoint_url", endpoint_url)
            .field("model", model)
            .field("api_key", &"<redacted>")
            .field("dimensions", dimensions)
            .field("batch_size", batch_size)
            .field("timeout", timeout)
            .field("max_retries", max_retries)
            .field("max_input_tokens", max_input_tokens)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::CommandFactory as _;
    use std::collections::BTreeSet;

    /// `{:?}` of the configuration prints none of its credentials, nested ones
    /// included, and still prints the rest (#503).
    #[test]
    fn debug_never_prints_a_credential() {
        let mut config = Config::for_tests();
        config.api_token = "sentinel-api-token-71d2".into();
        config.webdav_password = "sentinel-webdav-password-71d2".into();
        config.embedder.api_key = "sentinel-embedding-key-71d2".into();
        config.qdrant.api_key = Some("sentinel-qdrant-key-71d2".into());

        let printed = format!("{config:?}");
        assert!(!printed.contains("sentinel"), "{printed}");
        assert!(printed.contains(&config.webdav_username), "{printed}");
        assert!(printed.contains(&config.qdrant.url), "{printed}");
        assert!(printed.contains(&config.embedder.model), "{printed}");
        config.qdrant.api_key = None;
        assert!(format!("{config:?}").contains("api_key: None"));
    }

    /// A configuration diagnostic has to be actionable from either direction, so
    /// it names the environment variable, the flag that overrides it, and what is
    /// wrong. Asserting on all three at once keeps the check readable while making
    /// it stricter than a single `contains`.
    fn names_setting(message: &str, env_var: &str, complaint: &str) -> bool {
        message.contains(env_var)
            && message.contains(&notedthat_core::flag_for(env_var))
            && message.contains(complaint)
    }

    /// What every test starts from: enough for `Config::from_cli` to succeed.
    /// Every other setting is absent.
    const DEFAULT_SETTINGS: [(&str, &str); 12] = [
        ("NOTEDTHAT_API_TOKEN", "test-token"),
        ("NOTEDTHAT_KBS", "notes,docs"),
        ("NOTEDTHAT_S3_REGION", "us-east-1"),
        ("NOTEDTHAT_S3_ACCESS_KEY_ID", "key"),
        ("NOTEDTHAT_S3_SECRET_ACCESS_KEY", "secret"),
        ("NOTEDTHAT_QDRANT_URL", "http://localhost:6334"),
        ("NOTEDTHAT_WEBDAV_USERNAME", "webdav-user"),
        ("NOTEDTHAT_WEBDAV_PASSWORD", "webdav-pass"),
        ("EMBEDDING_ENDPOINT_URL", "https://api.openai.com/v1"),
        ("EMBEDDING_MODEL", "text-embedding-3-small"),
        ("EMBEDDING_API_KEY", "sk-test"),
        ("EMBEDDING_DIMENSIONS", "1536"),
    ];

    /// Parse `DEFAULT_SETTINGS` with `overrides` applied (`None` unsets one), as
    /// flags on a command line the environment cannot reach. Each setting is
    /// named by its variable so a test reads like the deployment it describes;
    /// `flag_for` turns that into the flag, and `--flag=` keeps an empty value.
    ///
    /// A name the parser does not know panics rather than erring, even when it
    /// is unset with `None`, so a typo cannot satisfy an `is_err()` test.
    fn parse_config(overrides: &[(&str, Option<&str>)]) -> Result<Config, Error> {
        let mut settings: Vec<(&str, Option<&str>)> = DEFAULT_SETTINGS
            .iter()
            .map(|(key, value)| (*key, Some(*value)))
            .collect();
        let known = cli_env_names();
        for (key, value) in overrides {
            assert!(known.contains(*key), "{key} is not a setting");
            match settings.iter_mut().find(|(existing, _)| existing == key) {
                Some(slot) => slot.1 = *value,
                None => settings.push((key, *value)),
            }
        }
        let argv =
            std::iter::once("notedthat-server".to_owned()).chain(settings.iter().filter_map(
                |(key, value)| Some(format!("{}={}", notedthat_core::flag_for(key), (*value)?)),
            ));
        let cli = ServerCli::parse_without_env(argv)
            .expect("every override names a setting the parser knows");
        Config::from_cli(cli)
    }

    /// Every variable the command line is wired to.
    fn cli_env_names() -> BTreeSet<String> {
        ServerCli::command()
            .get_arguments()
            .filter_map(|arg| Some(arg.get_env()?.to_string_lossy().into_owned()))
            .collect()
    }

    /// Exact messages for the backend selectors and the metrics switch, pinned
    /// before they moved onto `notedthat_core::setting`.
    #[test]
    fn selector_and_switch_messages_are_pinned() {
        let expected_true_false = "expected \"true\" or \"false\"";
        for (var, value, complaint) in [
            (
                "NOTEDTHAT_STORAGE_BACKEND",
                "",
                "must not be empty".to_string(),
            ),
            (
                "NOTEDTHAT_STORAGE_BACKEND",
                " fs",
                "is invalid: expected \"s3\" or \"fs\", got \" fs\"".to_string(),
            ),
            (
                "NOTEDTHAT_EVENTS_BACKEND",
                "",
                "must not be empty".to_string(),
            ),
            (
                "NOTEDTHAT_EVENTS_BACKEND",
                "yes",
                "is invalid: expected \"none\", \"memory\" or \"nats\", got \"yes\"".to_string(),
            ),
            (
                "NOTEDTHAT_METRICS_ENABLED",
                "  ",
                "must not be empty".to_string(),
            ),
            (
                "NOTEDTHAT_METRICS_ENABLED",
                " yes ",
                format!("is invalid: {expected_true_false}, got \"yes\""),
            ),
        ] {
            let error = parse_config(&[(var, Some(value))]).unwrap_err();
            assert_eq!(
                error.to_string(),
                format!("configuration error: {} {complaint}", setting(var)),
                "{var}={value:?}"
            );
        }
        assert!(
            parse_config(&[("NOTEDTHAT_METRICS_ENABLED", Some(" true "))])
                .unwrap()
                .metrics_listen_addr
                .is_some()
        );
    }

    #[test]
    #[should_panic(expected = "NOTEDTHAT_S3_REGON is not a setting")]
    fn parse_config_panics_on_an_unknown_name_even_when_unset() {
        let _ = parse_config(&[("NOTEDTHAT_S3_REGON", None)]);
    }

    #[test]
    fn test_empty_kbs_rejected() {
        let result = parse_config(&[("NOTEDTHAT_KBS", Some(""))]);
        assert!(result.is_err());
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("at least one knowledge base")
        );
    }

    #[test]
    fn test_duplicate_slug_rejected() {
        let result = parse_config(&[("NOTEDTHAT_KBS", Some("notes,notes"))]);
        assert!(result.is_err(), "duplicate slugs should fail");
        let msg = result.unwrap_err().to_string();
        assert!(
            msg.contains("duplicate"),
            "error should mention 'duplicate'"
        );
    }

    #[test]
    fn test_no_tenant_slug_env_var() {
        let cfg = parse_config(&[]).unwrap();
        assert_eq!(cfg.tenant_slug.as_str(), "default");
    }

    #[test]
    fn test_log_format_json() {
        let cfg = parse_config(&[("NOTEDTHAT_LOG_FORMAT", Some("json"))]).unwrap();
        assert_eq!(cfg.log_format, LogFormat::Json);
    }

    #[test]
    fn test_log_format_default_pretty() {
        let cfg = parse_config(&[]).unwrap();
        assert_eq!(cfg.log_format, LogFormat::Pretty);
    }

    #[test]
    fn test_default_listen_addr() {
        let cfg = parse_config(&[]).unwrap();
        assert_eq!(cfg.listen_addr.to_string(), "0.0.0.0:8080");
    }

    #[test]
    fn test_default_staging_directory() {
        let cfg = parse_config(&[]).unwrap();
        assert_eq!(cfg.staging.directory(), std::env::temp_dir());
    }

    #[test]
    fn test_invalid_listen_addr() {
        let result = parse_config(&[("NOTEDTHAT_LISTEN_ADDR", Some("not-a-socket-addr"))]);
        assert!(result.is_err());
    }

    #[test]
    fn test_kbs_parsed_correctly() {
        let cfg = parse_config(&[]).unwrap();
        assert_eq!(cfg.kbs.len(), 2);
        assert!(cfg.kbs.contains_key("notes"));
        assert!(cfg.kbs.contains_key("docs"));
    }

    #[test]
    fn test_missing_api_token_rejected() {
        let result = parse_config(&[("NOTEDTHAT_API_TOKEN", None)]);
        assert!(result.is_err());
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("NOTEDTHAT_API_TOKEN")
        );
    }

    #[test]
    fn test_missing_webdav_username_rejected() {
        let result = parse_config(&[("NOTEDTHAT_WEBDAV_USERNAME", None)]);
        assert!(result.is_err());
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("NOTEDTHAT_WEBDAV_USERNAME")
        );
    }

    #[test]
    fn test_webdav_username_with_colon_rejected() {
        let result = parse_config(&[("NOTEDTHAT_WEBDAV_USERNAME", Some("team:notes"))]);
        let message = result.unwrap_err().to_string();
        assert!(message.contains("NOTEDTHAT_WEBDAV_USERNAME"), "{message}");
        assert!(message.contains("':'"), "{message}");
    }

    #[test]
    fn test_empty_webdav_username_rejected() {
        let result = parse_config(&[("NOTEDTHAT_WEBDAV_USERNAME", Some(""))]);
        assert!(result.is_err());
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("NOTEDTHAT_WEBDAV_USERNAME")
        );
    }

    #[test]
    fn test_missing_webdav_password_rejected() {
        let result = parse_config(&[("NOTEDTHAT_WEBDAV_PASSWORD", None)]);
        assert!(result.is_err());
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("NOTEDTHAT_WEBDAV_PASSWORD")
        );
    }

    #[test]
    fn test_empty_webdav_password_rejected() {
        let result = parse_config(&[("NOTEDTHAT_WEBDAV_PASSWORD", Some(""))]);
        assert!(result.is_err());
        assert!(
            result
                .unwrap_err()
                .to_string()
                .contains("NOTEDTHAT_WEBDAV_PASSWORD")
        );
    }

    #[test]
    fn removed_listener_variables_are_rejected_with_their_replacement() {
        for (key, replacement) in REMOVED_LISTENER_ENV_VARS {
            let result = parse_config(&[(key, Some("some-stale-value"))]);
            let message = result.map_or_else(
                |e| e.to_string(),
                |_| panic!("{key} must be rejected at startup"),
            );

            assert!(message.contains(key), "{key} error must name the variable");
            assert!(
                message.contains(replacement),
                "{key} error must name its replacement"
            );
        }
    }

    #[test]
    fn removed_listener_variables_are_rejected_even_when_empty() {
        let result = parse_config(&[("NOTEDTHAT_MCP_HTTP_ENABLED", Some(""))]);

        assert!(
            result.is_err(),
            "an empty removed variable is still an explicit operator setting"
        );
    }

    #[test]
    fn unset_removed_listener_variables_leave_the_default_listener() {
        let config =
            parse_config(&[]).expect("configuration must parse when no removed variable is set");

        assert_eq!(config.listen_addr.to_string(), "0.0.0.0:8080");
    }

    #[test]
    fn test_webdav_credentials_propagated() {
        let cfg = parse_config(&[
            ("NOTEDTHAT_WEBDAV_USERNAME", Some("myuser")),
            ("NOTEDTHAT_WEBDAV_PASSWORD", Some("mypass")),
        ])
        .unwrap();
        assert_eq!(cfg.webdav_username, "myuser");
        assert_eq!(cfg.webdav_password, "mypass");
    }

    #[test]
    fn mcp_max_read_bytes_defaults_to_the_api_body_cap() {
        let cfg = parse_config(&[("NOTEDTHAT_MCP_MAX_READ_BYTES", None)]).unwrap();
        assert_eq!(cfg.mcp_max_read_bytes, 16 * 1024 * 1024);
    }

    #[test]
    fn mcp_max_read_bytes_accepts_explicit_bytes() {
        let cfg = parse_config(&[("NOTEDTHAT_MCP_MAX_READ_BYTES", Some("4096"))]).unwrap();
        assert_eq!(cfg.mcp_max_read_bytes, 4096);
    }

    #[test]
    fn mcp_max_read_bytes_empty_or_blank_is_the_default_like_its_siblings() {
        for value in ["", "   "] {
            let cfg = parse_config(&[("NOTEDTHAT_MCP_MAX_READ_BYTES", Some(value))]).unwrap();
            assert_eq!(
                cfg.mcp_max_read_bytes,
                notedthat_mcp::DEFAULT_MAX_READ_BYTES,
                "{value:?}"
            );
        }
    }

    #[test]
    fn mcp_max_read_bytes_rejects_zero_and_non_numbers() {
        for (value, fragment) in [
            ("0", "must be > 0"),
            ("lots", "must be a valid positive integer"),
        ] {
            let result = parse_config(&[("NOTEDTHAT_MCP_MAX_READ_BYTES", Some(value))]);
            assert!(matches!(result, Err(Error::Config { .. })));
            assert!(names_setting(
                &result.unwrap_err().to_string(),
                "NOTEDTHAT_MCP_MAX_READ_BYTES",
                fragment
            ));
        }
    }

    #[test]
    fn mcp_max_sessions_defaults_to_the_documented_bound() {
        let cfg = parse_config(&[("NOTEDTHAT_MCP_MAX_SESSIONS", None)]).unwrap();
        assert_eq!(cfg.mcp_max_sessions, notedthat_mcp::DEFAULT_MAX_SESSIONS);
        assert_eq!(cfg.mcp_max_sessions, 256);
    }

    #[test]
    fn mcp_max_sessions_accepts_an_explicit_count() {
        let cfg = parse_config(&[("NOTEDTHAT_MCP_MAX_SESSIONS", Some("1024"))]).unwrap();
        assert_eq!(cfg.mcp_max_sessions, 1024);
    }

    #[test]
    fn mcp_max_sessions_empty_or_blank_is_the_default_like_its_siblings() {
        for value in ["", "   "] {
            let cfg = parse_config(&[("NOTEDTHAT_MCP_MAX_SESSIONS", Some(value))]).unwrap();
            assert_eq!(
                cfg.mcp_max_sessions,
                notedthat_mcp::DEFAULT_MAX_SESSIONS,
                "{value:?}"
            );
        }
    }

    #[test]
    fn mcp_max_sessions_rejects_zero_and_non_numbers() {
        for (value, fragment) in [
            ("0", "must be > 0"),
            ("-1", "must be a valid positive integer"),
            ("many", "must be a valid positive integer"),
            ("1.5", "must be a valid positive integer"),
        ] {
            let result = parse_config(&[("NOTEDTHAT_MCP_MAX_SESSIONS", Some(value))]);
            assert!(matches!(result, Err(Error::Config { .. })), "{value:?}");
            assert!(
                names_setting(
                    &result.unwrap_err().to_string(),
                    "NOTEDTHAT_MCP_MAX_SESSIONS",
                    fragment
                ),
                "{value:?}"
            );
        }
    }

    /// The session bound is neither `fs`'s nor `s3`'s, so it must not be in the
    /// list that refuses a setting the active backend does not own — the list a
    /// new `NOTEDTHAT_*` variable is most often wrongly added to.
    #[test]
    fn mcp_max_sessions_is_not_a_backend_owned_setting() {
        assert!(
            !backend_owned_settings(&ServerCli::default())
                .iter()
                .any(|(name, _, _)| *name == "NOTEDTHAT_MCP_MAX_SESSIONS")
        );
    }

    const REQUEST_BOUND_SETTINGS: [&str; 4] = [
        "NOTEDTHAT_REQUEST_TIMEOUT_MS",
        "NOTEDTHAT_WEBDAV_REQUEST_TIMEOUT_MS",
        "NOTEDTHAT_MAX_REQUESTS_IN_FLIGHT",
        "NOTEDTHAT_HEADER_READ_TIMEOUT_MS",
    ];

    #[test]
    fn request_bounds_default_to_the_documented_values() {
        let cfg = parse_config(&[]).unwrap();
        assert_eq!(cfg.request_bounds, RequestBoundsConfig::default());
        assert_eq!(cfg.request_bounds.request_timeout, Duration::from_secs(30));
        assert_eq!(
            cfg.request_bounds.webdav_request_timeout,
            Duration::from_mins(2)
        );
        assert_eq!(cfg.request_bounds.max_requests_in_flight, 512);
        assert_eq!(
            cfg.request_bounds.header_read_timeout,
            Duration::from_secs(30)
        );
    }

    #[test]
    fn request_bounds_accept_explicit_values() {
        let cfg = parse_config(&[
            ("NOTEDTHAT_REQUEST_TIMEOUT_MS", Some("1500")),
            ("NOTEDTHAT_WEBDAV_REQUEST_TIMEOUT_MS", Some("600000")),
            ("NOTEDTHAT_MAX_REQUESTS_IN_FLIGHT", Some("64")),
            ("NOTEDTHAT_HEADER_READ_TIMEOUT_MS", Some("2500")),
        ])
        .unwrap();
        assert_eq!(
            cfg.request_bounds,
            RequestBoundsConfig {
                request_timeout: Duration::from_millis(1500),
                webdav_request_timeout: Duration::from_mins(10),
                max_requests_in_flight: 64,
                header_read_timeout: Duration::from_millis(2500),
            }
        );
    }

    #[test]
    fn request_bounds_empty_or_blank_is_the_default() {
        for value in ["", "   "] {
            let overrides: Vec<_> = REQUEST_BOUND_SETTINGS
                .iter()
                .map(|name| (*name, Some(value)))
                .collect();
            let cfg = parse_config(&overrides).unwrap();
            assert_eq!(
                cfg.request_bounds,
                RequestBoundsConfig::default(),
                "{value:?}"
            );
        }
    }

    #[test]
    fn request_bounds_refuse_zero_and_non_numbers() {
        for name in REQUEST_BOUND_SETTINGS {
            let not_a_number = "must be a valid positive integer";
            for (value, fragment) in [
                ("0", "must be > 0"),
                ("-1", not_a_number),
                ("soon", not_a_number),
                ("1.5", not_a_number),
            ] {
                let result = parse_config(&[(name, Some(value))]);
                assert!(
                    matches!(result, Err(Error::Config { .. })),
                    "{name}={value:?}"
                );
                assert!(
                    names_setting(&result.unwrap_err().to_string(), name, fragment),
                    "{name}={value:?}"
                );
            }
        }
    }

    #[test]
    fn max_requests_in_flight_refuses_more_than_a_semaphore_holds() {
        let too_many = (tokio::sync::Semaphore::MAX_PERMITS + 1).to_string();
        let result = parse_config(&[("NOTEDTHAT_MAX_REQUESTS_IN_FLIGHT", Some(too_many.as_str()))]);
        assert!(names_setting(
            &result.unwrap_err().to_string(),
            "NOTEDTHAT_MAX_REQUESTS_IN_FLIGHT",
            "must be at most"
        ));
    }

    /// They bound the transport, not a backend, so an `fs` deployment must be
    /// able to set them as freely as an `s3` one.
    #[test]
    fn request_bounds_are_not_backend_owned_settings() {
        let owned = backend_owned_settings(&ServerCli::default());
        for name in REQUEST_BOUND_SETTINGS {
            assert!(!owned.iter().any(|(owned, _, _)| *owned == name), "{name}");
        }
    }

    #[test]
    fn ready_probe_interval_defaults_to_five_seconds() {
        let cfg = parse_config(&[("NOTEDTHAT_READY_PROBE_INTERVAL_MS", None)]).unwrap();
        assert_eq!(cfg.ready_probe_interval, Duration::from_secs(5));
    }

    #[test]
    fn ready_probe_interval_is_parsed() {
        let cfg = parse_config(&[("NOTEDTHAT_READY_PROBE_INTERVAL_MS", Some("250"))]).unwrap();
        assert_eq!(cfg.ready_probe_interval, Duration::from_millis(250));
    }

    #[test]
    fn ready_probe_interval_rejects_zero_and_nonsense() {
        for (value, complaint) in [
            ("0", "must be > 0"),
            ("soon", "must be a valid positive integer"),
        ] {
            let error =
                parse_config(&[("NOTEDTHAT_READY_PROBE_INTERVAL_MS", Some(value))]).unwrap_err();
            assert!(
                names_setting(
                    &error.to_string(),
                    "NOTEDTHAT_READY_PROBE_INTERVAL_MS",
                    complaint
                ),
                "{value}: {error}"
            );
        }
    }

    #[test]
    fn max_patchable_size_defaults_to_100_mib() {
        let cfg = parse_config(&[("NOTEDTHAT_MAX_PATCHABLE_SIZE", None)]).unwrap();
        assert_eq!(cfg.max_patchable_size, 100 * 1024 * 1024);
    }

    #[test]
    fn max_patchable_size_accepts_explicit_bytes() {
        let cfg = parse_config(&[("NOTEDTHAT_MAX_PATCHABLE_SIZE", Some("52428800"))]).unwrap();
        assert_eq!(cfg.max_patchable_size, 50 * 1024 * 1024);
    }

    #[test]
    fn max_patchable_size_rejects_zero() {
        let result = parse_config(&[("NOTEDTHAT_MAX_PATCHABLE_SIZE", Some("0"))]);
        assert!(matches!(result, Err(Error::Config { .. })));
        assert!(names_setting(
            &result.unwrap_err().to_string(),
            "NOTEDTHAT_MAX_PATCHABLE_SIZE",
            "must be > 0"
        ));
    }

    #[test]
    fn max_patchable_size_rejects_values_over_max_upload_bytes() {
        let result = parse_config(&[("NOTEDTHAT_MAX_PATCHABLE_SIZE", Some("6442450944"))]);
        assert!(matches!(result, Err(Error::Config { .. })));
        assert!(names_setting(
            &result.unwrap_err().to_string(),
            "NOTEDTHAT_MAX_PATCHABLE_SIZE",
            "must not exceed MAX_UPLOAD_BYTES (5 GiB)"
        ));
    }

    #[test]
    fn max_patchable_size_rejects_non_numeric_values() {
        let result = parse_config(&[("NOTEDTHAT_MAX_PATCHABLE_SIZE", Some("not-a-number"))]);
        assert!(matches!(result, Err(Error::Config { .. })));
        assert!(names_setting(
            &result.unwrap_err().to_string(),
            "NOTEDTHAT_MAX_PATCHABLE_SIZE",
            "must be a valid positive integer"
        ));
    }

    #[test]
    fn qdrant_url_missing_returns_error() {
        let result = parse_config(&[("NOTEDTHAT_QDRANT_URL", None)]);
        assert!(result.is_err());
        let msg = result.unwrap_err().to_string();
        assert!(
            msg.contains("NOTEDTHAT_QDRANT_URL"),
            "error should mention the missing var: {msg}"
        );
    }

    #[test]
    fn qdrant_api_key_optional() {
        let cfg = parse_config(&[("NOTEDTHAT_QDRANT_API_KEY", None)]).unwrap();
        assert!(
            cfg.qdrant.api_key.is_none(),
            "api_key should be None when env var is unset"
        );
    }

    #[test]
    fn qdrant_api_key_set_when_present() {
        let cfg = parse_config(&[("NOTEDTHAT_QDRANT_API_KEY", Some("my-secret-key"))]).unwrap();
        assert_eq!(cfg.qdrant.api_key.as_deref(), Some("my-secret-key"));
    }

    #[test]
    fn qdrant_url_propagated_to_config() {
        let cfg = parse_config(&[(
            "NOTEDTHAT_QDRANT_URL",
            Some("http://qdrant.example.com:6334"),
        )])
        .unwrap();
        assert_eq!(cfg.qdrant.url, "http://qdrant.example.com:6334");
    }

    type ReadBack = fn(&Config) -> u64;
    type Overrides = &'static [(&'static str, Option<&'static str>)];

    const OIDC_ON: Overrides = &[
        ("NOTEDTHAT_OIDC_ISSUER", Some("https://idp.example")),
        ("NOTEDTHAT_OIDC_AUDIENCE", Some("notedthat")),
    ];

    fn ms(d: Duration) -> u64 {
        u64::try_from(d.as_millis()).unwrap()
    }

    /// Every numeric setting, how to read it back, and what else it needs.
    fn numeric_settings() -> [(&'static str, ReadBack, Overrides); 17] {
        [
            ("NOTEDTHAT_QDRANT_TIMEOUT_MS", |c| ms(c.qdrant.timeout), &[]),
            (
                "NOTEDTHAT_QDRANT_CONNECT_TIMEOUT_MS",
                |c| ms(c.qdrant.connect_timeout),
                &[],
            ),
            (
                "NOTEDTHAT_READY_PROBE_INTERVAL_MS",
                |c| ms(c.ready_probe_interval),
                &[],
            ),
            (
                "NOTEDTHAT_OIDC_HTTP_TIMEOUT_MS",
                |c| ms(c.oidc.as_ref().unwrap().http_timeout),
                OIDC_ON,
            ),
            (
                "NOTEDTHAT_REQUEST_TIMEOUT_MS",
                |c| ms(c.request_bounds.request_timeout),
                &[],
            ),
            (
                "NOTEDTHAT_WEBDAV_REQUEST_TIMEOUT_MS",
                |c| ms(c.request_bounds.webdav_request_timeout),
                &[],
            ),
            (
                "NOTEDTHAT_HEADER_READ_TIMEOUT_MS",
                |c| ms(c.request_bounds.header_read_timeout),
                &[],
            ),
            (
                "NOTEDTHAT_MAX_REQUESTS_IN_FLIGHT",
                |c| c.request_bounds.max_requests_in_flight as u64,
                &[],
            ),
            (
                "NOTEDTHAT_INDEX_CONCURRENCY",
                |c| c.index_concurrency.get() as u64,
                &[],
            ),
            (
                "NOTEDTHAT_MAX_PATCHABLE_SIZE",
                |c| c.max_patchable_size,
                &[],
            ),
            (
                "NOTEDTHAT_MCP_MAX_READ_BYTES",
                |c| c.mcp_max_read_bytes,
                &[],
            ),
            (
                "NOTEDTHAT_MCP_MAX_SESSIONS",
                |c| c.mcp_max_sessions as u64,
                &[],
            ),
            (
                "EMBEDDING_DIMENSIONS",
                |c| u64::from(c.embedder.dimensions),
                &[],
            ),
            (
                "EMBEDDING_BATCH_SIZE",
                |c| c.embedder.batch_size as u64,
                &[],
            ),
            ("EMBEDDING_TIMEOUT_MS", |c| ms(c.embedder.timeout), &[]),
            (
                "EMBEDDING_MAX_RETRIES",
                |c| u64::from(c.embedder.max_retries),
                &[],
            ),
            (
                "EMBEDDING_MAX_INPUT_TOKENS",
                |c| c.embedder.max_input_tokens as u64,
                &[],
            ),
        ]
    }

    /// One rule for every numeric setting: blank is the default (or "is
    /// required"), the value is trimmed, zero is refused except for
    /// `EMBEDDING_MAX_RETRIES`, and garbage names the setting.
    #[test]
    fn every_numeric_setting_follows_the_blank_and_zero_rule() {
        let message = |result: Result<Config, Error>| match result {
            Err(Error::Config { message }) => message,
            other => panic!("expected a config error, got {other:?}"),
        };
        for (var, read, extra) in numeric_settings() {
            let parse = |value: Option<&str>| {
                let mut overrides = extra.to_vec();
                overrides.push((var, value));
                parse_config(&overrides)
            };
            let default = (var != "EMBEDDING_DIMENSIONS").then(|| read(&parse(None).unwrap()));
            for blank in ["", "  "] {
                if var == "EMBEDDING_DIMENSIONS" {
                    assert_eq!(
                        message(parse(Some(blank))),
                        format!("{} is required", setting(var))
                    );
                } else {
                    assert_eq!(
                        Some(read(&parse(Some(blank)).unwrap())),
                        default,
                        "{var}={blank:?}"
                    );
                }
            }
            assert_eq!(read(&parse(Some(" 5 ")).unwrap()), 5, "{var}");
            if var == "EMBEDDING_MAX_RETRIES" {
                assert_eq!(read(&parse(Some("0")).unwrap()), 0);
                assert_eq!(
                    message(parse(Some("x"))),
                    format!("{} must be a valid non-negative integer", setting(var))
                );
            } else {
                assert_eq!(
                    message(parse(Some("0"))),
                    format!("{} must be > 0", setting(var))
                );
                assert_eq!(
                    message(parse(Some("x"))),
                    format!("{} must be a valid positive integer", setting(var))
                );
            }
        }
    }

    #[test]
    fn a_missing_qdrant_url_is_reported_before_a_bad_qdrant_timeout() {
        let error = parse_config(&[
            ("NOTEDTHAT_QDRANT_URL", None),
            ("NOTEDTHAT_QDRANT_TIMEOUT_MS", Some("0")),
        ])
        .unwrap_err();
        assert!(
            names_setting(&error.to_string(), "NOTEDTHAT_QDRANT_URL", "is required"),
            "{error}"
        );
    }

    /// Unset Qdrant timeouts take the indexer's defaults, which are the
    /// values docs/CONFIGURATION.md documents.
    #[test]
    fn qdrant_timeouts_default_to_the_indexer_defaults() {
        use notedthat_indexer::qdrant::{DEFAULT_CONNECT_TIMEOUT, DEFAULT_TIMEOUT};
        let cfg = parse_config(&[
            ("NOTEDTHAT_QDRANT_TIMEOUT_MS", None),
            ("NOTEDTHAT_QDRANT_CONNECT_TIMEOUT_MS", None),
        ])
        .unwrap();
        assert_eq!(cfg.qdrant.timeout, DEFAULT_TIMEOUT);
        assert_eq!(cfg.qdrant.connect_timeout, DEFAULT_CONNECT_TIMEOUT);
        assert_eq!(DEFAULT_TIMEOUT, Duration::from_secs(30));
        assert_eq!(DEFAULT_CONNECT_TIMEOUT, Duration::from_secs(10));
    }

    #[test]
    fn embedding_endpoint_url_missing() {
        let result = parse_config(&[("EMBEDDING_ENDPOINT_URL", None)]);
        assert!(result.is_err());
        let msg = result.unwrap_err().to_string();
        assert!(
            msg.contains("EMBEDDING_ENDPOINT_URL"),
            "error should mention the missing var: {msg}"
        );
    }

    #[test]
    fn embedding_endpoint_url_that_is_not_an_absolute_url_is_refused() {
        for raw in [
            "api.openai.com",
            "api.openai.com/v1?api-key=secret",
            "/v1",
            "mailto:ops@example.com",
            "htps://api.openai.com/v1",
            "ftp://api.openai.com/v1",
            "file:///v1",
        ] {
            let msg = parse_config(&[("EMBEDDING_ENDPOINT_URL", Some(raw))])
                .unwrap_err()
                .to_string();
            assert!(
                msg.contains("EMBEDDING_ENDPOINT_URL") && msg.contains("absolute http(s) URL"),
                "url {raw}: {msg}"
            );
            assert!(!msg.contains("secret"), "url {raw} echoed: {msg}");
        }
    }

    #[test]
    fn embedding_model_missing() {
        let result = parse_config(&[("EMBEDDING_MODEL", None)]);
        assert!(result.is_err());
        let msg = result.unwrap_err().to_string();
        assert!(
            msg.contains("EMBEDDING_MODEL"),
            "error should mention the missing var: {msg}"
        );
    }

    #[test]
    fn embedding_api_key_missing() {
        let result = parse_config(&[("EMBEDDING_API_KEY", None)]);
        assert!(result.is_err());
        let msg = result.unwrap_err().to_string();
        assert!(
            msg.contains("EMBEDDING_API_KEY"),
            "error should mention the missing var: {msg}"
        );
    }

    #[test]
    fn embedding_dimensions_missing() {
        let result = parse_config(&[("EMBEDDING_DIMENSIONS", None)]);
        assert!(result.is_err());
        let msg = result.unwrap_err().to_string();
        assert!(
            msg.contains("EMBEDDING_DIMENSIONS"),
            "error should mention the missing var: {msg}"
        );
    }

    #[test]
    fn embedding_dimensions_invalid() {
        let result = parse_config(&[("EMBEDDING_DIMENSIONS", Some("not-a-number"))]);
        assert!(result.is_err());
        let msg = result.unwrap_err().to_string();
        assert!(
            msg.contains("EMBEDDING_DIMENSIONS"),
            "error should mention the invalid var: {msg}"
        );
    }

    #[test]
    fn embedding_batch_size_default() {
        let cfg = parse_config(&[("EMBEDDING_BATCH_SIZE", None)]).unwrap();
        assert_eq!(cfg.embedder.batch_size, 32);
    }

    fn index_concurrency_from(value: Option<&str>) -> Result<NonZeroUsize, Error> {
        parse_config(&[("NOTEDTHAT_INDEX_CONCURRENCY", value)]).map(|cfg| cfg.index_concurrency)
    }

    #[test]
    fn index_concurrency_defaults_to_eight_when_unset_or_blank() {
        for value in [None, Some(""), Some("  ")] {
            let concurrency = index_concurrency_from(value).unwrap();
            assert_eq!(concurrency, DEFAULT_INDEX_CONCURRENCY, "for {value:?}");
            assert_eq!(concurrency.get(), 8);
        }
    }

    #[test]
    fn index_concurrency_accepts_any_positive_integer() {
        assert_eq!(index_concurrency_from(Some("1")).unwrap().get(), 1);
        assert_eq!(index_concurrency_from(Some("16")).unwrap().get(), 16);
    }

    #[test]
    fn index_concurrency_rejects_zero() {
        let message = index_concurrency_from(Some("0")).unwrap_err().to_string();
        assert!(
            names_setting(&message, "NOTEDTHAT_INDEX_CONCURRENCY", "must be > 0"),
            "{message}"
        );
    }

    #[test]
    fn index_concurrency_rejects_negative_and_malformed_values() {
        for value in ["-1", "abc", "2.5", "8 files"] {
            let message = index_concurrency_from(Some(value)).unwrap_err().to_string();
            assert!(
                names_setting(
                    &message,
                    "NOTEDTHAT_INDEX_CONCURRENCY",
                    "must be a valid positive integer"
                ),
                "for {value:?}: {message}"
            );
        }
    }

    #[test]
    fn index_concurrency_leaves_batch_size_alone() {
        let cfg = parse_config(&[("NOTEDTHAT_INDEX_CONCURRENCY", Some("3"))]).unwrap();
        assert_eq!(cfg.index_concurrency.get(), 3);
        assert_eq!(
            cfg.embedder.batch_size, 32,
            "file concurrency leaves batch size alone"
        );
    }

    #[test]
    fn embedding_timeout_ms_default() {
        let cfg = parse_config(&[("EMBEDDING_TIMEOUT_MS", None)]).unwrap();
        assert_eq!(cfg.embedder.timeout, Duration::from_secs(30));
    }

    #[test]
    fn embedding_max_retries_default() {
        let cfg = parse_config(&[("EMBEDDING_MAX_RETRIES", None)]).unwrap();
        assert_eq!(cfg.embedder.max_retries, 3);
    }

    #[test]
    fn embedding_max_input_tokens_default() {
        let cfg = parse_config(&[("EMBEDDING_MAX_INPUT_TOKENS", None)]).unwrap();
        assert_eq!(cfg.embedder.max_input_tokens, 8192);
    }

    fn embedder_with_url(endpoint_url: &str) -> EmbedderConfig {
        EmbedderConfig {
            endpoint_url: endpoint_url.to_string(),
            model: "m".to_string(),
            api_key: "k".to_string(),
            dimensions: 3,
            batch_size: 32,
            timeout: Duration::from_secs(30),
            max_retries: 3,
            max_input_tokens: 8192,
        }
    }

    #[test]
    fn endpoint_url_redacted_drops_every_credential_carrier() {
        for (raw, expected) in [
            (
                "https://api.openai.com/v1",
                Some("https://api.openai.com/v1"),
            ),
            (
                "https://user:secret@gw.example/openai/v1/?api-key=secret#secret",
                Some("https://gw.example/openai/v1"),
            ),
            ("not a url", None),
        ] {
            assert_eq!(
                embedder_with_url(raw).endpoint_url_redacted().as_deref(),
                expected,
                "url {raw}"
            );
        }
    }

    #[test]
    fn endpoint_url_without_path_flags_bare_origins_only() {
        for (raw, expected) in [
            ("https://api.openai.com", Some("https://api.openai.com")),
            ("http://127.0.0.1:11434/", Some("http://127.0.0.1:11434")),
            ("https://user:secret@gw.example", Some("https://gw.example")),
            (
                "https://gw.example/?api-key=secret#secret",
                Some("https://gw.example"),
            ),
            ("https://gw.example?key=secret", Some("https://gw.example")),
            ("https://api.openai.com/v1", None),
            ("https://api.openai.com/v1/", None),
            (
                "https://generativelanguage.googleapis.com/v1beta/openai",
                None,
            ),
            ("not a url", None),
        ] {
            assert_eq!(
                embedder_with_url(raw)
                    .endpoint_url_without_path()
                    .as_deref(),
                expected,
                "url {raw}"
            );
        }
    }

    #[test]
    fn embedder_fields_propagated_to_config() {
        let cfg = parse_config(&[]).unwrap();
        assert_eq!(cfg.embedder.endpoint_url, "https://api.openai.com/v1");
        assert_eq!(cfg.embedder.model, "text-embedding-3-small");
        assert_eq!(cfg.embedder.api_key, "sk-test");
        assert_eq!(cfg.embedder.dimensions, 1536);
    }

    mod mcp_http {
        use super::*;

        #[test]
        fn mcp_http_defaults() {
            let cfg = parse_config(&[]).unwrap();
            assert_eq!(cfg.mcp_http_allowed_origins, vec!["null"]);
            assert_eq!(
                cfg.mcp_http_allowed_hosts,
                vec!["127.0.0.1", "localhost", "::1"]
            );
        }

        #[test]
        fn mcp_http_empty_origins_defaults_to_null() {
            let cfg = parse_config(&[("NOTEDTHAT_MCP_HTTP_ALLOWED_ORIGINS", Some(""))]).unwrap();
            assert_eq!(cfg.mcp_http_allowed_origins, vec!["null"]);
        }

        #[test]
        fn mcp_http_whitespace_origins_defaults_to_null() {
            let cfg = parse_config(&[("NOTEDTHAT_MCP_HTTP_ALLOWED_ORIGINS", Some("   "))]).unwrap();
            assert_eq!(cfg.mcp_http_allowed_origins, vec!["null"]);
        }

        #[test]
        fn mcp_http_single_origin() {
            let cfg = parse_config(&[(
                "NOTEDTHAT_MCP_HTTP_ALLOWED_ORIGINS",
                Some("https://example.com"),
            )])
            .unwrap();
            assert_eq!(cfg.mcp_http_allowed_origins, vec!["https://example.com"]);
        }

        #[test]
        fn mcp_http_multiple_origins_comma_separated() {
            let cfg = parse_config(&[(
                "NOTEDTHAT_MCP_HTTP_ALLOWED_ORIGINS",
                Some("https://example.com,https://other.com"),
            )])
            .unwrap();
            assert_eq!(
                cfg.mcp_http_allowed_origins,
                vec!["https://example.com", "https://other.com"]
            );
        }

        #[test]
        fn mcp_http_origins_with_whitespace_trimmed() {
            let cfg = parse_config(&[(
                "NOTEDTHAT_MCP_HTTP_ALLOWED_ORIGINS",
                Some("  https://example.com  ,  https://other.com  "),
            )])
            .unwrap();
            assert_eq!(
                cfg.mcp_http_allowed_origins,
                vec!["https://example.com", "https://other.com"]
            );
        }

        #[test]
        fn mcp_http_empty_hosts_defaults_to_loopback() {
            let cfg = parse_config(&[("NOTEDTHAT_MCP_HTTP_ALLOWED_HOSTS", Some(""))]).unwrap();
            assert_eq!(
                cfg.mcp_http_allowed_hosts,
                vec!["127.0.0.1", "localhost", "::1"]
            );
        }

        #[test]
        fn mcp_http_whitespace_hosts_defaults_to_loopback() {
            let cfg = parse_config(&[("NOTEDTHAT_MCP_HTTP_ALLOWED_HOSTS", Some("   "))]).unwrap();
            assert_eq!(
                cfg.mcp_http_allowed_hosts,
                vec!["127.0.0.1", "localhost", "::1"]
            );
        }

        #[test]
        fn mcp_http_single_host() {
            let cfg =
                parse_config(&[("NOTEDTHAT_MCP_HTTP_ALLOWED_HOSTS", Some("example.com"))]).unwrap();
            assert_eq!(cfg.mcp_http_allowed_hosts, vec!["example.com"]);
        }

        #[test]
        fn mcp_http_multiple_hosts_comma_separated() {
            let cfg = parse_config(&[(
                "NOTEDTHAT_MCP_HTTP_ALLOWED_HOSTS",
                Some("example.com,other.com"),
            )])
            .unwrap();
            assert_eq!(cfg.mcp_http_allowed_hosts, vec!["example.com", "other.com"]);
        }

        #[test]
        fn mcp_http_hosts_with_whitespace_trimmed() {
            let cfg = parse_config(&[(
                "NOTEDTHAT_MCP_HTTP_ALLOWED_HOSTS",
                Some("  example.com  ,  other.com  "),
            )])
            .unwrap();
            assert_eq!(cfg.mcp_http_allowed_hosts, vec!["example.com", "other.com"]);
        }

        #[test]
        fn mcp_anonymous_defaults_to_auto() {
            let cfg = parse_config(&[]).unwrap();
            assert_eq!(cfg.mcp_anonymous, McpAnonymous::Auto);
        }

        #[test]
        fn mcp_anonymous_empty_or_blank_is_auto_like_its_siblings() {
            // Compose hands every MCP variable through as `${VAR-}`, so an
            // unset variable arrives as an empty string.
            for value in ["", "   "] {
                let cfg = parse_config(&[("NOTEDTHAT_MCP_ANONYMOUS", Some(value))]).unwrap();
                assert_eq!(cfg.mcp_anonymous, McpAnonymous::Auto, "{value:?}");
            }
        }

        #[test]
        fn mcp_anonymous_never_in_any_case() {
            for value in ["never", "NEVER", " Never "] {
                let cfg = parse_config(&[("NOTEDTHAT_MCP_ANONYMOUS", Some(value))]).unwrap();
                assert_eq!(cfg.mcp_anonymous, McpAnonymous::Never, "{value:?}");
            }
        }

        #[test]
        fn an_unknown_mcp_anonymous_mode_is_refused_rather_than_defaulted() {
            let err = parse_config(&[("NOTEDTHAT_MCP_ANONYMOUS", Some("nevr"))])
                .unwrap_err()
                .to_string();
            assert!(
                err.contains("NOTEDTHAT_MCP_ANONYMOUS") && err.contains("nevr"),
                "names the setting and the value: {err}"
            );
        }

        #[test]
        fn mcp_http_with_empty_token_fails() {
            let result = parse_config(&[("NOTEDTHAT_API_TOKEN", Some(""))]);
            assert!(result.is_err());
            let msg = result.unwrap_err().to_string();
            assert!(
                msg.contains("NOTEDTHAT_API_TOKEN"),
                "error should mention NOTEDTHAT_API_TOKEN: {msg}"
            );
        }

        #[test]
        fn mcp_http_with_whitespace_token_fails() {
            let result = parse_config(&[("NOTEDTHAT_API_TOKEN", Some("   "))]);
            assert!(result.is_err());
            let msg = result.unwrap_err().to_string();
            assert!(
                msg.contains("NOTEDTHAT_API_TOKEN"),
                "error should mention NOTEDTHAT_API_TOKEN: {msg}"
            );
        }
    }

    mod storage_backend {
        use super::*;

        #[test]
        fn the_default_is_s3_so_existing_deployments_are_unaffected() {
            {
                let parsed = parse_config(&[]);
                let config = parsed.expect("valid");
                assert_eq!(config.storage.kind(), StorageBackendKind::S3);
            };
        }

        #[test]
        fn selecting_fs_reads_the_fs_variables_and_stops_requiring_s3() {
            {
                let parsed = parse_config(&[
                    ("NOTEDTHAT_STORAGE_BACKEND", Some("fs")),
                    ("NOTEDTHAT_FS_ROOT", Some("/srv/notedthat")),
                    ("NOTEDTHAT_S3_REGION", None),
                    ("NOTEDTHAT_S3_ACCESS_KEY_ID", None),
                    ("NOTEDTHAT_S3_SECRET_ACCESS_KEY", None),
                ]);
                let config = parsed.expect("valid");
                assert_eq!(config.storage.kind(), StorageBackendKind::Fs);
            };
        }

        /// Unlike `NOTEDTHAT_LOG_FORMAT`, a typo here must not fall back — it would
        /// silently point the server at a different store.
        #[test]
        fn an_unknown_backend_is_refused_rather_than_defaulted() {
            {
                let parsed = parse_config(&[("NOTEDTHAT_STORAGE_BACKEND", Some("filesystem"))]);
                let error = parsed.unwrap_err().to_string();
                assert!(error.contains("expected \"s3\" or \"fs\""), "{error}");
                assert!(error.contains("filesystem"), "{error}");
            };
        }

        #[test]
        fn an_empty_backend_selector_is_refused() {
            {
                let parsed = parse_config(&[("NOTEDTHAT_STORAGE_BACKEND", Some(""))]);
                let error = parsed.unwrap_err().to_string();
                assert!(error.contains("must not be empty"), "{error}");
            };
        }

        #[test]
        fn selecting_fs_without_a_root_names_the_variable() {
            {
                let parsed = parse_config(&[
                    ("NOTEDTHAT_STORAGE_BACKEND", Some("fs")),
                    ("NOTEDTHAT_S3_REGION", None),
                    ("NOTEDTHAT_S3_ACCESS_KEY_ID", None),
                    ("NOTEDTHAT_S3_SECRET_ACCESS_KEY", None),
                ]);
                let error = parsed.unwrap_err().to_string();
                assert!(
                    names_setting(&error, "NOTEDTHAT_FS_ROOT", "is required"),
                    "{error}"
                );
            };
        }

        #[test]
        fn leftover_s3_variables_under_fs_are_reported_together() {
            {
                let parsed = parse_config(&[
                    ("NOTEDTHAT_STORAGE_BACKEND", Some("fs")),
                    ("NOTEDTHAT_FS_ROOT", Some("/srv/notedthat")),
                ]);
                let error = parsed.unwrap_err().to_string();
                assert!(error.contains("belong to the s3 backend"), "{error}");
                // All of them at once, not one per restart.
                assert!(error.contains("NOTEDTHAT_S3_REGION"), "{error}");
                assert!(error.contains("NOTEDTHAT_S3_ACCESS_KEY_ID"), "{error}");
                assert!(error.contains("NOTEDTHAT_S3_SECRET_ACCESS_KEY"), "{error}");
                assert!(error.contains("NOTEDTHAT_STORAGE_BACKEND=s3"), "{error}");
            };
        }

        #[test]
        fn s3_reconcile_defaults_on_and_is_parsed() {
            let cfg = parse_config(&[("NOTEDTHAT_S3_RECONCILE", None)]).unwrap();
            let StorageConfig::S3(s3) = &cfg.storage else {
                panic!("the placeholder selects s3")
            };
            assert!(s3.reconcile_on_startup);

            let cfg = parse_config(&[("NOTEDTHAT_S3_RECONCILE", Some("false"))]).unwrap();
            let StorageConfig::S3(s3) = &cfg.storage else {
                panic!("the placeholder selects s3")
            };
            assert!(!s3.reconcile_on_startup);

            let error = parse_config(&[("NOTEDTHAT_S3_RECONCILE", Some("sometimes"))])
                .unwrap_err()
                .to_string();
            assert!(
                names_setting(
                    &error,
                    "NOTEDTHAT_S3_RECONCILE",
                    "expected \"true\" or \"false\""
                ),
                "{error}"
            );
        }

        #[test]
        fn s3_reconcile_under_fs_is_refused() {
            {
                let parsed = parse_config(&[
                    ("NOTEDTHAT_STORAGE_BACKEND", Some("fs")),
                    ("NOTEDTHAT_FS_ROOT", Some("/srv/notedthat")),
                    ("NOTEDTHAT_S3_REGION", None),
                    ("NOTEDTHAT_S3_ACCESS_KEY_ID", None),
                    ("NOTEDTHAT_S3_SECRET_ACCESS_KEY", None),
                    ("NOTEDTHAT_S3_RECONCILE", Some("true")),
                ]);
                let error = parsed.unwrap_err().to_string();
                assert!(error.contains("belong to the s3 backend"), "{error}");
                assert!(error.contains("NOTEDTHAT_S3_RECONCILE"), "{error}");
            };
        }

        #[test]
        fn s3_allow_unenforced_conditional_writes_defaults_off_and_is_parsed() {
            const VAR: &str = "NOTEDTHAT_S3_ALLOW_UNENFORCED_CONDITIONAL_WRITES";
            let cfg = parse_config(&[(VAR, None)]).unwrap();
            let StorageConfig::S3(s3) = &cfg.storage else {
                panic!("the placeholder selects s3")
            };
            assert!(!s3.allow_unenforced_conditional_writes);

            let cfg = parse_config(&[(VAR, Some("true"))]).unwrap();
            let StorageConfig::S3(s3) = &cfg.storage else {
                panic!("the placeholder selects s3")
            };
            assert!(s3.allow_unenforced_conditional_writes);

            let error = parse_config(&[(VAR, Some("maybe"))])
                .unwrap_err()
                .to_string();
            assert!(
                names_setting(&error, VAR, "expected \"true\" or \"false\""),
                "{error}"
            );
        }

        #[test]
        fn s3_allow_unenforced_conditional_writes_under_fs_is_refused() {
            {
                let parsed = parse_config(&[
                    ("NOTEDTHAT_STORAGE_BACKEND", Some("fs")),
                    ("NOTEDTHAT_FS_ROOT", Some("/srv/notedthat")),
                    ("NOTEDTHAT_S3_REGION", None),
                    ("NOTEDTHAT_S3_ACCESS_KEY_ID", None),
                    ("NOTEDTHAT_S3_SECRET_ACCESS_KEY", None),
                    (
                        "NOTEDTHAT_S3_ALLOW_UNENFORCED_CONDITIONAL_WRITES",
                        Some("true"),
                    ),
                ]);
                let error = parsed.unwrap_err().to_string();
                assert!(error.contains("belong to the s3 backend"), "{error}");
                assert!(
                    error.contains("NOTEDTHAT_S3_ALLOW_UNENFORCED_CONDITIONAL_WRITES"),
                    "{error}"
                );
            };
        }

        /// The case this check exists for: the operator sets a root and forgets the
        /// selector, and would otherwise get a healthy S3 deployment with an unread root.
        #[test]
        fn an_fs_root_without_the_selector_is_refused_and_says_why() {
            {
                let parsed = parse_config(&[("NOTEDTHAT_FS_ROOT", Some("/srv/notedthat"))]);
                let error = parsed.unwrap_err().to_string();
                assert!(
                    names_setting(&error, "NOTEDTHAT_STORAGE_BACKEND", "is unset"),
                    "{error}"
                );
                assert!(error.contains("NOTEDTHAT_FS_ROOT"), "{error}");
                assert!(error.contains("NOTEDTHAT_STORAGE_BACKEND=fs"), "{error}");
            };
        }

        /// An empty value is still a value — matching how removed variables are checked.
        #[test]
        fn an_empty_cross_backend_variable_still_counts() {
            {
                let parsed = parse_config(&[
                    ("NOTEDTHAT_STORAGE_BACKEND", Some("fs")),
                    ("NOTEDTHAT_FS_ROOT", Some("/srv/notedthat")),
                    ("NOTEDTHAT_S3_REGION", Some("")),
                    ("NOTEDTHAT_S3_ACCESS_KEY_ID", None),
                    ("NOTEDTHAT_S3_SECRET_ACCESS_KEY", None),
                ]);
                let error = parsed.unwrap_err().to_string();
                assert!(error.contains("NOTEDTHAT_S3_REGION"), "{error}");
            };
        }

        /// The rejection table is checked against each adapter's own inventory, so it
        /// cannot drift from what those adapters actually read.
        #[test]
        fn the_rejection_table_matches_each_adapter_inventory() {
            let table = backend_owned_settings(&ServerCli::default());
            let s3: Vec<&str> = table
                .iter()
                .filter(|(_, kind, _)| *kind == StorageBackendKind::S3)
                .map(|(name, _, _)| *name)
                .collect();
            let fs: Vec<&str> = table
                .iter()
                .filter(|(_, kind, _)| *kind == StorageBackendKind::Fs)
                .map(|(name, _, _)| *name)
                .collect();
            assert_eq!(s3, notedthat_storage_s3::S3_ENV_VARS.to_vec());
            assert_eq!(fs, notedthat_storage_fs::FS_ENV_VARS.to_vec());

            let wired = cli_env_names();
            for (name, _, _) in &table {
                assert!(wired.contains(*name), "{name} is read but has no flag");
            }
        }

        /// A default `ServerCli` supplies nothing, so nothing can be an offender —
        /// the guard against a field being wired to the wrong entry in the table.
        #[test]
        fn nothing_is_supplied_by_a_default_command_line() {
            assert!(
                backend_owned_settings(&ServerCli::default())
                    .iter()
                    .all(|(_, _, supplied)| !supplied)
            );
        }
    }

    mod events_backend {
        use super::*;

        #[test]
        fn the_default_is_none_so_existing_deployments_publish_nothing() {
            {
                let parsed = parse_config(&[]);
                let config = parsed.expect("valid");
                assert_eq!(config.events.kind(), EventsBackendKind::None);
            };
        }

        #[test]
        fn memory_reads_its_capacity_and_defaults_it() {
            {
                let parsed = parse_config(&[("NOTEDTHAT_EVENTS_BACKEND", Some("memory"))]);
                let config = parsed.expect("valid");
                match config.events {
                    EventsConfig::Memory(memory) => {
                        assert_eq!(memory.capacity, notedthat_events::DEFAULT_MEMORY_CAPACITY);
                    }
                    other => panic!("expected memory, got {other:?}"),
                }
            };
            {
                let parsed = parse_config(&[
                    ("NOTEDTHAT_EVENTS_BACKEND", Some("memory")),
                    ("NOTEDTHAT_EVENTS_MEMORY_CAPACITY", Some("250")),
                ]);
                let config = parsed.expect("valid");
                match config.events {
                    EventsConfig::Memory(memory) => assert_eq!(memory.capacity, 250),
                    other => panic!("expected memory, got {other:?}"),
                }
            };
        }

        #[test]
        fn nats_requires_its_url_and_names_the_variable() {
            {
                let parsed = parse_config(&[("NOTEDTHAT_EVENTS_BACKEND", Some("nats"))]);
                let error = parsed.unwrap_err().to_string();
                assert!(
                    names_setting(&error, "NOTEDTHAT_NATS_URL", "is required"),
                    "{error}"
                );
            };
            {
                let parsed = parse_config(&[
                    ("NOTEDTHAT_EVENTS_BACKEND", Some("nats")),
                    ("NOTEDTHAT_NATS_URL", Some("nats://broker:4222")),
                    ("NOTEDTHAT_NATS_STREAM", Some("evt")),
                    ("NOTEDTHAT_NATS_MAX_AGE_SECS", Some("60")),
                ]);
                let config = parsed.expect("valid");
                match config.events {
                    EventsConfig::Nats(nats) => {
                        assert_eq!(nats.connect.url, "nats://broker:4222");
                        assert_eq!(nats.stream, "evt");
                        assert_eq!(nats.max_age, Duration::from_mins(1));
                    }
                    other => panic!("expected nats, got {other:?}"),
                }
            };
        }

        /// A typo must not fall back to `none`: the server would start and simply
        /// never announce a change.
        #[test]
        fn an_unknown_events_backend_is_refused_rather_than_defaulted() {
            {
                let parsed = parse_config(&[("NOTEDTHAT_EVENTS_BACKEND", Some("kafka"))]);
                let error = parsed.unwrap_err().to_string();
                assert!(
                    error.contains("expected \"none\", \"memory\" or \"nats\""),
                    "{error}"
                );
                assert!(error.contains("kafka"), "{error}");
            };
            {
                let parsed = parse_config(&[("NOTEDTHAT_EVENTS_BACKEND", Some(""))]);
                let error = parsed.unwrap_err().to_string();
                assert!(
                    names_setting(&error, "NOTEDTHAT_EVENTS_BACKEND", "must not be empty"),
                    "{error}"
                );
            };
        }

        #[test]
        fn nats_variables_under_memory_are_reported_together_with_the_fix() {
            {
                let parsed = parse_config(&[
                    ("NOTEDTHAT_EVENTS_BACKEND", Some("memory")),
                    ("NOTEDTHAT_NATS_URL", Some("nats://broker:4222")),
                    ("NOTEDTHAT_NATS_STREAM", Some("evt")),
                ]);
                let error = parsed.unwrap_err().to_string();
                assert!(
                    names_setting(&error, "NOTEDTHAT_EVENTS_BACKEND", "is memory"),
                    "{error}"
                );
                assert!(error.contains("belong to the nats backend"), "{error}");
                assert!(error.contains("NOTEDTHAT_NATS_URL"), "{error}");
                assert!(error.contains("NOTEDTHAT_NATS_STREAM"), "{error}");
                assert!(error.contains("NOTEDTHAT_EVENTS_BACKEND=nats"), "{error}");
            };
        }

        /// The operator configures a broker and forgets the selector: the highest-value
        /// case, since the server would otherwise start healthy and silent.
        #[test]
        fn a_nats_url_without_the_selector_is_refused_and_says_why() {
            {
                let parsed = parse_config(&[("NOTEDTHAT_NATS_URL", Some("nats://broker:4222"))]);
                let error = parsed.unwrap_err().to_string();
                assert!(
                    names_setting(&error, "NOTEDTHAT_EVENTS_BACKEND", "is unset"),
                    "{error}"
                );
                assert!(error.contains("default none backend"), "{error}");
                assert!(error.contains("NOTEDTHAT_EVENTS_BACKEND=nats"), "{error}");
            };
        }

        /// Both unselected backends' variables at once: each owner is named, and
        /// each fix is offered.
        #[test]
        fn offenders_from_two_backends_are_grouped_by_owner() {
            {
                let parsed = parse_config(&[
                    ("NOTEDTHAT_EVENTS_MEMORY_CAPACITY", Some("10")),
                    ("NOTEDTHAT_NATS_URL", Some("nats://broker:4222")),
                ]);
                let error = parsed.unwrap_err().to_string();
                assert!(error.contains("belong to the memory backend"), "{error}");
                assert!(error.contains("belong to the nats backend"), "{error}");
                assert!(
                    error.contains(
                        "NOTEDTHAT_EVENTS_BACKEND=memory or NOTEDTHAT_EVENTS_BACKEND=nats"
                    ),
                    "{error}"
                );
            };
        }

        #[test]
        fn the_rejection_table_matches_each_adapter_inventory() {
            let table = events_owned_settings(&ServerCli::default());
            let memory: Vec<&str> = table
                .iter()
                .filter(|(_, kind, _)| *kind == EventsBackendKind::Memory)
                .map(|(name, _, _)| *name)
                .collect();
            let nats: Vec<&str> = table
                .iter()
                .filter(|(_, kind, _)| *kind == EventsBackendKind::Nats)
                .map(|(name, _, _)| *name)
                .collect();
            assert_eq!(memory, notedthat_events::MEMORY_ENV_VARS.to_vec());
            let expected: Vec<&str> = notedthat_nats::NATS_CONNECT_ENV_VARS
                .iter()
                .chain(notedthat_events::NATS_ENV_VARS.iter())
                .copied()
                .collect();
            let mut nats_sorted = nats.clone();
            nats_sorted.sort_unstable();
            let mut expected_sorted = expected;
            expected_sorted.sort_unstable();
            assert_eq!(nats_sorted, expected_sorted);

            let wired = cli_env_names();
            for (name, _, _) in &table {
                assert!(wired.contains(*name), "{name} is read but has no flag");
            }
            assert!(
                table.iter().all(|(_, _, supplied)| !supplied),
                "a default command line supplies nothing"
            );
        }
    }

    /// The metrics listener (D69).
    mod metrics {
        use super::*;

        fn config_with(
            overrides: &[(&str, Option<&str>)],
        ) -> Result<super::super::Config, super::super::Error> {
            parse_config(overrides)
        }

        #[test]
        fn the_default_is_off_so_nothing_is_bound_and_nothing_is_recorded() {
            let config = config_with(&[]).expect("a default configuration is valid");
            assert!(config.metrics_listen_addr.is_none());
        }

        #[test]
        fn enabling_it_binds_loopback_by_default() {
            let config = config_with(&[("NOTEDTHAT_METRICS_ENABLED", Some("true"))])
                .expect("metrics on their own are enough to enable the listener");
            assert_eq!(
                config
                    .metrics_listen_addr
                    .expect("an enabled listener has an address")
                    .to_string(),
                "127.0.0.1:9090",
                "the default bind must stay loopback: the exposition is unauthenticated"
            );
        }

        #[test]
        fn an_explicit_address_is_taken_verbatim() {
            let config = config_with(&[
                ("NOTEDTHAT_METRICS_ENABLED", Some("true")),
                ("NOTEDTHAT_METRICS_LISTEN_ADDR", Some("0.0.0.0:9187")),
            ])
            .expect("an operator may publish the listener deliberately");
            assert_eq!(
                config.metrics_listen_addr.map(|a| a.to_string()),
                Some("0.0.0.0:9187".to_string())
            );
        }

        /// §6.5: a mis-spelled value must not quietly read as off. A deployment
        /// that believes it is being scraped and is not looks exactly like a
        /// healthy one until someone needs the graph.
        #[test]
        fn an_unknown_value_is_refused_rather_than_defaulted() {
            let error = config_with(&[("NOTEDTHAT_METRICS_ENABLED", Some("yes"))])
                .expect_err("\"yes\" is not a value this setting takes");
            let message = error.to_string();
            assert!(
                names_setting(&message, "NOTEDTHAT_METRICS_ENABLED", "is invalid"),
                "{message}"
            );
            assert!(
                message.contains("yes"),
                "the refusal quotes the value: {message}"
            );
        }

        #[test]
        fn an_empty_value_is_refused_too() {
            let error = config_with(&[("NOTEDTHAT_METRICS_ENABLED", Some(""))])
                .expect_err("an empty value says nothing about which was meant");
            assert!(
                names_setting(
                    &error.to_string(),
                    "NOTEDTHAT_METRICS_ENABLED",
                    "must not be empty"
                ),
                "{error}"
            );
        }

        /// An address nothing binds is the same mistake as a setting nothing
        /// reads, so it is refused the way an unselected backend's settings are.
        #[test]
        fn an_address_without_the_switch_is_refused_and_says_why() {
            let error = config_with(&[("NOTEDTHAT_METRICS_LISTEN_ADDR", Some("0.0.0.0:9090"))])
                .expect_err("an address alone opens no listener");
            let message = error.to_string();
            assert!(
                message.contains("NOTEDTHAT_METRICS_LISTEN_ADDR"),
                "{message}"
            );
            assert!(
                message.contains("NOTEDTHAT_METRICS_ENABLED=true"),
                "the refusal names the fix: {message}"
            );
        }

        #[test]
        fn an_address_while_explicitly_disabled_is_refused_too() {
            let error = config_with(&[
                ("NOTEDTHAT_METRICS_ENABLED", Some("false")),
                ("NOTEDTHAT_METRICS_LISTEN_ADDR", Some("0.0.0.0:9090")),
            ])
            .expect_err("false plus an address is still an address nothing binds");
            assert!(
                names_setting(&error.to_string(), "NOTEDTHAT_METRICS_ENABLED", "is false"),
                "{error}"
            );
        }

        /// An empty value is no value, as it is for its siblings.
        ///
        /// Compose passes an unset variable through as `${VAR-}`, which reaches
        /// the server as the empty string — the reason `NOTEDTHAT_MCP_ANONYMOUS`
        /// documents "unset or empty means `auto`" and the two MCP bounds have
        /// `_empty_or_blank_is_the_default_like_its_siblings`. Refusing here
        /// would stop a deployment that names the variable without setting it,
        /// over an address nobody configured. The refusal is for an address that
        /// really was supplied and really would be ignored, which the test above
        /// pins.
        #[test]
        fn an_empty_address_is_no_address() {
            for blank in ["", "   "] {
                let config = config_with(&[("NOTEDTHAT_METRICS_LISTEN_ADDR", Some(blank))])
                    .expect("a blank address is no address, and metrics stay off");
                assert_eq!(config.metrics_listen_addr, None, "{blank:?}");
            }
        }

        #[test]
        fn an_invalid_address_is_refused() {
            let error = config_with(&[
                ("NOTEDTHAT_METRICS_ENABLED", Some("true")),
                ("NOTEDTHAT_METRICS_LISTEN_ADDR", Some("not-a-socket-addr")),
            ])
            .expect_err("the address is parsed, not trusted");
            assert!(
                names_setting(
                    &error.to_string(),
                    "NOTEDTHAT_METRICS_LISTEN_ADDR",
                    "is invalid"
                ),
                "{error}"
            );
        }
    }

    mod oidc {
        use super::*;

        const ISSUER: &str = "https://auth.example.com/application/o/notedthat/";

        #[test]
        fn no_oidc_settings_means_no_verifier() {
            let cfg = parse_config(&[]).expect("valid config");
            assert!(cfg.oidc.is_none());
        }

        #[test]
        fn an_issuer_with_an_audience_enables_oidc_with_the_defaults() {
            let cfg = parse_config(&[
                ("NOTEDTHAT_OIDC_ISSUER", Some(ISSUER)),
                ("NOTEDTHAT_OIDC_AUDIENCE", Some("notedthat, mcp-client")),
            ])
            .expect("valid config");
            let oidc = cfg.oidc.expect("configured");
            assert_eq!(oidc.issuer, ISSUER, "the operator's spelling is kept");
            assert_eq!(oidc.audiences, vec!["notedthat", "mcp-client"]);
            assert_eq!(oidc.username_claim, "preferred_username");
            assert_eq!(oidc.groups_claim, "groups");
            assert_eq!(oidc.http_timeout, Duration::from_secs(5));
            assert_eq!(oidc.resource, None);
            assert_eq!(oidc.ca_cert, None);
            assert_eq!(
                oidc.discovery_url(),
                "https://auth.example.com/application/o/notedthat/.well-known/openid-configuration"
            );
        }

        #[test]
        fn every_oidc_setting_is_read() {
            let cfg = parse_config(&[
                ("NOTEDTHAT_OIDC_ISSUER", Some("https://auth.example.com")),
                ("NOTEDTHAT_OIDC_AUDIENCE", Some("notedthat")),
                ("NOTEDTHAT_OIDC_USERNAME_CLAIM", Some("email")),
                (
                    "NOTEDTHAT_OIDC_GROUPS_CLAIM",
                    Some("urn:zitadel:iam:org:project:roles"),
                ),
                ("NOTEDTHAT_OIDC_HTTP_TIMEOUT_MS", Some("250")),
                (
                    "NOTEDTHAT_OIDC_RESOURCE",
                    Some("https://notes.example.com/"),
                ),
            ])
            .expect("valid config");
            let oidc = cfg.oidc.expect("configured");
            assert_eq!(oidc.username_claim, "email");
            assert_eq!(oidc.groups_claim, "urn:zitadel:iam:org:project:roles");
            assert_eq!(oidc.http_timeout, Duration::from_millis(250));
            assert_eq!(
                oidc.resource.as_deref(),
                Some("https://notes.example.com"),
                "the resource is an origin, so its trailing slash is dropped"
            );
        }

        #[test]
        fn oidc_settings_without_an_issuer_are_rejected() {
            let error = parse_config(&[
                ("NOTEDTHAT_OIDC_AUDIENCE", Some("notedthat")),
                ("NOTEDTHAT_OIDC_GROUPS_CLAIM", Some("roles")),
            ])
            .expect_err("refused");
            let message = error.to_string();
            assert!(
                names_setting(&message, "NOTEDTHAT_OIDC_ISSUER", "unset"),
                "{message}"
            );
            assert!(message.contains("NOTEDTHAT_OIDC_AUDIENCE"), "{message}");
            assert!(message.contains("NOTEDTHAT_OIDC_GROUPS_CLAIM"), "{message}");
        }

        #[test]
        fn an_issuer_without_an_audience_is_rejected() {
            let error =
                parse_config(&[("NOTEDTHAT_OIDC_ISSUER", Some(ISSUER))]).expect_err("refused");
            assert!(
                names_setting(&error.to_string(), "NOTEDTHAT_OIDC_AUDIENCE", "required"),
                "{error}"
            );
        }

        #[test]
        fn an_issuer_that_is_not_an_http_url_is_rejected() {
            for bad in ["auth.example.com", "ldap://auth.example.com", ""] {
                let error = parse_config(&[
                    ("NOTEDTHAT_OIDC_ISSUER", Some(bad)),
                    ("NOTEDTHAT_OIDC_AUDIENCE", Some("notedthat")),
                ])
                .expect_err("refused");
                assert!(
                    error.to_string().contains("NOTEDTHAT_OIDC_ISSUER"),
                    "{bad}: {error}"
                );
            }
        }

        #[test]
        fn an_empty_claim_name_and_a_zero_timeout_are_rejected() {
            for (var, value) in [
                ("NOTEDTHAT_OIDC_USERNAME_CLAIM", " "),
                ("NOTEDTHAT_OIDC_GROUPS_CLAIM", ""),
                ("NOTEDTHAT_OIDC_HTTP_TIMEOUT_MS", "0"),
                ("NOTEDTHAT_OIDC_RESOURCE", "notes.example.com"),
                (
                    "NOTEDTHAT_OIDC_RESOURCE",
                    "https://notes.example.com/mcp?tenant=a",
                ),
                (
                    "NOTEDTHAT_OIDC_RESOURCE",
                    "https://notes.example.com/mcp#top",
                ),
                ("NOTEDTHAT_OIDC_CA_CERT", "/nonexistent/ca.pem"),
            ] {
                let error = parse_config(&[
                    ("NOTEDTHAT_OIDC_ISSUER", Some(ISSUER)),
                    ("NOTEDTHAT_OIDC_AUDIENCE", Some("notedthat")),
                    (var, Some(value)),
                ])
                .expect_err("refused");
                assert!(error.to_string().contains(var), "{var}: {error}");
            }
        }
    }
}
