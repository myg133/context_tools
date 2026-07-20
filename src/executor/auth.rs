//! Auth header resolution.
//!
//! Resolves the `auth:` field on a `ToolSpec` into concrete HTTP
//! headers, looking up secrets in environment variables by convention.
//!
//! Conventions:
//! - `auth: "none"`     → no Authorization header
//! - `auth: "api_key"`  → `Authorization: Bearer $TOOLNAME_API_KEY`
//! - `auth: "bearer"`   → `Authorization: Bearer $TOOLNAME_TOKEN`
//!
//! The env var name uppercases the tool name and replaces `-` with `_`:
//! tool `weather-api` → `WEATHER_API_KEY` / `WEATHER_TOKEN`.
//!
//! If a required env var is missing the resolver returns an error —
//! the executor surfaces it as an executor-level failure.

use anyhow::{Context, Result};

/// One resolved header, ready to be added to an HTTP request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthHeader {
    pub name: String,
    pub value: String,
}

impl AuthHeader {
    pub fn new(name: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            value: value.into(),
        }
    }
}

/// Resolver. Stateless; safe to share across threads.
#[derive(Debug, Default, Clone, Copy)]
pub struct AuthResolver;

impl AuthResolver {
    pub fn new() -> Self {
        Self
    }

    /// Resolve `auth_kind` for `tool_name` into an optional header.
    ///
    /// - `"none"` / `""` → `Ok(None)`
    /// - `"api_key"`     → `Ok(Some(Authorization: Bearer $TOOLNAME_API_KEY))`
    /// - `"bearer"`      → `Ok(Some(Authorization: Bearer $TOOLNAME_TOKEN))`
    /// - anything else   → `Err`
    pub fn resolve(&self, tool_name: &str, auth_kind: &str) -> Result<Option<AuthHeader>> {
        match auth_kind {
            "" | "none" => Ok(None),
            "api_key" => {
                let var = env_var_name(tool_name, "API_KEY");
                let value = std::env::var(&var)
                    .with_context(|| format!("env var {} not set (required for tool '{}')", var, tool_name))?;
                Ok(Some(AuthHeader::new("Authorization", format!("Bearer {}", value))))
            }
            "bearer" => {
                let var = env_var_name(tool_name, "TOKEN");
                let value = std::env::var(&var)
                    .with_context(|| format!("env var {} not set (required for tool '{}')", var, tool_name))?;
                Ok(Some(AuthHeader::new("Authorization", format!("Bearer {}", value))))
            }
            other => anyhow::bail!("unknown auth kind '{}' for tool '{}'", other, tool_name),
        }
    }
}

fn env_var_name(tool_name: &str, suffix: &str) -> String {
    format!("{}_{}", tool_name.to_uppercase().replace('-', "_"), suffix)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_var_name_uppercases_and_replaces_dashes() {
        // Mechanical: replace "-" with "_", uppercase, append suffix
        // verbatim. We do NOT dedupe overlapping segments —
        // `weather-api` + `API_KEY` yields `WEATHER_API_API_KEY`.
        // (Dedupe adds magic; users can pick a tool name without the
        // redundant `-api` if they want a cleaner env var.)
        assert_eq!(env_var_name("weather-api", "API_KEY"), "WEATHER_API_API_KEY");
        assert_eq!(env_var_name("search-web", "TOKEN"), "SEARCH_WEB_TOKEN");
        assert_eq!(env_var_name("calc", "API_KEY"), "CALC_API_KEY");
    }

    #[test]
    fn resolve_none_returns_ok_none() {
        let r = AuthResolver::new();
        assert!(r.resolve("weather-api", "none").unwrap().is_none());
        assert!(r.resolve("weather-api", "").unwrap().is_none());
    }

    #[test]
    fn resolve_unknown_kind_errors() {
        let r = AuthResolver::new();
        let err = r.resolve("weather-api", "magic").unwrap_err().to_string();
        assert!(err.contains("unknown auth kind 'magic'"));
    }

    #[test]
    fn resolve_api_key_missing_env_errors() {
        // Use a deliberately-unique tool name so we don't collide with
        // any real env var on the test machine.
        let r = AuthResolver::new();
        let err = r
            .resolve("ct_test_definitely_missing_tool", "api_key")
            .unwrap_err()
            .to_string();
        assert!(err.contains("CT_TEST_DEFINITELY_MISSING_TOOL_API_KEY"));
        assert!(err.contains("not set"));
    }

    #[test]
    fn resolve_api_key_with_env_var_succeeds() {
        // Set a temp env var and confirm it's read.
        std::env::set_var("CT_TEST_TOOL_API_KEY", "secret-xyz");
        let r = AuthResolver::new();
        let h = r.resolve("ct-test-tool", "api_key").unwrap().unwrap();
        assert_eq!(h.name, "Authorization");
        assert_eq!(h.value, "Bearer secret-xyz");
        std::env::remove_var("CT_TEST_TOOL_API_KEY");
    }
}