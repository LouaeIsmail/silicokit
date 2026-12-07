use crate::error::{Result, SecurityError};
use crate::redactor::Redactor;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RiskLevel {
    ReadOnly,
    LocalWrite,
    HeavyCompute,
    NetworkEgress,
    SystemControl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionScope {
    ReadProject,
    WriteProject,
    RunLocalWorker,
    NetworkDownload,
    ExternalApiTransfer,
    TerminalExec,
    NotebookExec,
    ComputerUse,
    PickleOverride,
    TrustRemoteCode,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    Pending,
    Approved,
    Denied,
    Expired,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentMode {
    Plan,
    Ask,
    Agent,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApprovalRecord {
    pub id: String,
    pub project_id: String,
    pub scope: PermissionScope,
    pub subject_id: String,
    pub action_kind: String,
    pub risk_level: RiskLevel,
    pub payload_preview: Value,
    pub decision: ApprovalDecision,
    pub justification: Option<String>,
    pub decided_by: String,
    pub created_at: DateTime<Utc>,
    pub decided_at: Option<DateTime<Utc>>,
    pub expires_at: Option<DateTime<Utc>>,
}

impl ApprovalRecord {
    pub fn is_active_approval(&self, now: DateTime<Utc>) -> bool {
        if self.decision != ApprovalDecision::Approved {
            return false;
        }
        match self.expires_at {
            Some(exp) => exp > now,
            None => true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditEvent {
    pub id: String,
    pub project_id: String,
    pub actor: String,
    pub scope: PermissionScope,
    pub risk_level: RiskLevel,
    pub action_kind: String,
    pub outcome: String,
    pub details_redacted: Value,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct PolicyRequest {
    pub project_id: String,
    pub actor: String,
    pub agent_mode: Option<AgentMode>,
    pub scope: PermissionScope,
    pub subject_id: String,
    pub action_kind: String,
    pub payload_preview: Value,
    pub from_untrusted_content: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyOutcome {
    Allowed,
    RequiresApproval {
        risk_level: RiskLevel,
        reason: String,
    },
    Denied {
        reason: String,
    },
}

/// Rust-enforced security policy & approval gate (`crates/security::PolicyEngine`).
/// Prompt text, Markdown skills, MCP outputs, and frontend state can NEVER override this gate.
pub struct PolicyEngine {
    offline_mode: AtomicBool,
    approvals: RwLock<HashMap<(String, PermissionScope, String), ApprovalRecord>>,
    audit_log: RwLock<Vec<AuditEvent>>,
    redactor: Arc<Redactor>,
}

impl PolicyEngine {
    pub fn new(redactor: Arc<Redactor>) -> Self {
        Self {
            offline_mode: AtomicBool::new(false),
            approvals: RwLock::new(HashMap::new()),
            audit_log: RwLock::new(Vec::new()),
            redactor,
        }
    }

    pub fn set_offline_mode(&self, enabled: bool) {
        self.offline_mode.store(enabled, Ordering::SeqCst);
    }

    pub fn is_offline_mode(&self) -> bool {
        self.offline_mode.load(Ordering::SeqCst)
    }

    pub fn risk_for_scope(scope: PermissionScope) -> RiskLevel {
        match scope {
            PermissionScope::ReadProject => RiskLevel::ReadOnly,
            PermissionScope::WriteProject => RiskLevel::LocalWrite,
            PermissionScope::RunLocalWorker => RiskLevel::HeavyCompute,
            PermissionScope::NetworkDownload | PermissionScope::ExternalApiTransfer => {
                RiskLevel::NetworkEgress
            }
            PermissionScope::TerminalExec
            | PermissionScope::NotebookExec
            | PermissionScope::ComputerUse
            | PermissionScope::PickleOverride
            | PermissionScope::TrustRemoteCode => RiskLevel::SystemControl,
        }
    }

    /// Records a user decision (Approve/Deny) for a specific `(project_id, scope, subject_id)`.
    pub fn record_approval(
        &self,
        project_id: impl Into<String>,
        scope: PermissionScope,
        subject_id: impl Into<String>,
        action_kind: impl Into<String>,
        payload_preview: Value,
        decision: ApprovalDecision,
        justification: Option<String>,
        expires_at: Option<DateTime<Utc>>,
    ) -> ApprovalRecord {
        let now = Utc::now();
        let project_id = project_id.into();
        let subject_id = subject_id.into();
        let action_kind = action_kind.into();
        let risk_level = Self::risk_for_scope(scope);
        let redacted_preview = self.redactor.redact_json(&payload_preview);

        let record = ApprovalRecord {
            id: format!("appr_{}", Uuid::new_v4().simple()),
            project_id: project_id.clone(),
            scope,
            subject_id: subject_id.clone(),
            action_kind: action_kind.clone(),
            risk_level,
            payload_preview: redacted_preview.clone(),
            decision,
            justification,
            decided_by: "user".to_string(),
            created_at: now,
            decided_at: Some(now),
            expires_at,
        };

        if let Ok(mut map) = self.approvals.write() {
            map.insert((project_id.clone(), scope, subject_id), record.clone());
        }

        self.append_audit(
            &project_id,
            "user",
            scope,
            risk_level,
            &action_kind,
            &format!("approval_{decision:?}").to_lowercase(),
            redacted_preview,
        );

        record
    }

    /// Evaluates a requested action under Rust policy rules and appends an audit record.
    pub fn evaluate(&self, req: &PolicyRequest) -> Result<PolicyOutcome> {
        let risk_level = Self::risk_for_scope(req.scope);
        let redacted_preview = self.redactor.redact_json(&req.payload_preview);

        // 1. Offline mode kill-switch blocks all network scopes immediately.
        if self.is_offline_mode()
            && matches!(
                req.scope,
                PermissionScope::NetworkDownload | PermissionScope::ExternalApiTransfer
            )
        {
            self.append_audit(
                &req.project_id,
                &req.actor,
                req.scope,
                risk_level,
                &req.action_kind,
                "offline_mode_blocked",
                redacted_preview,
            );
            return Err(SecurityError::OfflineModeBlocked(req.action_kind.clone()));
        }

        // 2. Check explicit recorded user decision for this exact (project, scope, subject).
        let now = Utc::now();
        if let Ok(map) = self.approvals.read() {
            if let Some(rec) = map.get(&(req.project_id.clone(), req.scope, req.subject_id.clone())) {
                if rec.decision == ApprovalDecision::Denied {
                    self.append_audit(
                        &req.project_id,
                        &req.actor,
                        req.scope,
                        risk_level,
                        &req.action_kind,
                        "approval_denied",
                        redacted_preview,
                    );
                    return Err(SecurityError::ApprovalDenied(format!(
                        "user explicitly denied '{}' ({})",
                        req.action_kind, req.subject_id
                    )));
                }
                if rec.is_active_approval(now) {
                    self.append_audit(
                        &req.project_id,
                        &req.actor,
                        req.scope,
                        risk_level,
                        &req.action_kind,
                        "allowed_by_approval",
                        redacted_preview,
                    );
                    return Ok(PolicyOutcome::Allowed);
                }
            }
        }

        // 3. Untrusted prompt/MCP/skill/dataset content can NEVER trigger side effects without explicit approval.
        if req.from_untrusted_content && risk_level != RiskLevel::ReadOnly {
            self.append_audit(
                &req.project_id,
                &req.actor,
                req.scope,
                risk_level,
                &req.action_kind,
                "approval_required_untrusted",
                redacted_preview,
            );
            return Ok(PolicyOutcome::RequiresApproval {
                risk_level,
                reason: "Action originated from untrusted content and requires explicit user approval.".to_string(),
            });
        }

        // 4. Read-only project inspection is allowed in manual or `agent` mode (still audited).
        if risk_level == RiskLevel::ReadOnly {
            let outcome = match req.agent_mode {
                None | Some(AgentMode::Agent) | Some(AgentMode::Plan) | Some(AgentMode::Ask) => {
                    PolicyOutcome::Allowed
                }
            };
            self.append_audit(
                &req.project_id,
                &req.actor,
                req.scope,
                risk_level,
                &req.action_kind,
                "allowed_read_only",
                redacted_preview,
            );
            return Ok(outcome);
        }

        // 5. All mutating, heavy-compute, network-egress, and system-control scopes require approval.
        self.append_audit(
            &req.project_id,
            &req.actor,
            req.scope,
            risk_level,
            &req.action_kind,
            "approval_required",
            redacted_preview,
        );
        Ok(PolicyOutcome::RequiresApproval {
            risk_level,
            reason: format!(
                "Scope '{:?}' (risk {:?}) requires explicit user approval.",
                req.scope, risk_level
            ),
        })
    }

    /// Strict enforcement helper that returns `Err(ApprovalRequired)` unless `PolicyOutcome::Allowed`.
    pub fn enforce(&self, req: &PolicyRequest) -> Result<()> {
        match self.evaluate(req)? {
            PolicyOutcome::Allowed => Ok(()),
            PolicyOutcome::RequiresApproval { .. } => {
                Err(SecurityError::ApprovalRequired(req.action_kind.clone()))
            }
            PolicyOutcome::Denied { reason } => Err(SecurityError::ApprovalDenied(reason)),
        }
    }

    /// Enforces `SEC-03`: blocks pickle checkpoints (`.pt`, `.pth`, `.bin`, `.pkl`) and
    /// `trust_remote_code: true` unless an explicit user approval exists for that exact SHA-256.
    pub fn enforce_model_artifact_safety(
        &self,
        project_id: &str,
        relative_path: &str,
        sha256: &str,
        trust_remote_code: bool,
    ) -> Result<()> {
        let lower = relative_path.to_lowercase();
        let is_pickle_ext = lower.ends_with(".pt")
            || lower.ends_with(".pth")
            || lower.ends_with(".bin")
            || lower.ends_with(".pkl")
            || lower.ends_with(".pickle");

        if is_pickle_ext {
            let req = PolicyRequest {
                project_id: project_id.to_string(),
                actor: "installer".to_string(),
                agent_mode: None,
                scope: PermissionScope::PickleOverride,
                subject_id: sha256.to_string(),
                action_kind: format!("load_pickle_artifact:{relative_path}"),
                payload_preview: serde_json::json!({
                    "relative_path": relative_path,
                    "sha256": sha256
                }),
                from_untrusted_content: true,
            };
            if self.enforce(&req).is_err() {
                return Err(SecurityError::UnsafeModelExecution(format!(
                    "pickle artifact '{relative_path}' blocked by safetensors-only default; explicit pickle_override approval required for sha256 {sha256}"
                )));
            }
        }

        if trust_remote_code {
            let req = PolicyRequest {
                project_id: project_id.to_string(),
                actor: "installer".to_string(),
                agent_mode: None,
                scope: PermissionScope::TrustRemoteCode,
                subject_id: sha256.to_string(),
                action_kind: format!("trust_remote_code:{relative_path}"),
                payload_preview: serde_json::json!({
                    "relative_path": relative_path,
                    "sha256": sha256,
                    "trust_remote_code": true
                }),
                from_untrusted_content: true,
            };
            if self.enforce(&req).is_err() {
                return Err(SecurityError::UnsafeModelExecution(format!(
                    "trust_remote_code=true blocked by default for '{relative_path}'"
                )));
            }
        }

        Ok(())
    }

    pub fn audit_events(&self) -> Vec<AuditEvent> {
        self.audit_log
            .read()
            .map(|log| log.clone())
            .unwrap_or_default()
    }

    #[allow(clippy::too_many_arguments)]
    fn append_audit(
        &self,
        project_id: &str,
        actor: &str,
        scope: PermissionScope,
        risk_level: RiskLevel,
        action_kind: &str,
        outcome: &str,
        details_redacted: Value,
    ) {
        if let Ok(mut log) = self.audit_log.write() {
            log.push(AuditEvent {
                id: format!("aud_{}", Uuid::new_v4().simple()),
                project_id: project_id.to_string(),
                actor: actor.to_string(),
                scope,
                risk_level,
                action_kind: action_kind.to_string(),
                outcome: outcome.to_string(),
                details_redacted,
                created_at: Utc::now(),
            });
        }
    }
}

/// Constructs a strictly scrubbed child-process environment for scientific Python workers
/// (`ADR-004` & `docs/threat-model.md`). Never inherits unrelated host API keys.
pub fn scrubbed_worker_env(
    venv_bin: Option<&Path>,
    hf_home: &Path,
    tmp_dir: &Path,
    offline_mode: bool,
) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    let path_val = match venv_bin {
        Some(bin) => format!("{}:/usr/bin:/bin", bin.display()),
        None => "/usr/bin:/bin".to_string(),
    };
    env.insert("PATH".to_string(), path_val);
    if let Ok(home) = std::env::var("HOME") {
        env.insert("HOME".to_string(), home);
    }
    env.insert("TMPDIR".to_string(), tmp_dir.display().to_string());
    env.insert("HF_HOME".to_string(), hf_home.display().to_string());
    env.insert(
        "HF_HUB_OFFLINE".to_string(),
        if offline_mode { "1" } else { "0" }.to_string(),
    );
    env.insert("PYTHONNOUSERSITE".to_string(), "1".to_string());
    env.insert("PYTHONDONTWRITEBYTECODE".to_string(), "1".to_string());
    env.insert("PYTORCH_ENABLE_MPS_FALLBACK".to_string(), "1".to_string());
    env
}

/// Opt-in macOS Computer-Use credential redaction & kill-switch policy (`ADR-015`, `SEC-08`).
pub struct ComputerUseGuard {
    enabled: AtomicBool,
    kill_switch_tripped: AtomicBool,
    allowed_bundle_ids: RwLock<Vec<String>>,
}

impl Default for ComputerUseGuard {
    fn default() -> Self {
        Self::new()
    }
}

impl ComputerUseGuard {
    const BLOCKED_BUNDLE_IDS: &'static [&'static str] = &[
        "com.apple.keychainaccess",
        "com.apple.Passwords",
        "com.1password.1password",
        "com.agilebits.onepassword7",
        "com.bitwarden.desktop",
        "org.keepassxc.keepassxc",
        "com.apple.systempreferences",
    ];

    pub fn new() -> Self {
        Self {
            enabled: AtomicBool::new(false),
            kill_switch_tripped: AtomicBool::new(false),
            allowed_bundle_ids: RwLock::new(vec!["org.silicokit.desktop".to_string()]),
        }
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::SeqCst) && !self.kill_switch_tripped.load(Ordering::SeqCst)
    }

    pub fn enable(&self) {
        self.kill_switch_tripped.store(false, Ordering::SeqCst);
        self.enabled.store(true, Ordering::SeqCst);
    }

    /// Global immediate stop (`Cmd+.`) halting all computer-use operations.
    pub fn trip_kill_switch(&self) {
        self.kill_switch_tripped.store(true, Ordering::SeqCst);
        self.enabled.store(false, Ordering::SeqCst);
    }

    pub fn allow_bundle(&self, bundle_id: impl Into<String>) -> Result<()> {
        let id = bundle_id.into();
        if Self::is_blocked_bundle(&id) {
            return Err(SecurityError::ApprovalDenied(format!(
                "credential/system bundle '{id}' cannot be allowlisted for computer use"
            )));
        }
        if let Ok(mut list) = self.allowed_bundle_ids.write() {
            if !list.iter().any(|b| b == &id) {
                list.push(id);
            }
        }
        Ok(())
    }

    pub fn is_blocked_bundle(bundle_id: &str) -> bool {
        Self::BLOCKED_BUNDLE_IDS
            .iter()
            .any(|b| b.eq_ignore_ascii_case(bundle_id))
    }

    /// Validates whether a screenshot or synthetic input event is permitted for the
    /// current frontmost app, Accessibility role, and SilicoKit route.
    pub fn check_capture_or_input(
        &self,
        frontmost_bundle_id: &str,
        focused_ax_role: Option<&str>,
        app_route: Option<&str>,
    ) -> Result<()> {
        if !self.is_enabled() {
            return Err(SecurityError::ApprovalDenied(
                "computer use is disabled or halted by kill switch".to_string(),
            ));
        }
        if Self::is_blocked_bundle(frontmost_bundle_id) {
            return Err(SecurityError::ApprovalDenied(format!(
                "credential redaction shield blocked bundle '{frontmost_bundle_id}'"
            )));
        }
        if matches!(focused_ax_role, Some("AXSecureTextField")) {
            return Err(SecurityError::ApprovalDenied(
                "credential redaction shield blocked AXSecureTextField".to_string(),
            ));
        }
        if let Some(route) = app_route {
            let lower = route.to_lowercase();
            if lower.contains("credentials") || lower.contains("secrets") || lower.contains("api-keys") {
                return Err(SecurityError::ApprovalDenied(format!(
                    "credential redaction shield blocked route '{route}'"
                )));
            }
        }
        let allowed = self
            .allowed_bundle_ids
            .read()
            .map(|list| list.iter().any(|b| b == frontmost_bundle_id))
            .unwrap_or(false);
        if !allowed {
            return Err(SecurityError::ApprovalDenied(format!(
                "bundle '{frontmost_bundle_id}' is not in the computer-use window allowlist"
            )));
        }
        Ok(())
    }
}
