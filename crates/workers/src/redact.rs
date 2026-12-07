use regex::Regex;
use std::collections::VecDeque;
use std::sync::{Arc, OnceLock, RwLock};

pub const DEFAULT_STDERR_MAX_LINES: usize = 10_000;
pub const DEFAULT_STDERR_MAX_LINE_BYTES: usize = 4_096;
pub const DEFAULT_STDERR_EXCERPT_MAX_BYTES: usize = 16_384;

fn builtin_secret_patterns() -> &'static [Regex] {
    static PATTERNS: OnceLock<Vec<Regex>> = OnceLock::new();
    PATTERNS.get_or_init(|| {
        [
            // PEM private key blocks
            r"(?s)-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----.*?-----END [A-Z0-9 ]*PRIVATE KEY-----",
            // Hugging Face tokens
            r"\bhf_[A-Za-z0-9]{10,}\b",
            // Anthropic API keys
            r"\bsk-ant-[A-Za-z0-9\-_]{10,}\b",
            // OpenAI project/service/classic keys
            r"\bsk-(?:proj-|svcacct-)?[A-Za-z0-9\-_]{16,}\b",
            // Google API keys
            r"\bAIza[0-9A-Za-z\-_]{20,}\b",
            // GitHub tokens
            r"\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{20,}\b",
            r"\bgithub_pat_[A-Za-z0-9_]{20,}\b",
            // Bearer headers
            r"(?i)(Bearer\s+)[A-Za-z0-9\-._~+/]+=*",
            // x-api-key or api_key assignments
            r"(?i)((?:x-api-key|api[_-]?key|authorization|token|password|secret)\s*[:=]\s*)([^\s,;'\x22\}\]]{6,})",
        ]
        .into_iter()
        .map(|p| Regex::new(p).expect("valid builtin secret regex"))
        .collect()
    })
}

/// Deterministic secret scrubber combining exact registered secret substrings
/// (delegating to `silicokit_security::SecretRedactor`) and regex patterns for
/// common API keys, Hugging Face tokens, Bearer headers, and PEM blocks.
#[derive(Clone, Default)]
pub struct SecretScrubber {
    registered: Arc<RwLock<Vec<String>>>,
}

impl SecretScrubber {
    pub fn new(secrets: impl IntoIterator<Item = String>) -> Self {
        let mut list: Vec<String> = secrets.into_iter().filter(|s| s.len() >= 4).collect();
        list.sort_by_key(|s| std::cmp::Reverse(s.len()));
        Self {
            registered: Arc::new(RwLock::new(list)),
        }
    }

    pub fn register_secret(&self, secret: impl Into<String>) {
        let secret = secret.into();
        if secret.len() < 4 {
            return;
        }
        if let Ok(mut guard) = self.registered.write() {
            if !guard.iter().any(|s| s == &secret) {
                guard.push(secret);
                guard.sort_by_key(|s| std::cmp::Reverse(s.len()));
            }
        }
    }

    pub fn redact(&self, input: &str) -> String {
        let mut out = if let Ok(guard) = self.registered.read() {
            let redactor = silicokit_security::SecretRedactor::new(guard.iter().cloned());
            redactor.redact(input)
        } else {
            input.to_string()
        };

        let patterns = builtin_secret_patterns();
        for (idx, re) in patterns.iter().enumerate() {
            out = match idx {
                7 | 8 => re.replace_all(&out, "${1}[REDACTED]").into_owned(),
                _ => re.replace_all(&out, "[REDACTED]").into_owned(),
            };
        }
        out
    }

    pub fn redact_json(&self, value: &serde_json::Value) -> serde_json::Value {
        match value {
            serde_json::Value::String(s) => serde_json::Value::String(self.redact(s)),
            serde_json::Value::Array(arr) => {
                serde_json::Value::Array(arr.iter().map(|v| self.redact_json(v)).collect())
            }
            serde_json::Value::Object(map) => {
                let mut out = serde_json::Map::with_capacity(map.len());
                for (k, v) in map {
                    let lower = k.to_ascii_lowercase();
                    if lower.contains("secret")
                        || lower.contains("token")
                        || lower.contains("password")
                        || lower.contains("api_key")
                        || lower.contains("apikey")
                        || lower == "authorization"
                        || lower == "x-api-key"
                    {
                        out.insert(k.clone(), serde_json::Value::String("[REDACTED]".into()));
                    } else {
                        out.insert(k.clone(), self.redact_json(v));
                    }
                }
                serde_json::Value::Object(out)
            }
            other => other.clone(),
        }
    }

    /// Returns true if input contains any pattern or registered secret that would be redacted.
    pub fn contains_secret(&self, input: &str) -> bool {
        self.redact(input) != input
    }
}

/// Bounded ring buffer for worker stderr/log lines with per-line length truncation
/// and deterministic secret redaction.
#[derive(Clone)]
pub struct StderrRingBuffer {
    inner: Arc<RwLock<VecDeque<String>>>,
    max_lines: usize,
    max_line_bytes: usize,
    scrubber: SecretScrubber,
}

impl StderrRingBuffer {
    pub fn new(max_lines: usize, max_line_bytes: usize, scrubber: SecretScrubber) -> Self {
        Self {
            inner: Arc::new(RwLock::new(VecDeque::with_capacity(max_lines.min(1024)))),
            max_lines: max_lines.max(1),
            max_line_bytes: max_line_bytes.max(64),
            scrubber,
        }
    }

    pub fn with_defaults(scrubber: SecretScrubber) -> Self {
        Self::new(
            DEFAULT_STDERR_MAX_LINES,
            DEFAULT_STDERR_MAX_LINE_BYTES,
            scrubber,
        )
    }

    pub fn push_line(&self, raw: &str) {
        let trimmed = raw.trim_end_matches(['\r', '\n']);
        let redacted = self.scrubber.redact(trimmed);
        let bounded = truncate_utf8(&redacted, self.max_line_bytes);
        if let Ok(mut guard) = self.inner.write() {
            if guard.len() >= self.max_lines {
                guard.pop_front();
            }
            guard.push_back(bounded);
        }
    }

    pub fn lines(&self) -> Vec<String> {
        self.inner
            .read()
            .map(|g| g.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn len(&self) -> usize {
        self.inner.read().map(|g| g.len()).unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Returns the tail of stderr redacted and bounded to at most `max_bytes`.
    pub fn excerpt(&self, max_bytes: usize) -> String {
        let cap = max_bytes.min(DEFAULT_STDERR_EXCERPT_MAX_BYTES);
        let lines = self.lines();
        let mut selected = Vec::new();
        let mut total = 0usize;
        for line in lines.iter().rev() {
            let needed = line.len() + usize::from(!selected.is_empty());
            if total + needed > cap {
                break;
            }
            selected.push(line.as_str());
            total += needed;
        }
        selected.reverse();
        selected.join("\n")
    }
}

pub fn truncate_utf8(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = s[..end].to_string();
    out.push_str("...[truncated]");
    out
}

/// Validates that `candidate` resolves inside `root` without escaping via `..` or symlinks.
/// Works for both existing targets and not-yet-created files by canonicalizing the deepest existing ancestor.
pub fn ensure_contained_path(
    root: &std::path::Path,
    candidate: &std::path::Path,
) -> crate::Result<std::path::PathBuf> {
    let canonical_root = std::fs::canonicalize(root).map_err(|_| crate::WorkerError::PathOutsideRoot {
        root: root.display().to_string(),
        candidate: candidate.display().to_string(),
    })?;

    let joined = if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        canonical_root.join(candidate)
    };

    // Reject explicit `..` components up front before walking.
    for comp in candidate.components() {
        if matches!(comp, std::path::Component::ParentDir) {
            return Err(crate::WorkerError::PathOutsideRoot {
                root: canonical_root.display().to_string(),
                candidate: candidate.display().to_string(),
            });
        }
    }

    let resolved = if joined.exists() {
        std::fs::canonicalize(&joined).map_err(|_| crate::WorkerError::PathOutsideRoot {
            root: canonical_root.display().to_string(),
            candidate: candidate.display().to_string(),
        })?
    } else {
        let mut ancestor = joined.as_path();
        let mut tail = Vec::new();
        while !ancestor.exists() {
            if let Some(name) = ancestor.file_name() {
                tail.push(name.to_os_string());
            } else {
                return Err(crate::WorkerError::PathOutsideRoot {
                    root: canonical_root.display().to_string(),
                    candidate: candidate.display().to_string(),
                });
            }
            ancestor = ancestor.parent().ok_or_else(|| crate::WorkerError::PathOutsideRoot {
                root: canonical_root.display().to_string(),
                candidate: candidate.display().to_string(),
            })?;
        }
        let mut canonical_ancestor =
            std::fs::canonicalize(ancestor).map_err(|_| crate::WorkerError::PathOutsideRoot {
                root: canonical_root.display().to_string(),
                candidate: candidate.display().to_string(),
            })?;
        for segment in tail.into_iter().rev() {
            canonical_ancestor.push(segment);
        }
        canonical_ancestor
    };

    if resolved.starts_with(&canonical_root) {
        Ok(resolved)
    } else {
        Err(crate::WorkerError::PathOutsideRoot {
            root: canonical_root.display().to_string(),
            candidate: candidate.display().to_string(),
        })
    }
}
