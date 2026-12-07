use crate::error::{Result, SecurityError};
use crate::redactor::Redactor;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, RwLock};
use zeroize::Zeroizing;

pub const KEYCHAIN_SERVICE: &str = "org.silicokit.desktop";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretPersistenceMode {
    Keychain,
    SessionOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SecretStorageKind {
    Keychain,
    SessionOnly,
    None,
}

/// Safe metadata returned over Tauri IPC. NEVER contains raw secret bytes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecretStatus {
    pub account: String,
    pub configured: bool,
    pub storage: SecretStorageKind,
}

/// Canonical secret account names from `docs/threat-model.md`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SecretAccount {
    HfToken,
    OpenAiApiKey,
    AnthropicApiKey,
    GeminiApiKey,
    AlphaGenomeApiKey,
    McpServer(String),
    RemoteTarget(String),
    Custom(String),
}

impl SecretAccount {
    pub fn as_key(&self) -> Result<String> {
        let key = match self {
            Self::HfToken => "hf_token".to_string(),
            Self::OpenAiApiKey => "openai_api_key".to_string(),
            Self::AnthropicApiKey => "anthropic_api_key".to_string(),
            Self::GeminiApiKey => "gemini_api_key".to_string(),
            Self::AlphaGenomeApiKey => "alphagenome_api_key".to_string(),
            Self::McpServer(id) => format!("mcp:{id}"),
            Self::RemoteTarget(id) => format!("remote:{id}"),
            Self::Custom(name) => name.clone(),
        };
        validate_account_key(&key)?;
        Ok(key)
    }

    pub fn builtin_accounts() -> Vec<Self> {
        vec![
            Self::HfToken,
            Self::OpenAiApiKey,
            Self::AnthropicApiKey,
            Self::GeminiApiKey,
            Self::AlphaGenomeApiKey,
        ]
    }
}

pub fn validate_account_key(account: &str) -> Result<()> {
    if account.is_empty() || account.len() > 128 {
        return Err(SecurityError::InvalidAccount(account.to_string()));
    }
    if !account
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b':' | b'.'))
    {
        return Err(SecurityError::InvalidAccount(account.to_string()));
    }
    Ok(())
}

pub trait SecretStore: Send + Sync {
    fn set_secret(&self, account: &str, value: &str) -> Result<()>;
    fn get_secret(&self, account: &str) -> Result<Zeroizing<String>>;
    fn delete_secret(&self, account: &str) -> Result<()>;

    fn has_secret(&self, account: &str) -> bool {
        self.get_secret(account).is_ok()
    }
}

/// Zeroized in-memory session-only secret store. Never persists to SQLite,
/// config files, or disk; automatically zeroes memory on drop or removal.
#[derive(Default)]
pub struct SessionSecretStore {
    entries: RwLock<HashMap<String, Zeroizing<String>>>,
}

impl SessionSecretStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&self) {
        if let Ok(mut map) = self.entries.write() {
            map.clear();
        }
    }

    pub fn accounts(&self) -> Vec<String> {
        self.entries
            .read()
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default()
    }
}

impl SecretStore for SessionSecretStore {
    fn set_secret(&self, account: &str, value: &str) -> Result<()> {
        validate_account_key(account)?;
        let mut map = self
            .entries
            .write()
            .map_err(|_| SecurityError::Keychain("session secret store lock poisoned".into()))?;
        map.insert(account.to_string(), Zeroizing::new(value.to_string()));
        Ok(())
    }

    fn get_secret(&self, account: &str) -> Result<Zeroizing<String>> {
        validate_account_key(account)?;
        let map = self
            .entries
            .read()
            .map_err(|_| SecurityError::Keychain("session secret store lock poisoned".into()))?;
        map.get(account)
            .cloned()
            .ok_or_else(|| SecurityError::SecretNotFound(account.to_string()))
    }

    fn delete_secret(&self, account: &str) -> Result<()> {
        validate_account_key(account)?;
        let mut map = self
            .entries
            .write()
            .map_err(|_| SecurityError::Keychain("session secret store lock poisoned".into()))?;
        map.remove(account);
        Ok(())
    }
}

/// Native OS Keychain secret store bound to `org.silicokit.desktop`.
/// Uses macOS `security-framework` directly on macOS and `keyring` elsewhere.
/// Never falls back to plaintext files.
pub struct KeychainSecretStore {
    service: String,
}

pub type MacOsKeychainStore = KeychainSecretStore;

impl KeychainSecretStore {
    pub fn new(service: impl Into<String>) -> Self {
        Self {
            service: service.into(),
        }
    }

    pub fn service(&self) -> &str {
        &self.service
    }
}

impl Default for KeychainSecretStore {
    fn default() -> Self {
        Self::new(KEYCHAIN_SERVICE)
    }
}

#[cfg(target_os = "macos")]
impl SecretStore for KeychainSecretStore {
    fn set_secret(&self, account: &str, value: &str) -> Result<()> {
        validate_account_key(account)?;
        security_framework::passwords::set_generic_password(
            &self.service,
            account,
            value.as_bytes(),
        )
        .map_err(|e| SecurityError::Keychain(e.to_string()))
    }

    fn get_secret(&self, account: &str) -> Result<Zeroizing<String>> {
        validate_account_key(account)?;
        match security_framework::passwords::get_generic_password(&self.service, account) {
            Ok(bytes) => {
                let text = String::from_utf8(bytes).map_err(|e| {
                    SecurityError::Keychain(format!("non-utf8 keychain entry: {e}"))
                })?;
                Ok(Zeroizing::new(text))
            }
            Err(err) => {
                // errSecItemNotFound == -25300 on macOS Security.framework
                if err.code() == -25300 {
                    Err(SecurityError::SecretNotFound(account.to_string()))
                } else {
                    Err(SecurityError::Keychain(err.to_string()))
                }
            }
        }
    }

    fn delete_secret(&self, account: &str) -> Result<()> {
        validate_account_key(account)?;
        match security_framework::passwords::delete_generic_password(&self.service, account) {
            Ok(()) => Ok(()),
            Err(err) if err.code() == -25300 => Ok(()),
            Err(err) => Err(SecurityError::Keychain(err.to_string())),
        }
    }
}

#[cfg(not(target_os = "macos"))]
impl SecretStore for KeychainSecretStore {
    fn set_secret(&self, account: &str, value: &str) -> Result<()> {
        validate_account_key(account)?;
        let entry = keyring::Entry::new(&self.service, account)
            .map_err(|e| SecurityError::Keychain(e.to_string()))?;
        entry
            .set_password(value)
            .map_err(|e| SecurityError::Keychain(e.to_string()))
    }

    fn get_secret(&self, account: &str) -> Result<Zeroizing<String>> {
        validate_account_key(account)?;
        let entry = keyring::Entry::new(&self.service, account)
            .map_err(|e| SecurityError::Keychain(e.to_string()))?;
        entry
            .get_password()
            .map(Zeroizing::new)
            .map_err(|e| match e {
                keyring::Error::NoEntry => SecurityError::SecretNotFound(account.to_string()),
                other => SecurityError::Keychain(other.to_string()),
            })
    }

    fn delete_secret(&self, account: &str) -> Result<()> {
        validate_account_key(account)?;
        let entry = keyring::Entry::new(&self.service, account)
            .map_err(|e| SecurityError::Keychain(e.to_string()))?;
        match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(SecurityError::Keychain(e.to_string())),
        }
    }
}

/// Unified secret coordinator combining a persistent backend (macOS Keychain)
/// with the zeroized in-memory session-only store and automatic log redaction.
pub struct SecretManager {
    persistent: Arc<dyn SecretStore>,
    session: Arc<SessionSecretStore>,
    redactor: Arc<Redactor>,
}

impl SecretManager {
    pub fn with_macos_keychain(redactor: Arc<Redactor>) -> Self {
        Self::new(Arc::new(KeychainSecretStore::default()), redactor)
    }

    pub fn new(persistent: Arc<dyn SecretStore>, redactor: Arc<Redactor>) -> Self {
        Self {
            persistent,
            session: Arc::new(SessionSecretStore::new()),
            redactor,
        }
    }

    pub fn redactor(&self) -> Arc<Redactor> {
        Arc::clone(&self.redactor)
    }

    /// Stores a secret in either Keychain or session-only RAM (never plaintext disk)
    /// and registers it in the active `Redactor`.
    pub fn set_secret(
        &self,
        account: &str,
        value: &str,
        mode: SecretPersistenceMode,
    ) -> Result<SecretStatus> {
        validate_account_key(account)?;
        match mode {
            SecretPersistenceMode::Keychain => {
                // Clear any stale session override so storage mode is unambiguous.
                let _ = self.session.delete_secret(account);
                self.persistent.set_secret(account, value)?;
                self.redactor.register_secret(value);
                Ok(SecretStatus {
                    account: account.to_string(),
                    configured: true,
                    storage: SecretStorageKind::Keychain,
                })
            }
            SecretPersistenceMode::SessionOnly => {
                self.session.set_secret(account, value)?;
                self.redactor.register_secret(value);
                Ok(SecretStatus {
                    account: account.to_string(),
                    configured: true,
                    storage: SecretStorageKind::SessionOnly,
                })
            }
        }
    }

    /// Internal Rust-only retrieval. Must NEVER be exposed directly over Tauri IPC.
    pub fn get_secret_internal(&self, account: &str) -> Result<Zeroizing<String>> {
        validate_account_key(account)?;
        if let Ok(val) = self.session.get_secret(account) {
            self.redactor.register_secret(&val);
            return Ok(val);
        }
        let val = self.persistent.get_secret(account)?;
        self.redactor.register_secret(&val);
        Ok(val)
    }

    pub fn delete_secret(&self, account: &str) -> Result<SecretStatus> {
        validate_account_key(account)?;
        if let Ok(existing) = self.session.get_secret(account) {
            self.redactor.unregister_secret(&existing);
        }
        if let Ok(existing) = self.persistent.get_secret(account) {
            self.redactor.unregister_secret(&existing);
        }
        self.session.delete_secret(account)?;
        self.persistent.delete_secret(account)?;
        Ok(SecretStatus {
            account: account.to_string(),
            configured: false,
            storage: SecretStorageKind::None,
        })
    }

    /// Safe metadata-only status check for frontend IPC (never returns secret values).
    pub fn status(&self, account: &str) -> Result<SecretStatus> {
        validate_account_key(account)?;
        if self.session.has_secret(account) {
            return Ok(SecretStatus {
                account: account.to_string(),
                configured: true,
                storage: SecretStorageKind::SessionOnly,
            });
        }
        if self.persistent.has_secret(account) {
            return Ok(SecretStatus {
                account: account.to_string(),
                configured: true,
                storage: SecretStorageKind::Keychain,
            });
        }
        Ok(SecretStatus {
            account: account.to_string(),
            configured: false,
            storage: SecretStorageKind::None,
        })
    }

    pub fn statuses_for_accounts(&self, accounts: &[String]) -> Result<BTreeMap<String, SecretStatus>> {
        let mut out = BTreeMap::new();
        for account in accounts {
            out.insert(account.clone(), self.status(account)?);
        }
        Ok(out)
    }

    /// Scans an outgoing export text payload (e.g. portable bundle manifest or settings export)
    /// and returns `SecretLeakDetected` if any active secret or credential pattern is present.
    pub fn assert_no_secrets_in_text(&self, text: &str) -> Result<()> {
        if let Some(kind) = self.redactor.detect_secret(text) {
            return Err(SecurityError::SecretLeakDetected(kind.to_string()));
        }
        Ok(())
    }
}
