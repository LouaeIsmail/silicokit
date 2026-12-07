use regex::Regex;
use serde_json::Value;
use std::sync::{OnceLock, RwLock};
use zeroize::Zeroizing;

/// Compiled secret-detection patterns covering common provider/HF keys,
/// bearer headers, and PEM private keys per `docs/threat-model.md`.
fn builtin_secret_patterns() -> &'static [(&'static str, Regex)] {
    static PATTERNS: OnceLock<Vec<(&'static str, Regex)>> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        vec![
            (
                "pem_private_key",
                Regex::new(
                    r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----[\s\S]*?-----END [A-Z0-9 ]*PRIVATE KEY-----",
                )
                .expect("valid pem regex"),
            ),
            (
                "huggingface_token",
                Regex::new(r"\bhf_[A-Za-z0-9]{16,}\b").expect("valid hf regex"),
            ),
            (
                "anthropic_api_key",
                Regex::new(r"\bsk-ant-[A-Za-z0-9_-]{16,}\b").expect("valid anthropic regex"),
            ),
            (
                "openai_api_key",
                Regex::new(r"\bsk-(?:proj-|live-|test-)?[A-Za-z0-9_-]{20,}\b")
                    .expect("valid openai regex"),
            ),
            (
                "google_api_key",
                Regex::new(r"\bAIza[0-9A-Za-z_-]{30,}\b").expect("valid google regex"),
            ),
            (
                "bearer_token",
                Regex::new(r"(?i)\b(Bearer\s+)[A-Za-z0-9._~+/-]{16,}=*").expect("valid bearer regex"),
            ),
            (
                "basic_auth_header",
                Regex::new(r"(?i)\b(Basic\s+)[A-Za-z0-9+/]{16,}={0,2}").expect("valid basic regex"),
            ),
        ]
    })
}

/// Thread-safe redactor that strips both exact registered active secrets and
/// built-in credential patterns from logs, stderr ring buffers, tool args,
/// and portable bundle text manifests.
#[derive(Default)]
pub struct Redactor {
    registered: RwLock<Vec<Zeroizing<String>>>,
}

/// Backwards-compatible alias for `Redactor`.
pub type SecretRedactor = Redactor;

impl Redactor {
    pub fn new(secrets: impl IntoIterator<Item = String>) -> Self {
        let redactor = Self::default();
        for secret in secrets {
            redactor.register_secret(&secret);
        }
        redactor
    }

    pub fn register_secret(&self, secret: &str) {
        if secret.len() < 4 {
            return;
        }
        if let Ok(mut list) = self.registered.write() {
            if !list.iter().any(|existing| existing.as_str() == secret) {
                list.push(Zeroizing::new(secret.to_string()));
                list.sort_by_key(|s| std::cmp::Reverse(s.len()));
            }
        }
    }

    pub fn unregister_secret(&self, secret: &str) {
        if let Ok(mut list) = self.registered.write() {
            list.retain(|existing| existing.as_str() != secret);
        }
    }

    /// Scrubs all registered secret literals and built-in token patterns.
    pub fn redact(&self, input: &str) -> String {
        let mut out = input.to_string();

        if let Ok(list) = self.registered.read() {
            for secret in list.iter() {
                if !secret.is_empty() && out.contains(secret.as_str()) {
                    out = out.replace(secret.as_str(), "[REDACTED]");
                }
            }
        }

        for (label, regex) in builtin_secret_patterns() {
            if *label == "bearer_token" || *label == "basic_auth_header" {
                out = regex.replace_all(&out, "${1}[REDACTED]").into_owned();
            } else {
                out = regex.replace_all(&out, "[REDACTED]").into_owned();
            }
        }

        out
    }

    /// Returns the name of the first matched secret rule or `"registered_secret"` if
    /// `input` appears to contain unredacted credentials. Used as an export gate.
    pub fn detect_secret(&self, input: &str) -> Option<&'static str> {
        if let Ok(list) = self.registered.read() {
            for secret in list.iter() {
                if !secret.is_empty() && input.contains(secret.as_str()) {
                    return Some("registered_secret");
                }
            }
        }
        for (label, regex) in builtin_secret_patterns() {
            if regex.is_match(input) {
                return Some(*label);
            }
        }
        None
    }

    pub fn contains_secret(&self, input: &str) -> bool {
        self.detect_secret(input).is_some()
    }

    /// Recursively redacts all string values in a JSON payload (e.g. tool call arguments).
    pub fn redact_json(&self, value: &Value) -> Value {
        match value {
            Value::String(s) => Value::String(self.redact(s)),
            Value::Array(items) => Value::Array(items.iter().map(|v| self.redact_json(v)).collect()),
            Value::Object(map) => {
                let mut next = serde_json::Map::with_capacity(map.len());
                for (k, v) in map {
                    let key_lower = k.to_lowercase();
                    if matches!(
                        key_lower.as_str(),
                        "api_key"
                            | "apikey"
                            | "token"
                            | "access_token"
                            | "hf_token"
                            | "password"
                            | "secret"
                            | "authorization"
                    ) {
                        next.insert(k.clone(), Value::String("[REDACTED]".to_string()));
                    } else {
                        next.insert(k.clone(), self.redact_json(v));
                    }
                }
                Value::Object(next)
            }
            other => other.clone(),
        }
    }
}
