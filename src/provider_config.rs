//! Persistent provider configuration (`~/.ct/config.toml`).
//!
//! The CLI and the desktop UI share **one** file. It describes an
//! ordered list of providers, each with its own endpoint, optional
//! credentials and optional model list.
//!
//! ## File shape
//!
//! ```toml
//! default_provider = "deepseek"
//!
//! [[providers]]
//! name          = "deepseek"
//! base_url      = "https://api.deepseek.com/v1"
//! api_key       = "sk-..."            # either plain …
//! # api_key_env = "DEEPSEEK_API_KEY"   # … or an env-var reference
//! default_model = "deepseek-chat"
//! models        = ["deepseek-chat", "deepseek-reasoner"]
//! ```
//!
//! **Windows note:** TOML basic strings treat `\` as an escape, so a
//! Windows path inside the file must be written as `"C:\\dir\\x"` or
//! as a literal string `'C:\dir\x'`. Endpoints (`http://…`) are not
//! affected.
//!
//! ## Priority (deliberate, user-confirmed)
//!
//! `explicit argument > config file > environment variable > built-in default`
//!
//! The config file deliberately outranks `CT_*` environment variables:
//! the file is what the user wrote down on purpose, whereas the env is
//! often global/short-lived. Explicit flags (and the UI's "this run
//! only" overrides) still win over everything.
//!
//! ## Secret handling
//!
//! * A provider holds **either** `api_key` (plaintext) **or**
//!   `api_key_env` (the *name* of an environment variable). Setting
//!   both is a configuration error — behaviour would be undecidable.
//! * [`ConfigError`] messages never contain a key value; parse errors
//!   report the file path, the line number and the parser's message
//!   (not the offending source snippet).
//! * [`ProviderView`] (what the UI receives) carries a **mask** only,
//!   so a saved key never travels back to the frontend.
//! * Saving merges by provider name: an untouched key is carried over
//!   from the previous file, so a mask can never be written back.

use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// Endpoint used when neither a flag, the config file nor the
/// environment supplies one (Ollama's default OpenAI-compatible port).
pub const DEFAULT_BASE_URL: &str = "http://localhost:11434/v1";

/// Environment variable carrying an endpoint override.
pub const ENV_BASE_URL: &str = "CT_BASE_URL";
/// Environment variable carrying an API key override.
pub const ENV_API_KEY: &str = "CT_API_KEY";
/// Environment variable carrying a model override.
pub const ENV_MODEL: &str = "CT_MODEL";

// ---------------------------------------------------------------------------
// Paths
// ---------------------------------------------------------------------------

/// Default config file: `~/.ct/config.toml` — same directory as
/// `runs.db` (see [`crate::store::default_db_path`]).
pub fn default_config_path() -> PathBuf {
    if let Some(home) = dirs::home_dir() {
        home.join(".ct").join("config.toml")
    } else {
        PathBuf::from(".ct/config.toml")
    }
}

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

/// Every failure mode of loading / resolving / saving the config.
///
/// Messages are user-facing: they name the file, the provider and the
/// field involved, but **never** an API key value.
#[derive(Debug)]
pub enum ConfigError {
    /// The file could not be read/written.
    Io { path: PathBuf, message: String },
    /// The TOML could not be parsed or did not match the schema.
    Parse {
        path: PathBuf,
        line: Option<usize>,
        message: String,
    },
    /// The file parsed but is semantically invalid (duplicate name,
    /// dangling `default_provider`, conflicting key modes, …).
    Invalid {
        path: Option<PathBuf>,
        message: String,
    },
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigError::Io { path, message } => {
                write!(f, "config file {}: {}", path.display(), message)
            }
            ConfigError::Parse {
                path,
                line,
                message,
            } => match line {
                Some(line) => write!(f, "config file {}:{}: {}", path.display(), line, message),
                None => write!(f, "config file {}: {}", path.display(), message),
            },
            ConfigError::Invalid {
                path: Some(path),
                message,
            } => write!(f, "invalid config ({}): {}", path.display(), message),
            ConfigError::Invalid { path: None, message } => write!(f, "invalid config: {}", message),
        }
    }
}

impl std::error::Error for ConfigError {}

fn invalid(path: Option<&Path>, message: impl Into<String>) -> ConfigError {
    ConfigError::Invalid {
        path: path.map(Path::to_path_buf),
        message: message.into(),
    }
}

// ---------------------------------------------------------------------------
// Schema
// ---------------------------------------------------------------------------

/// One configured provider.
#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProviderConfig {
    /// Unique identifier shown in the UI and used by `--provider`.
    pub name: String,
    /// Provider root, e.g. `https://api.deepseek.com/v1`.
    pub base_url: String,
    /// Plaintext key. Mutually exclusive with [`Self::api_key_env`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    /// Name of an environment variable holding the key. Mutually
    /// exclusive with [`Self::api_key`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api_key_env: Option<String>,
    /// Preferred model for this provider.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model: Option<String>,
    /// Models offered in the UI dropdown. Empty means "type any id".
    #[serde(default)]
    pub models: Vec<String>,
}

impl ProviderConfig {
    fn trimmed_api_key(&self) -> Option<&str> {
        self.api_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    fn trimmed_api_key_env(&self) -> Option<&str> {
        self.api_key_env
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }
}

/// Redacted `Debug`: a stray `{:?}` must never print a credential.
impl fmt::Debug for ProviderConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProviderConfig")
            .field("name", &self.name)
            .field("base_url", &self.base_url)
            .field(
                "api_key",
                &self.trimmed_api_key().map(|_| "<redacted>"),
            )
            .field("api_key_env", &self.api_key_env)
            .field("default_model", &self.default_model)
            .field("models", &self.models)
            .finish()
    }
}

/// The whole file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ProviderConfigFile {
    /// Provider used when none is named explicitly. Defaults to the
    /// first entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_provider: Option<String>,
    /// Ordered; the order is preserved (it is the UI list order).
    #[serde(default)]
    pub providers: Vec<ProviderConfig>,
}

impl ProviderConfigFile {
    /// Look a provider up by name (trimmed comparison).
    pub fn provider(&self, name: &str) -> Option<&ProviderConfig> {
        let name = name.trim();
        self.providers.iter().find(|p| p.name.trim() == name)
    }

    fn default_provider_name(&self) -> Option<&str> {
        self.default_provider
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }
}

// ---------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------

/// Structural validation: the invariants that must hold for provider
/// *selection* to be unambiguous. Run on every load.
pub fn validate_structure(cfg: &ProviderConfigFile, path: Option<&Path>) -> Result<(), ConfigError> {
    let mut seen: HashSet<&str> = HashSet::new();
    for p in &cfg.providers {
        let name = p.name.trim();
        if name.is_empty() {
            return Err(invalid(path, "a provider has an empty `name`"));
        }
        if !seen.insert(name) {
            return Err(invalid(
                path,
                format!("duplicate provider name `{}` (names must be unique)", name),
            ));
        }
        if p.base_url.trim().is_empty() {
            return Err(invalid(
                path,
                format!("provider `{}` has an empty `base_url`", name),
            ));
        }
        for m in &p.models {
            if m.trim().is_empty() {
                return Err(invalid(
                    path,
                    format!("provider `{}` has an empty entry in `models`", name),
                ));
            }
        }
    }
    if let Some(default) = cfg.default_provider_name() {
        if !cfg.providers.iter().any(|p| p.name.trim() == default) {
            let available: Vec<&str> = cfg.providers.iter().map(|p| p.name.trim()).collect();
            return Err(invalid(
                path,
                format!(
                    "default_provider `{}` does not match any provider (configured: {})",
                    default,
                    if available.is_empty() {
                        "<none>".to_string()
                    } else {
                        available.join(", ")
                    }
                ),
            ));
        }
    }
    Ok(())
}

/// Everything [`validate_structure`] checks, plus the credential rules
/// that only make sense when writing a file (a provider may not set
/// both key modes).
pub fn validate_for_save(
    cfg: &ProviderConfigFile,
    path: Option<&Path>,
) -> Result<(), ConfigError> {
    validate_structure(cfg, path)?;
    for p in &cfg.providers {
        if p.trimmed_api_key().is_some() && p.trimmed_api_key_env().is_some() {
            return Err(invalid(
                path,
                format!(
                    "provider `{}` sets both `api_key` and `api_key_env`; exactly one is allowed",
                    p.name.trim()
                ),
            ));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Load / save
// ---------------------------------------------------------------------------

/// Load the config file.
///
/// * file missing → `Ok(None)` (silent built-in defaults, no file is
///   created and nothing is logged as an error);
/// * file present but broken → `Err`, never a panic and never a
///   silently-empty config;
/// * the file is only ever **read** here.
pub fn load_config(path: &Path) -> Result<Option<ProviderConfigFile>, ConfigError> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(ConfigError::Io {
                path: path.to_path_buf(),
                message: e.to_string(),
            })
        }
    };

    let cfg: ProviderConfigFile = toml::from_str(&text).map_err(|e| {
        let line = e.span().map(|span| {
            // Byte offsets are not guaranteed to be char boundaries,
            // so count newlines with a byte iterator instead of
            // slicing the &str.
            text.bytes().take(span.start).filter(|b| *b == b'\n').count() + 1
        });
        ConfigError::Parse {
            path: path.to_path_buf(),
            line,
            // `message()` (not `Display`) — the latter echoes the
            // offending source snippet, which may sit next to a key.
            message: e.message().to_string(),
        }
    })?;

    validate_structure(&cfg, Some(path))?;
    Ok(Some(cfg))
}

/// Serialize a config to TOML (no validation).
pub fn serialize_config(cfg: &ProviderConfigFile) -> Result<String, ConfigError> {
    toml::to_string(cfg).map_err(|e| invalid(None, format!("serializing config: {}", e)))
}

/// Temporarily-file path next to `path` (same volume, so the rename
/// is atomic).
fn temp_path(path: &Path) -> PathBuf {
    let file_name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "config.toml".to_string());
    let tmp_name = format!("{}.tmp.{}", file_name, std::process::id());
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(tmp_name),
        _ => PathBuf::from(tmp_name),
    }
}

/// Validate, then write atomically: temp file in the same directory,
/// `sync_all`, rename over the target.
///
/// Validation failing means **nothing is written** — the existing file
/// keeps both its bytes and its mtime. A `.tmp` file never survives.
pub fn save_config(path: &Path, cfg: &ProviderConfigFile) -> Result<(), ConfigError> {
    validate_for_save(cfg, Some(path))?;
    let text = serialize_config(cfg)?;

    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| ConfigError::Io {
                path: parent.to_path_buf(),
                message: e.to_string(),
            })?;
        }
    }

    let tmp = temp_path(path);
    let write = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(e) = write {
        let _ = fs::remove_file(&tmp);
        return Err(ConfigError::Io {
            path: tmp,
            message: e.to_string(),
        });
    }

    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(ConfigError::Io {
            path: path.to_path_buf(),
            message: e.to_string(),
        });
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Environment access (injectable so tests stay deterministic)
// ---------------------------------------------------------------------------

/// Read-only view of environment variables.
pub trait EnvSource {
    fn get(&self, name: &str) -> Option<String>;
}

/// The process environment.
pub struct ProcessEnv;

impl EnvSource for ProcessEnv {
    fn get(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }
}

/// A fixed map — tests use this instead of mutating process state.
pub struct MapEnv {
    vars: std::collections::HashMap<String, String>,
}

impl MapEnv {
    pub fn new<K, V>(pairs: impl IntoIterator<Item = (K, V)>) -> Self
    where
        K: Into<String>,
        V: Into<String>,
    {
        Self {
            vars: pairs.into_iter().map(|(k, v)| (k.into(), v.into())).collect(),
        }
    }

    pub fn empty() -> Self {
        Self {
            vars: std::collections::HashMap::new(),
        }
    }
}

impl EnvSource for MapEnv {
    fn get(&self, name: &str) -> Option<String> {
        self.vars.get(name).cloned()
    }
}

// ---------------------------------------------------------------------------
// Credential resolution
// ---------------------------------------------------------------------------

/// Resolve a provider's key, per the written rules:
///
/// 1. `api_key` if set → use it;
/// 2. else `api_key_env` → read that variable; missing/empty is a
///    configuration error naming the provider and the variable;
/// 3. neither → `None` (legit for unauthenticated endpoints);
/// 4. both set → configuration error (behaviour would be undecidable).
///
/// The returned error never contains a key value.
pub fn resolve_api_key(
    provider: &ProviderConfig,
    env: &dyn EnvSource,
) -> Result<Option<String>, ConfigError> {
    let plain = provider.trimmed_api_key();
    let var = provider.trimmed_api_key_env();
    match (plain, var) {
        (Some(_), Some(var)) => Err(invalid(
            None,
            format!(
                "provider `{}` sets both `api_key` and `api_key_env` ({}); exactly one is allowed",
                provider.name.trim(),
                var
            ),
        )),
        (Some(key), None) => Ok(Some(key.to_string())),
        (None, Some(var)) => match env.get(var) {
            Some(value) if !value.trim().is_empty() => Ok(Some(value)),
            _ => Err(invalid(
                None,
                format!(
                    "provider `{}` uses api_key_env = `{}`, but that environment variable is not set (or is empty)",
                    provider.name.trim(),
                    var
                ),
            )),
        },
        (None, None) => Ok(None),
    }
}

// ---------------------------------------------------------------------------
// Resolution (priority chain)
// ---------------------------------------------------------------------------

/// Explicit, per-run overrides. In the CLI these come from flags; in
/// the UI they come from the "this run only" fields. They outrank the
/// config file.
#[derive(Debug, Clone, Default)]
pub struct EndpointOverrides<'a> {
    pub provider: Option<&'a str>,
    pub base_url: Option<&'a str>,
    pub api_key: Option<&'a str>,
    pub model: Option<&'a str>,
}

/// What a run should use, with the source of each field already
/// collapsed into a single value.
#[derive(Clone, PartialEq)]
pub struct ResolvedEndpoint {
    /// Name of the provider that was selected (`None` when the config
    /// file is absent/empty).
    pub provider: Option<String>,
    pub base_url: String,
    pub api_key: Option<String>,
    /// `None` means "the caller falls back to the design's `model:`".
    pub model: Option<String>,
    /// Path the config was read from, for explicit "loaded / not
    /// loaded" reporting.
    pub config_path: Option<PathBuf>,
}

impl ResolvedEndpoint {
    /// Secret-free description of the credential source, for
    /// `ct config show` and logs.
    pub fn key_presence(&self) -> &'static str {
        if self.api_key.is_some() {
            "set"
        } else {
            "none"
        }
    }
}

/// Redacted `Debug`: the key is reported as `<redacted>`.
impl fmt::Debug for ResolvedEndpoint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ResolvedEndpoint")
            .field("provider", &self.provider)
            .field("base_url", &self.base_url)
            .field("api_key", &self.api_key.as_ref().map(|_| "<redacted>"))
            .field("model", &self.model)
            .field("config_path", &self.config_path)
            .finish()
    }
}

fn non_empty(value: Option<&str>) -> Option<String> {
    value
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string)
}

fn non_empty_owned(value: Option<String>) -> Option<String> {
    non_empty(value.as_deref())
}

/// Pick the provider the run should use.
///
/// Order: explicit name → file's `default_provider` → first entry.
/// Naming a missing provider (or naming one when no file exists) is an
/// error rather than a silent fallback.
fn select_provider<'a>(
    config: Option<&'a ProviderConfigFile>,
    requested: Option<&str>,
    path: Option<&Path>,
) -> Result<Option<&'a ProviderConfig>, ConfigError> {
    let requested = requested.map(str::trim).filter(|s| !s.is_empty());
    let cfg = match config {
        Some(cfg) if !cfg.providers.is_empty() => cfg,
        _ => {
            if let Some(name) = requested {
                return Err(invalid(
                    path,
                    format!(
                        "provider `{}` was requested but no provider is configured{}",
                        name,
                        match path {
                            Some(p) => format!(" in {}", p.display()),
                            None => String::new(),
                        }
                    ),
                ));
            }
            return Ok(None);
        }
    };

    let name = requested
        .or_else(|| cfg.default_provider_name())
        .unwrap_or_else(|| cfg.providers[0].name.trim());

    match cfg.provider(name) {
        Some(p) => Ok(Some(p)),
        None => {
            let available: Vec<&str> = cfg.providers.iter().map(|p| p.name.trim()).collect();
            Err(invalid(
                path,
                format!(
                    "provider `{}` not found (configured: {})",
                    name,
                    available.join(", ")
                ),
            ))
        }
    }
}

/// Model resolution: explicit → `default_model` → `models[0]` →
/// `CT_MODEL` → `None` (caller uses the design's `model:`).
pub fn resolve_model(
    config: Option<&ProviderConfigFile>,
    config_path: Option<&Path>,
    requested_provider: Option<&str>,
    requested_model: Option<&str>,
    env: &dyn EnvSource,
) -> Result<Option<String>, ConfigError> {
    if let Some(model) = non_empty(requested_model) {
        return Ok(Some(model));
    }
    let selected = select_provider(config, requested_provider, config_path)?;
    if let Some(p) = selected {
        if let Some(model) = non_empty_owned(p.default_model.clone()) {
            return Ok(Some(model));
        }
        if let Some(model) = p.models.iter().find(|m| !m.trim().is_empty()) {
            return Ok(Some(model.trim().to_string()));
        }
    }
    Ok(non_empty_owned(env.get(ENV_MODEL)))
}

/// Resolve endpoint + credential + model for one run.
///
/// `explicit flag > config file > env var > built-in default`, per
/// field. Note the deliberate consequence of the documented chain:
/// when the config file names a provider, that provider's key wins
/// over `CT_API_KEY`; if the provider stores no key at all, the env
/// variable is still consulted before giving up.
pub fn resolve_endpoint(
    config: Option<&ProviderConfigFile>,
    config_path: Option<&Path>,
    overrides: &EndpointOverrides<'_>,
    env: &dyn EnvSource,
) -> Result<ResolvedEndpoint, ConfigError> {
    let selected = select_provider(config, overrides.provider, config_path)?;

    let base_url = non_empty(overrides.base_url)
        .or_else(|| {
            selected
                .map(|p| p.base_url.trim().to_string())
                .filter(|v| !v.is_empty())
        })
        .or_else(|| non_empty_owned(env.get(ENV_BASE_URL)))
        .unwrap_or_else(|| DEFAULT_BASE_URL.to_string());

    let api_key = match non_empty(overrides.api_key) {
        Some(key) => Some(key),
        None => {
            let from_config = match selected {
                Some(p) => resolve_api_key(p, env)?,
                None => None,
            };
            from_config.or_else(|| non_empty_owned(env.get(ENV_API_KEY)))
        }
    };

    let model = resolve_model(
        config,
        config_path,
        overrides.provider,
        overrides.model,
        env,
    )?;

    Ok(ResolvedEndpoint {
        provider: selected.map(|p| p.name.trim().to_string()),
        base_url,
        api_key,
        model,
        config_path: config_path.map(Path::to_path_buf),
    })
}

// ---------------------------------------------------------------------------
// UI view / drafts (key material never crosses this boundary)
// ---------------------------------------------------------------------------

/// Mask a key for display: `sk-…abcd`. Short keys are fully masked.
pub fn mask_key(key: &str) -> String {
    let chars: Vec<char> = key.trim().chars().collect();
    if chars.len() <= 8 {
        return "••••".to_string();
    }
    let head: String = chars[..3].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{}…{}", head, tail)
}

/// Provider as the UI sees it: no key material, only a mask.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderView {
    pub name: String,
    pub base_url: String,
    pub default_model: Option<String>,
    pub models: Vec<String>,
    /// `plain` | `env` | `none` | `conflict`.
    pub key_mode: String,
    /// Environment variable *name* (not a secret) when `key_mode = env`.
    pub api_key_env: Option<String>,
    /// `sk-…abcd` — never the real key.
    pub api_key_masked: Option<String>,
    pub has_api_key: bool,
}

/// Whole file as the UI sees it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderConfigView {
    pub path: String,
    pub exists: bool,
    pub default_provider: Option<String>,
    pub providers: Vec<ProviderView>,
}

/// Build the secret-free view of one provider.
pub fn provider_to_view(provider: &ProviderConfig) -> ProviderView {
    let plain = provider.trimmed_api_key();
    let var = provider.trimmed_api_key_env();
    let key_mode = match (plain.is_some(), var.is_some()) {
        (true, true) => "conflict",
        (true, false) => "plain",
        (false, true) => "env",
        (false, false) => "none",
    };
    ProviderView {
        name: provider.name.trim().to_string(),
        base_url: provider.base_url.trim().to_string(),
        default_model: non_empty_owned(provider.default_model.clone()),
        models: provider
            .models
            .iter()
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty())
            .collect(),
        key_mode: key_mode.to_string(),
        api_key_env: var.map(str::to_string),
        api_key_masked: plain.map(mask_key),
        has_api_key: plain.is_some(),
    }
}

/// Build the secret-free view of the whole file.
pub fn to_view(config: Option<&ProviderConfigFile>, path: &Path) -> ProviderConfigView {
    let providers = config
        .map(|c| c.providers.iter().map(provider_to_view).collect())
        .unwrap_or_default();
    ProviderConfigView {
        path: path.display().to_string(),
        exists: config.is_some(),
        default_provider: config.and_then(|c| c.default_provider_name().map(str::to_string)),
        providers,
    }
}

/// How the UI reports a key field on save.
///
/// `Keep` is the important one: it means "the user did not touch the
/// key", so the stored value is carried over verbatim. The mask is
/// never sent as a value, which makes "saving destroys the key"
/// impossible by construction.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum ApiKeyInput {
    /// Leave whatever is stored untouched.
    Keep,
    /// Store this plaintext key.
    Plain { value: String },
    /// Store an env-var reference (`value` is the variable name).
    Env { variable: String },
    /// Remove the credential entirely.
    None,
}

impl Default for ApiKeyInput {
    fn default() -> Self {
        ApiKeyInput::Keep
    }
}

/// Redacted `Debug`: only the mode (and, for env mode, the variable
/// *name*) is ever printed.
impl fmt::Debug for ApiKeyInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ApiKeyInput::Keep => f.write_str("ApiKeyInput::Keep"),
            ApiKeyInput::Plain { .. } => f.write_str("ApiKeyInput::Plain { value: <redacted> }"),
            ApiKeyInput::Env { variable } => write!(f, "ApiKeyInput::Env {{ variable: {:?} }}", variable),
            ApiKeyInput::None => f.write_str("ApiKeyInput::None"),
        }
    }
}

/// One provider as submitted by the UI.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct ProviderDraft {
    pub name: String,
    pub base_url: String,
    #[serde(default)]
    pub default_model: Option<String>,
    #[serde(default)]
    pub models: Vec<String>,
    #[serde(default)]
    pub api_key: ApiKeyInput,
}

/// Redacted `Debug` (see [`ApiKeyInput`]).
impl fmt::Debug for ProviderDraft {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ProviderDraft")
            .field("name", &self.name)
            .field("base_url", &self.base_url)
            .field("default_model", &self.default_model)
            .field("models", &self.models)
            .field("api_key", &self.api_key)
            .finish()
    }
}

/// Merge drafts over the existing file.
///
/// `ApiKeyInput::Keep` copies `api_key`/`api_key_env` from the
/// previously stored provider with the same name (both `None` for a
/// provider that did not exist before).
pub fn apply_drafts(
    existing: Option<&ProviderConfigFile>,
    default_provider: Option<String>,
    drafts: &[ProviderDraft],
) -> ProviderConfigFile {
    let providers = drafts
        .iter()
        .map(|draft| {
            let name = draft.name.trim().to_string();
            let previous = existing.and_then(|c| c.provider(&name));
            let (api_key, api_key_env) = match &draft.api_key {
                ApiKeyInput::Keep => (
                    previous.and_then(|p| p.trimmed_api_key().map(str::to_string)),
                    previous.and_then(|p| p.trimmed_api_key_env().map(str::to_string)),
                ),
                ApiKeyInput::Plain { value } => (non_empty(Some(value.as_str())), None),
                ApiKeyInput::Env { variable } => (None, non_empty(Some(variable.as_str()))),
                ApiKeyInput::None => (None, None),
            };
            ProviderConfig {
                name,
                base_url: draft.base_url.trim().to_string(),
                api_key,
                api_key_env,
                default_model: non_empty(draft.default_model.as_deref()),
                models: draft
                    .models
                    .iter()
                    .map(|m| m.trim().to_string())
                    .filter(|m| !m.is_empty())
                    .collect(),
            }
        })
        .collect();

    ProviderConfigFile {
        default_provider: non_empty(default_provider.as_deref()),
        providers,
    }
}

// ---------------------------------------------------------------------------
// "Test connection" probe
// ---------------------------------------------------------------------------

/// Outcome of `GET {base_url}/models`.
///
/// The four variants are the four distinguishable user-facing results:
/// reachable + authorized, authorization rejected, endpoint missing,
/// not reachable. A 404 is explicitly **not** a configuration error —
/// some OpenAI-compatible servers simply do not implement `/models`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "result", rename_all = "snake_case")]
pub enum ConnectionProbe {
    Success { model_count: Option<usize> },
    AuthFailed { status: u16 },
    EndpointUnavailable { status: u16 },
    NetworkError { message: String },
}

/// Count models in an OpenAI-style `/models` body (`{"data":[…]}`),
/// falling back to `{"models":[…]}`.
fn count_models(body: &str) -> Option<usize> {
    let value: serde_json::Value = serde_json::from_str(body).ok()?;
    for key in ["data", "models"] {
        if let Some(arr) = value.get(key).and_then(|v| v.as_array()) {
            return Some(arr.len());
        }
    }
    None
}

/// Pure classification of a `/models` response — the unit under test
/// for AC-010.
pub fn classify_models_probe(status: u16, body: &str) -> ConnectionProbe {
    if (200..300).contains(&status) {
        ConnectionProbe::Success {
            model_count: count_models(body),
        }
    } else if status == 401 || status == 403 {
        ConnectionProbe::AuthFailed { status }
    } else {
        // 404/405/501 (`/models` not implemented) and any other
        // non-success status: the endpoint cannot be verified this way.
        ConnectionProbe::EndpointUnavailable { status }
    }
}

/// Probe `GET {base_url}/models`. Uses no completion tokens and never
/// logs or echoes the key.
pub async fn probe_connection(
    base_url: &str,
    api_key: Option<&str>,
    timeout: Duration,
) -> ConnectionProbe {
    let url = format!("{}/models", base_url.trim().trim_end_matches('/'));
    let client = match reqwest::Client::builder().timeout(timeout).build() {
        Ok(client) => client,
        Err(e) => {
            return ConnectionProbe::NetworkError {
                message: e.to_string(),
            }
        }
    };

    let mut request = client.get(&url);
    if let Some(key) = api_key {
        // SAFETY: never logged; header only.
        request = request.header("Authorization", format!("Bearer {}", key));
    }

    match request.send().await {
        Ok(response) => {
            let status = response.status().as_u16();
            let body = response.text().await.unwrap_or_default();
            classify_models_probe(status, &body)
        }
        Err(e) => ConnectionProbe::NetworkError {
            message: e.to_string(),
        },
    }
}
