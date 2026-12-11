//! Tests for `provider_config` — the persistent provider config.
//!
//! Coverage map (REQ-003 acceptance):
//! - AC-001 / AC-006: no config file → built-in defaults, nothing written.
//! - AC-002: `explicit > config > env > default` precedence.
//! - AC-003: the five api-key cases, including the both-modes conflict.
//! - AC-004: multi-provider / multi-model modelling + validation.
//! - AC-005: broken files fail loudly (path + line), file untouched.
//! - AC-007: atomic save; a failing validation writes nothing.
//! - AC-009: keys are masked in views and preserved by a `Keep` draft.
//! - AC-010: `/models` probe classification (4 outcomes).
//! - AC-012: sentinel key never appears in errors, views or `Debug`.
//!
//! No test mutates the process environment — env lookups are injected
//! through [`MapEnv`], so parallel runs stay deterministic.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use context_tools::provider_config::{
    apply_drafts, classify_models_probe, load_config, mask_key, probe_connection,
    resolve_api_key, resolve_endpoint, resolve_model, save_config, to_view, ApiKeyInput,
    ConfigError, ConnectionProbe, EndpointOverrides, MapEnv, ProviderConfig, ProviderConfigFile,
    ProviderDraft, DEFAULT_BASE_URL, ENV_API_KEY, ENV_BASE_URL, ENV_MODEL,
};

/// A key value that must never show up outside the config file.
const SENTINEL: &str = "sk-LEAKCANARY-12345";

/// A unique scratch directory that deletes itself on drop, so the test
/// suite never leaves fixtures in `%TEMP%`.
struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let n = COUNTER.fetch_add(1, Ordering::SeqCst);
        let dir =
            std::env::temp_dir().join(format!("ct-cfg-{}-{}-{}", std::process::id(), n, tag));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        TempDir(dir)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }

    fn config_path(&self) -> PathBuf {
        self.0.join("config.toml")
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn write_file(path: &std::path::Path, text: &str) {
    std::fs::write(path, text).expect("write fixture");
}

fn no_overrides() -> EndpointOverrides<'static> {
    EndpointOverrides::default()
}

/// One provider named `a` pointing at `http://cfg-a/v1`, with a key
/// and a model list.
const CFG_A: &str = r#"
default_provider = "a"

[[providers]]
name          = "a"
base_url      = "http://cfg-a/v1"
api_key       = "sk-cfg-a"
default_model = "cfg-a-large"
models        = ["cfg-a-large", "cfg-a-small"]
"#;

/// Three providers, two models each, no `default_provider`.
const CFG_THREE: &str = r#"
[[providers]]
name     = "alpha"
base_url = "http://alpha/v1"
models   = ["alpha-1", "alpha-2"]

[[providers]]
name          = "beta"
base_url      = "http://beta/v1"
default_model = "beta-2"
models        = ["beta-1", "beta-2"]

[[providers]]
name     = "gamma"
base_url = "http://gamma/v1"
api_key  = "sk-gamma-plain"
"#;

// ---------------------------------------------------------------------------
// AC-001 / AC-006 — file missing is a no-op
// ---------------------------------------------------------------------------

#[test]
fn missing_file_is_silent_and_does_not_create_anything() {
    let dir = TempDir::new("missing");
    let path = dir.config_path();

    let loaded = load_config(&path).expect("missing file is not an error");
    assert!(loaded.is_none(), "missing file must resolve to None");
    assert!(!path.exists(), "load must not create the config file");

    let env = MapEnv::empty();
    let resolved =
        resolve_endpoint(loaded.as_ref(), Some(&path), &no_overrides(), &env).expect("resolve");

    assert_eq!(resolved.base_url, DEFAULT_BASE_URL);
    assert_eq!(resolved.api_key, None);
    assert_eq!(resolved.model, None, "model falls back to the design YAML");
    assert_eq!(resolved.provider, None);
    assert!(!path.exists(), "resolve must not create the config file");

    // Nothing, not even an empty file, appeared in the directory.
    let entries: Vec<_> = std::fs::read_dir(dir.path())
        .expect("read dir")
        .map(|e| e.expect("entry").file_name())
        .collect();
    assert!(entries.is_empty(), "unexpected files: {:?}", entries);
}

#[test]
fn config_file_drives_every_field() {
    let dir = TempDir::new("loaded");
    let path = dir.config_path();
    write_file(&path, CFG_A);

    let loaded = load_config(&path).expect("load").expect("present");
    let resolved =
        resolve_endpoint(Some(&loaded), Some(&path), &no_overrides(), &MapEnv::empty())
            .expect("resolve");

    assert_eq!(resolved.base_url, "http://cfg-a/v1");
    assert_eq!(resolved.api_key.as_deref(), Some("sk-cfg-a"));
    assert_eq!(resolved.model.as_deref(), Some("cfg-a-large"));
    assert_eq!(resolved.provider.as_deref(), Some("a"));

    // Loading is explicit: the resolution knows which file it used,
    // and the view reports existence.
    assert_eq!(resolved.config_path.as_deref(), Some(path.as_path()));
    let view = to_view(Some(&loaded), &path);
    assert!(view.exists);
    assert_eq!(view.path, path.display().to_string());
    let missing_view = to_view(None, &path);
    assert!(!missing_view.exists);
    assert!(missing_view.providers.is_empty());
}

// ---------------------------------------------------------------------------
// AC-002 — priority: explicit > config > env > default
// ---------------------------------------------------------------------------

#[test]
fn precedence_explicit_beats_config_beats_env_beats_default() {
    let dir = TempDir::new("priority");
    let path = dir.config_path();
    write_file(&path, CFG_A);
    let loaded = load_config(&path).expect("load");

    let env = MapEnv::new([(ENV_BASE_URL, "http://env/v1")]);

    // 1. explicit flag wins over both config and env.
    let explicit = EndpointOverrides {
        base_url: Some("http://cli/v1"),
        ..Default::default()
    };
    let resolved =
        resolve_endpoint(loaded.as_ref(), Some(&path), &explicit, &env).expect("resolve cli");
    assert_eq!(resolved.base_url, "http://cli/v1");

    // 2. config file wins over env (deliberate: the file is the user's
    //    written intent, env is often global/temporary).
    let resolved = resolve_endpoint(loaded.as_ref(), Some(&path), &no_overrides(), &env)
        .expect("resolve cfg");
    assert_eq!(resolved.base_url, "http://cfg-a/v1");

    // 3. no config → env.
    let resolved = resolve_endpoint(None, Some(&path), &no_overrides(), &env).expect("resolve env");
    assert_eq!(resolved.base_url, "http://env/v1");

    // 4. nothing at all → built-in default.
    let resolved =
        resolve_endpoint(None, Some(&path), &no_overrides(), &MapEnv::empty()).expect("resolve def");
    assert_eq!(resolved.base_url, DEFAULT_BASE_URL);
}

#[test]
fn api_key_and_model_follow_the_same_chain() {
    let dir = TempDir::new("chain");
    let path = dir.config_path();
    write_file(&path, CFG_A);
    let loaded = load_config(&path).expect("load");

    let env = MapEnv::new([(ENV_API_KEY, "sk-env"), (ENV_MODEL, "env-model")]);

    // config key beats env; config model beats env model.
    let resolved = resolve_endpoint(loaded.as_ref(), Some(&path), &no_overrides(), &env)
        .expect("resolve cfg");
    assert_eq!(resolved.api_key.as_deref(), Some("sk-cfg-a"));
    assert_eq!(resolved.model.as_deref(), Some("cfg-a-large"));

    // explicit wins.
    let explicit = EndpointOverrides {
        api_key: Some("sk-cli"),
        model: Some("cli-model"),
        ..Default::default()
    };
    let resolved =
        resolve_endpoint(loaded.as_ref(), Some(&path), &explicit, &env).expect("resolve cli");
    assert_eq!(resolved.api_key.as_deref(), Some("sk-cli"));
    assert_eq!(resolved.model.as_deref(), Some("cli-model"));

    // no config at all → env supplies both.
    let resolved = resolve_endpoint(None, Some(&path), &no_overrides(), &env).expect("resolve env");
    assert_eq!(resolved.api_key.as_deref(), Some("sk-env"));
    assert_eq!(resolved.model.as_deref(), Some("env-model"));
}

// ---------------------------------------------------------------------------
// AC-003 — api key cases
// ---------------------------------------------------------------------------

fn provider_with(api_key: Option<&str>, api_key_env: Option<&str>) -> ProviderConfig {
    ProviderConfig {
        name: "p".to_string(),
        base_url: "http://p/v1".to_string(),
        api_key: api_key.map(str::to_string),
        api_key_env: api_key_env.map(str::to_string),
        default_model: None,
        models: vec![],
    }
}

#[test]
fn api_key_plaintext_is_used() {
    let env = MapEnv::new([("TEST_CT_KEY", "sk-from-env")]);
    let key = resolve_api_key(&provider_with(Some("sk-plain"), None), &env).expect("ok");
    assert_eq!(key.as_deref(), Some("sk-plain"));
}

#[test]
fn api_key_env_reference_is_resolved() {
    let env = MapEnv::new([("TEST_CT_KEY", "sk-from-env")]);
    let key = resolve_api_key(&provider_with(None, Some("TEST_CT_KEY")), &env).expect("ok");
    assert_eq!(key.as_deref(), Some("sk-from-env"));
}

#[test]
fn no_key_at_all_is_legal() {
    let key = resolve_api_key(&provider_with(None, None), &MapEnv::empty()).expect("ok");
    assert_eq!(key, None);
}

#[test]
fn setting_both_key_modes_is_an_error() {
    let provider = provider_with(Some(SENTINEL), Some("SOME_VAR"));
    let err = resolve_api_key(&provider, &MapEnv::empty()).expect_err("must be rejected");
    let text = err.to_string();
    assert!(text.contains("api_key"), "message: {text}");
    assert!(text.contains("api_key_env"), "message: {text}");
    assert!(text.contains("provider"), "message: {text}");
    assert!(!text.contains(SENTINEL), "key value leaked: {text}");
}

#[test]
fn missing_env_variable_is_an_error_naming_provider_and_variable() {
    let provider = ProviderConfig {
        name: "deepseek".to_string(),
        ..provider_with(Some(&format!("{}-other", SENTINEL)), None)
    };
    // Both plain + env would trigger the conflict rule; build the
    // env-only case explicitly.
    let provider = ProviderConfig {
        api_key: None,
        api_key_env: Some("MISSING_VAR".to_string()),
        ..provider
    };

    let err = resolve_api_key(&provider, &MapEnv::empty()).expect_err("must be rejected");
    let text = err.to_string();
    assert!(text.contains("deepseek"), "message: {text}");
    assert!(text.contains("MISSING_VAR"), "message: {text}");
    assert!(!text.contains(SENTINEL), "key value leaked: {text}");

    // An empty variable counts as "not set".
    let empty = MapEnv::new([("MISSING_VAR", "   ")]);
    assert!(resolve_api_key(&provider, &empty).is_err());
}

// ---------------------------------------------------------------------------
// AC-004 — multi-provider / multi-model modelling
// ---------------------------------------------------------------------------

#[test]
fn three_providers_keep_file_order_and_fields() {
    let dir = TempDir::new("three");
    let path = dir.config_path();
    write_file(&path, CFG_THREE);

    let cfg = load_config(&path).expect("load").expect("present");
    let names: Vec<&str> = cfg.providers.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(names, ["alpha", "beta", "gamma"], "order must be preserved");

    assert_eq!(cfg.providers[0].base_url, "http://alpha/v1");
    assert_eq!(cfg.providers[0].models, ["alpha-1", "alpha-2"]);
    assert_eq!(cfg.providers[1].default_model.as_deref(), Some("beta-2"));
    assert_eq!(cfg.providers[2].api_key.as_deref(), Some("sk-gamma-plain"));

    // No `default_provider` → the first entry is selected.
    let resolved = resolve_endpoint(Some(&cfg), Some(&path), &no_overrides(), &MapEnv::empty())
        .expect("resolve");
    assert_eq!(resolved.provider.as_deref(), Some("alpha"));

    // Selecting explicitly works, and `--provider` wins over the file
    // default.
    let explicit = EndpointOverrides {
        provider: Some("beta"),
        ..Default::default()
    };
    let resolved = resolve_endpoint(Some(&cfg), Some(&path), &explicit, &MapEnv::empty())
        .expect("resolve beta");
    assert_eq!(resolved.base_url, "http://beta/v1");
    assert_eq!(resolved.model.as_deref(), Some("beta-2"));
}

#[test]
fn duplicate_provider_names_are_rejected() {
    let dir = TempDir::new("dup");
    let path = dir.config_path();
    write_file(
        &path,
        r#"
[[providers]]
name     = "same"
base_url = "http://one/v1"

[[providers]]
name     = "same"
base_url = "http://two/v1"
"#,
    );

    let err = load_config(&path).expect_err("duplicate names must fail");
    let text = err.to_string();
    assert!(text.contains("same"), "message: {text}");
    assert!(text.contains("duplicate") || text.contains("unique"), "message: {text}");
    assert!(text.contains(&path.display().to_string()), "path missing: {text}");
}

#[test]
fn dangling_default_provider_is_rejected() {
    let dir = TempDir::new("dangling");
    let path = dir.config_path();
    write_file(
        &path,
        r#"
default_provider = "nope"

[[providers]]
name     = "only"
base_url = "http://only/v1"
"#,
    );

    let err = load_config(&path).expect_err("dangling default_provider must fail");
    let text = err.to_string();
    assert!(text.contains("nope"), "message: {text}");
    assert!(text.contains("only"), "message should list configured providers: {text}");
}

#[test]
fn unknown_requested_provider_is_rejected() {
    let dir = TempDir::new("unknown");
    let path = dir.config_path();
    write_file(&path, CFG_THREE);
    let cfg = load_config(&path).expect("load").expect("present");

    let explicit = EndpointOverrides {
        provider: Some("missing"),
        ..Default::default()
    };
    let err = resolve_endpoint(Some(&cfg), Some(&path), &explicit, &MapEnv::empty())
        .expect_err("unknown provider must fail");
    assert!(err.to_string().contains("missing"));

    // Requesting a provider with no config at all also fails instead
    // of silently using defaults.
    let err = resolve_endpoint(None, Some(&path), &explicit, &MapEnv::empty())
        .expect_err("provider without config must fail");
    assert!(err.to_string().contains("missing"));
}

#[test]
fn model_falls_back_through_provider_then_env_then_design() {
    let dir = TempDir::new("model");
    let path = dir.config_path();
    write_file(&path, CFG_THREE);
    let cfg = load_config(&path).expect("load").expect("present");

    // `gamma` has neither `default_model` nor `models` → no config
    // model; without CT_MODEL the caller falls back to `model:` in the
    // design YAML (represented here as `None`).
    let explicit = EndpointOverrides {
        provider: Some("gamma"),
        ..Default::default()
    };
    let model = resolve_model(Some(&cfg), Some(&path), explicit.provider, None, &MapEnv::empty())
        .expect("resolve model");
    assert_eq!(model, None, "design YAML is the final fallback");

    // With CT_MODEL set, env beats the design YAML.
    let env = MapEnv::new([(ENV_MODEL, "env-model")]);
    let model = resolve_model(Some(&cfg), Some(&path), explicit.provider, None, &env)
        .expect("resolve model");
    assert_eq!(model.as_deref(), Some("env-model"));

    // `alpha` has models → models[0].
    let model = resolve_model(Some(&cfg), Some(&path), Some("alpha"), None, &MapEnv::empty())
        .expect("resolve model");
    assert_eq!(model.as_deref(), Some("alpha-1"));

    // Explicit model outranks everything.
    let model = resolve_model(Some(&cfg), Some(&path), Some("alpha"), Some("cli"), &env)
        .expect("resolve model");
    assert_eq!(model.as_deref(), Some("cli"));
}

// ---------------------------------------------------------------------------
// AC-005 — broken configs fail loudly
// ---------------------------------------------------------------------------

fn assert_broken(text: &str, tag: &str, expect_line: bool) {
    let dir = TempDir::new(tag);
    let path = dir.config_path();
    write_file(&path, text);
    let before = std::fs::read(&path).expect("read before");

    let err = load_config(&path).expect_err("broken config must fail");
    let message = err.to_string();
    assert!(
        message.contains(&path.display().to_string()),
        "error must name the file: {message}"
    );
    if expect_line {
        assert!(
            message.contains(&format!("{}:", path.display())),
            "syntax error must carry a line number: {message}"
        );
    }

    let after = std::fs::read(&path).expect("read after");
    assert_eq!(before, after, "load must never rewrite the user's file");
    assert!(matches!(err, ConfigError::Parse { .. } | ConfigError::Invalid { .. }));
}

#[test]
fn broken_syntax_reports_path_and_line() {
    // Missing the closing `]`.
    assert_broken(
        "default_provider = \"a\"\n\n[[providers]]\nname = \"a\"\nbase_url = \"http://a/v1\"\nmodels = [\"m1\"\n",
        "syntax",
        true,
    );
}

#[test]
fn missing_required_field_is_reported() {
    // `name` is required.
    assert_broken(
        "[[providers]]\nbase_url = \"http://a/v1\"\n",
        "missing-field",
        true,
    );
}

#[test]
fn wrong_field_type_is_reported() {
    // `base_url` must be a string.
    assert_broken(
        "[[providers]]\nname = \"a\"\nbase_url = 123\n",
        "wrong-type",
        true,
    );
}

#[test]
fn empty_base_url_is_rejected() {
    let dir = TempDir::new("empty-url");
    let path = dir.config_path();
    write_file(&path, "[[providers]]\nname = \"a\"\nbase_url = \"\"\n");
    let err = load_config(&path).expect_err("empty base_url must fail");
    assert!(err.to_string().contains("base_url"), "message: {err}");
}

// ---------------------------------------------------------------------------
// AC-007 — atomic save
// ---------------------------------------------------------------------------

fn sample_config() -> ProviderConfigFile {
    ProviderConfigFile {
        default_provider: Some("one".to_string()),
        providers: vec![
            ProviderConfig {
                name: "one".to_string(),
                base_url: "http://one/v1".to_string(),
                api_key: Some("sk-one".to_string()),
                api_key_env: None,
                default_model: Some("one-1".to_string()),
                models: vec!["one-1".to_string(), "one-2".to_string()],
            },
            ProviderConfig {
                name: "two".to_string(),
                base_url: "http://two/v1".to_string(),
                api_key: None,
                api_key_env: Some("TWO_KEY".to_string()),
                default_model: None,
                models: vec![],
            },
        ],
    }
}

#[test]
fn save_round_trips_and_leaves_no_temp_file() {
    let dir = TempDir::new("save-ok");
    let path = dir.config_path();
    let cfg = sample_config();

    save_config(&path, &cfg).expect("save");
    let reloaded = load_config(&path).expect("load").expect("present");
    assert_eq!(reloaded, cfg, "save → load must round-trip");

    let files: Vec<String> = std::fs::read_dir(dir.path())
        .expect("read dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(files, vec!["config.toml".to_string()], "temp file left behind: {files:?}");
}

#[test]
fn failed_validation_writes_nothing() {
    let dir = TempDir::new("save-fail");
    let path = dir.config_path();
    save_config(&path, &sample_config()).expect("initial save");

    let bytes_before = std::fs::read(&path).expect("read");
    let mtime_before = std::fs::metadata(&path).expect("meta").modified().expect("mtime");

    // Duplicate names must be rejected before any write happens.
    let mut broken = sample_config();
    broken.providers[1].name = "one".to_string();

    let err = save_config(&path, &broken).expect_err("duplicate names must be rejected");
    assert!(err.to_string().contains("duplicate"));

    let bytes_after = std::fs::read(&path).expect("read");
    let mtime_after = std::fs::metadata(&path).expect("meta").modified().expect("mtime");
    assert_eq!(bytes_before, bytes_after, "file content must be untouched");
    assert_eq!(mtime_before, mtime_after, "file mtime must be untouched");

    let files: Vec<String> = std::fs::read_dir(dir.path())
        .expect("read dir")
        .map(|e| e.expect("entry").file_name().to_string_lossy().to_string())
        .collect();
    assert_eq!(files, vec!["config.toml".to_string()], "temp file left behind: {files:?}");
}

#[test]
fn saving_both_key_modes_for_one_provider_is_rejected() {
    let dir = TempDir::new("save-conflict");
    let path = dir.config_path();
    let mut cfg = sample_config();
    cfg.providers[0].api_key_env = Some("ONE_KEY".to_string());
    let err = save_config(&path, &cfg).expect_err("conflicting key modes must be rejected");
    assert!(err.to_string().contains("api_key_env"), "message: {err}");
    assert!(!path.exists(), "nothing may be written");
}

// ---------------------------------------------------------------------------
// AC-009 — masking + `Keep` preserves the stored key
// ---------------------------------------------------------------------------

#[test]
fn view_masks_the_key_and_never_returns_it() {
    let dir = TempDir::new("mask");
    let path = dir.config_path();
    let cfg = ProviderConfigFile {
        default_provider: None,
        providers: vec![ProviderConfig {
            name: "saved".to_string(),
            base_url: "http://saved/v1".to_string(),
            api_key: Some(SENTINEL.to_string()),
            api_key_env: None,
            default_model: None,
            models: vec![],
        }],
    };

    let view = to_view(Some(&cfg), &path);
    let provider = &view.providers[0];
    assert_eq!(provider.key_mode, "plain");
    assert!(provider.has_api_key);
    let masked = provider.api_key_masked.clone().expect("mask present");
    assert!(!masked.contains(SENTINEL), "view leaked the key: {masked}");
    assert_eq!(masked, mask_key(SENTINEL));
    assert!(masked.ends_with("2345"), "mask keeps a short tail: {masked}");

    // The whole view, serialized, must not contain the key either.
    let json = serde_json::to_string(&view).expect("serialize view");
    assert!(!json.contains(SENTINEL), "view JSON leaked the key: {json}");
}

#[test]
fn untouched_key_draft_keeps_the_stored_value() {
    let dir = TempDir::new("keep");
    let path = dir.config_path();
    let existing = ProviderConfigFile {
        default_provider: Some("saved".to_string()),
        providers: vec![ProviderConfig {
            name: "saved".to_string(),
            base_url: "http://saved/v1".to_string(),
            api_key: Some(SENTINEL.to_string()),
            api_key_env: None,
            default_model: None,
            models: vec![],
        }],
    };

    // The UI sends `Keep` when the user did not touch the key field —
    // no mask, no value.
    let drafts = vec![ProviderDraft {
        name: "saved".to_string(),
        base_url: "http://saved/v1/edited".to_string(),
        default_model: None,
        models: vec!["m1".to_string()],
        api_key: ApiKeyInput::Keep,
    }];
    let merged = apply_drafts(Some(&existing), Some("saved".to_string()), &drafts);

    assert_eq!(
        merged.providers[0].api_key.as_deref(),
        Some(SENTINEL),
        "an untouched key must survive a save verbatim"
    );
    assert_eq!(merged.providers[0].base_url, "http://saved/v1/edited");

    save_config(&path, &merged).expect("save");
    let reloaded = load_config(&path).expect("load").expect("present");
    assert_eq!(reloaded.providers[0].api_key.as_deref(), Some(SENTINEL));
}

#[test]
fn key_mode_switch_replaces_the_credential() {
    let existing = ProviderConfigFile {
        default_provider: None,
        providers: vec![ProviderConfig {
            name: "p".to_string(),
            base_url: "http://p/v1".to_string(),
            api_key: Some("sk-old".to_string()),
            api_key_env: None,
            default_model: None,
            models: vec![],
        }],
    };

    // Plain → env reference: the plaintext key must be dropped so the
    // two modes never coexist.
    let drafts = vec![ProviderDraft {
        name: "p".to_string(),
        base_url: "http://p/v1".to_string(),
        default_model: None,
        models: vec![],
        api_key: ApiKeyInput::Env {
            variable: "P_KEY".to_string(),
        },
    }];
    let merged = apply_drafts(Some(&existing), None, &drafts);
    assert_eq!(merged.providers[0].api_key, None);
    assert_eq!(merged.providers[0].api_key_env.as_deref(), Some("P_KEY"));

    // And back to a new plaintext key drops the env reference.
    let drafts = vec![ProviderDraft {
        name: "p".to_string(),
        base_url: "http://p/v1".to_string(),
        default_model: None,
        models: vec![],
        api_key: ApiKeyInput::Plain {
            value: "sk-new".to_string(),
        },
    }];
    let merged = apply_drafts(Some(&existing), None, &drafts);
    assert_eq!(merged.providers[0].api_key.as_deref(), Some("sk-new"));
    assert_eq!(merged.providers[0].api_key_env, None);
}

#[test]
fn new_provider_with_keep_has_no_credential() {
    let drafts = vec![ProviderDraft {
        name: "fresh".to_string(),
        base_url: "http://fresh/v1".to_string(),
        default_model: None,
        models: vec![],
        api_key: ApiKeyInput::Keep,
    }];
    let merged = apply_drafts(None, None, &drafts);
    assert_eq!(merged.providers[0].api_key, None);
    assert_eq!(merged.providers[0].api_key_env, None);
}

// ---------------------------------------------------------------------------
// AC-011 — one source of truth: the UI writes it, the CLI reads it
// ---------------------------------------------------------------------------

#[test]
fn ui_save_payload_is_readable_by_the_cli_resolver() {
    let dir = TempDir::new("shared");
    let path = dir.config_path();

    // What the Providers page submits (drafts + default provider).
    let drafts = vec![
        ProviderDraft {
            name: "ui-saved".to_string(),
            base_url: "http://ui-saved/v1".to_string(),
            default_model: Some("ui-model".to_string()),
            models: vec!["ui-model".to_string(), "ui-model-2".to_string()],
            api_key: ApiKeyInput::Plain {
                value: "sk-ui".to_string(),
            },
        },
        ProviderDraft {
            name: "ui-ollama".to_string(),
            base_url: "http://ui-ollama:11434/v1".to_string(),
            default_model: None,
            models: vec![],
            api_key: ApiKeyInput::None,
        },
    ];
    let merged = apply_drafts(None, Some("ui-saved".to_string()), &drafts);
    save_config(&path, &merged).expect("save");

    // What `ct run` / `ct trace` do: load the same file and resolve.
    let loaded = load_config(&path).expect("load").expect("present");
    let resolved = resolve_endpoint(
        Some(&loaded),
        Some(&path),
        &EndpointOverrides {
            provider: Some("ui-saved"),
            ..Default::default()
        },
        &MapEnv::empty(),
    )
    .expect("resolve");

    assert_eq!(resolved.provider.as_deref(), Some("ui-saved"));
    assert_eq!(resolved.base_url, "http://ui-saved/v1");
    assert_eq!(resolved.api_key.as_deref(), Some("sk-ui"));
    assert_eq!(resolved.model.as_deref(), Some("ui-model"));

    // The reverse direction: a hand-edited file is what the UI reads.
    let view = to_view(Some(&loaded), &path);
    assert_eq!(view.default_provider.as_deref(), Some("ui-saved"));
    assert_eq!(view.providers.len(), 2);
    assert_eq!(view.providers[1].name, "ui-ollama");
    assert_eq!(view.providers[1].key_mode, "none");
}

// ---------------------------------------------------------------------------
// AC-010 — /models probe classification
// ---------------------------------------------------------------------------

#[test]
fn probe_classifies_the_four_outcomes() {
    let ok = classify_models_probe(200, r#"{"object":"list","data":[{},{},{}]}"#);
    assert_eq!(ok, ConnectionProbe::Success { model_count: Some(3) });

    assert_eq!(
        classify_models_probe(401, "unauthorized"),
        ConnectionProbe::AuthFailed { status: 401 }
    );
    assert_eq!(
        classify_models_probe(403, "forbidden"),
        ConnectionProbe::AuthFailed { status: 403 }
    );

    // 404 is "cannot verify via /models", NOT a config error and NOT
    // an auth failure.
    assert_eq!(
        classify_models_probe(404, "not found"),
        ConnectionProbe::EndpointUnavailable { status: 404 }
    );
    assert_eq!(
        classify_models_probe(405, "method not allowed"),
        ConnectionProbe::EndpointUnavailable { status: 405 }
    );

    // A 200 without a recognizable body still counts as success.
    assert_eq!(
        classify_models_probe(200, "not json"),
        ConnectionProbe::Success { model_count: None }
    );
}

#[tokio::test]
async fn probe_reports_network_failure_for_a_closed_port() {
    // Port 1 on loopback: nothing listens there, so the connect fails
    // immediately. Nothing is sent, nothing leaks.
    let probe = probe_connection("http://127.0.0.1:1/v1", None, Duration::from_secs(2)).await;
    match probe {
        ConnectionProbe::NetworkError { message } => {
            assert!(!message.contains(SENTINEL));
        }
        other => panic!("expected a network error, got {other:?}"),
    }
}

/// Serve exactly one HTTP response on an ephemeral loopback port and
/// return the base URL. No extra test dependency — just tokio + a raw
/// socket.
async fn spawn_one_shot_server(status_line: &'static str, body: &'static str) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    tokio::spawn(async move {
        if let Ok((mut socket, _)) = listener.accept().await {
            use tokio::io::{AsyncReadExt, AsyncWriteExt};
            let mut buf = [0u8; 2048];
            // Read the request head (we only need it out of the way).
            let _ = socket.read(&mut buf).await;
            let response = format!(
                "{status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = socket.write_all(response.as_bytes()).await;
            let _ = socket.flush().await;
        }
    });
    format!("http://{}/v1", addr)
}

#[tokio::test]
async fn probe_against_a_live_endpoint_distinguishes_outcomes() {
    // 200 with a model list → success + count.
    let base = spawn_one_shot_server(
        "HTTP/1.1 200 OK",
        r#"{"object":"list","data":[{"id":"a"},{"id":"b"}]}"#,
    )
    .await;
    assert_eq!(
        probe_connection(&base, Some("sk-test-not-real"), Duration::from_secs(5)).await,
        ConnectionProbe::Success { model_count: Some(2) }
    );

    // 401 → auth failure (not a config error).
    let base = spawn_one_shot_server("HTTP/1.1 401 Unauthorized", r#"{"error":"bad key"}"#).await;
    assert_eq!(
        probe_connection(&base, Some("sk-test-not-real"), Duration::from_secs(5)).await,
        ConnectionProbe::AuthFailed { status: 401 }
    );

    // 404 → "cannot verify via /models", still not a config error.
    let base = spawn_one_shot_server("HTTP/1.1 404 Not Found", "not found").await;
    assert_eq!(
        probe_connection(&base, None, Duration::from_secs(5)).await,
        ConnectionProbe::EndpointUnavailable { status: 404 }
    );
}

// ---------------------------------------------------------------------------
// AC-012 — the sentinel never escapes
// ---------------------------------------------------------------------------

#[test]
fn sentinel_key_never_appears_in_errors_views_or_debug() {
    let dir = TempDir::new("leak");
    let path = dir.config_path();

    // 1. Missing env var while a sentinel plaintext key sits in the
    //    same file (different provider).
    write_file(
        &path,
        &format!(
            r#"
[[providers]]
name        = "plain"
base_url    = "http://plain/v1"
api_key     = "{SENTINEL}"

[[providers]]
name        = "envref"
base_url    = "http://envref/v1"
api_key_env = "DEFINITELY_NOT_SET_12345"
"#
        ),
    );
    let cfg = load_config(&path).expect("load").expect("present");

    let explicit = EndpointOverrides {
        provider: Some("envref"),
        ..Default::default()
    };
    let err = resolve_endpoint(Some(&cfg), Some(&path), &explicit, &MapEnv::empty())
        .expect_err("missing env var must fail");
    let text = err.to_string();
    assert!(!text.contains(SENTINEL), "error leaked the key: {text}");
    assert!(text.contains("DEFINITELY_NOT_SET_12345"));

    // 2. `Debug` of the parsed config and of the resolution.
    let debug_cfg = format!("{:?}", cfg);
    assert!(!debug_cfg.contains(SENTINEL), "Debug leaked the key: {debug_cfg}");
    let resolved = resolve_endpoint(
        Some(&cfg),
        Some(&path),
        &EndpointOverrides {
            provider: Some("plain"),
            ..Default::default()
        },
        &MapEnv::empty(),
    )
    .expect("resolve plain");
    let debug_resolved = format!("{:?}", resolved);
    assert!(
        !debug_resolved.contains(SENTINEL),
        "Debug leaked the key: {debug_resolved}"
    );

    // 3. Views (what the UI receives).
    let view_json = serde_json::to_string(&to_view(Some(&cfg), &path)).expect("view json");
    assert!(!view_json.contains(SENTINEL), "view leaked the key: {view_json}");

    // 4. A syntax error in a file that also contains the sentinel:
    //    the parse error must not echo the offending snippet.
    let broken = dir.path().join("broken.toml");
    write_file(
        &broken,
        &format!(
            "default_provider = \"plain\"\n\n[[providers]]\nname = \"plain\"\nbase_url = \"http://plain/v1\"\napi_key = \"{SENTINEL}\"\nmodels = [\"m1\"\n"
        ),
    );
    let err = load_config(&broken).expect_err("syntax error");
    let text = err.to_string();
    assert!(!text.contains(SENTINEL), "parse error leaked the key: {text}");
}

#[test]
fn mask_of_a_short_key_is_fully_hidden() {
    assert_eq!(mask_key("short"), "••••");
    assert_eq!(mask_key("12345678"), "••••");
    assert!(!mask_key(SENTINEL).contains(SENTINEL));
}
