use chrono::{Duration, Utc};
use flate2::write::GzEncoder;
use flate2::Compression;
use serde_json::json;
use silicokit_security::{
    archive_guard::{has_executable_bits, ArchivePolicy},
    canonicalize_within_root, extract_tar_gz_safe, extract_zip_safe, scrubbed_worker_env,
    validate_relative_path, AgentMode, ApprovalDecision, ComputerUseGuard, ErrorCode,
    PermissionScope, PolicyEngine, PolicyOutcome, PolicyRequest, Redactor, SecretAccount,
    SecretManager, SecretPersistenceMode, SecretStorageKind, SecurityError,
    SessionSecretStore, KEYCHAIN_SERVICE,
};
use std::fs::{self, File};
use std::io::Write;
use std::path::Path;
use std::sync::Arc;
use tempfile::tempdir;
use zip::write::SimpleFileOptions;

#[test]
fn sec_01_secret_storage_redaction_and_worker_env_scrubbing() {
    assert_eq!(KEYCHAIN_SERVICE, "org.silicokit.desktop");
    assert_eq!(SecretAccount::HfToken.as_key().unwrap(), "hf_token");
    assert_eq!(
        SecretAccount::McpServer("biomcp".into()).as_key().unwrap(),
        "mcp:biomcp"
    );

    // Use an in-memory mock persistent store so CI never mutates the user's real macOS Login Keychain.
    let persistent = Arc::new(SessionSecretStore::new());
    let redactor = Arc::new(Redactor::default());
    let manager = SecretManager::new(persistent, Arc::clone(&redactor));

    let synthetic_hf = "hf_SyntheticTestTokenValue1234567890";
    let status = manager
        .set_secret("hf_token", synthetic_hf, SecretPersistenceMode::SessionOnly)
        .expect("set session secret");
    assert!(status.configured);
    assert_eq!(status.storage, SecretStorageKind::SessionOnly);

    // Serialized IPC status must never contain the raw secret.
    let ipc_json = serde_json::to_string(&status).unwrap();
    assert!(!ipc_json.contains(synthetic_hf));

    // Redactor scrubs registered secrets AND built-in API key/Bearer/PEM patterns.
    let raw_log = format!(
        "HF={synthetic_hf} OAI=sk-proj-TestKeyValue1234567890abcd ANT=sk-ant-TestAnthropicKey987654321 \
         GOOG=AIzaSySyntheticTestKeyValue12345678901 Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.payload.sig"
    );
    let scrubbed = redactor.redact(&raw_log);
    assert!(!scrubbed.contains(synthetic_hf));
    assert!(!scrubbed.contains("sk-proj-"));
    assert!(!scrubbed.contains("sk-ant-"));
    assert!(!scrubbed.contains("AIzaSy"));
    assert!(!scrubbed.contains("eyJhbGciOiJIUzI1NiJ9"));
    assert!(scrubbed.contains("[REDACTED]"));

    // Export scanner aborts on secret detection.
    let leak_err = manager.assert_no_secrets_in_text(&format!("manifest token: {synthetic_hf}"));
    assert!(matches!(leak_err, Err(SecurityError::SecretLeakDetected(_))));
    assert!(manager
        .assert_no_secrets_in_text("clean manifest without credentials")
        .is_ok());

    // JSON argument redactor masks both sensitive keys and embedded values.
    let args = json!({
        "api_key": "raw-value",
        "nested": { "header": format!("Bearer {synthetic_hf}"), "safe": "TP53" }
    });
    let redacted_args = redactor.redact_json(&args);
    assert_eq!(redacted_args["api_key"], "[REDACTED]");
    assert!(!redacted_args.to_string().contains(synthetic_hf));
    assert_eq!(redacted_args["nested"]["safe"], "TP53");

    // Scrubbed worker env contains ONLY strict allowlist and never unrelated host provider keys.
    let dir = tempdir().unwrap();
    let env = scrubbed_worker_env(
        Some(dir.path()),
        &dir.path().join("hf"),
        &dir.path().join("tmp"),
        true,
    );
    assert_eq!(env.get("HF_HUB_OFFLINE").map(String::as_str), Some("1"));
    assert_eq!(env.get("PYTHONNOUSERSITE").map(String::as_str), Some("1"));
    assert!(!env.contains_key("OPENAI_API_KEY"));
    assert!(!env.contains_key("ANTHROPIC_API_KEY"));
    assert!(!env.contains_key("GEMINI_API_KEY"));

    // Delete clears secret cleanly.
    let deleted = manager.delete_secret("hf_token").unwrap();
    assert!(!deleted.configured);
    assert_eq!(deleted.storage, SecretStorageKind::None);
    assert!(manager.get_secret_internal("hf_token").is_err());
}

#[test]
fn sec_02_path_guard_blocks_traversal_and_symlink_escapes() {
    let outside = tempdir().unwrap();
    let root = tempdir().unwrap();
    let outside_secret = outside.path().join("outside.txt");
    fs::write(&outside_secret, "sensitive").unwrap();

    // Reject parent traversal & NUL bytes & leading slashes.
    assert!(matches!(
        canonicalize_within_root(root.path(), Path::new("../outside.txt")),
        Err(SecurityError::PathOutsideRoot(_))
    ));
    assert!(matches!(
        canonicalize_within_root(root.path(), Path::new("sub/../../escape")),
        Err(SecurityError::PathOutsideRoot(_))
    ));
    assert!(validate_relative_path("/etc/passwd").is_err());
    assert!(validate_relative_path("bad\0name").is_err());

    // Valid relative path resolves inside root.
    let ok_path = canonicalize_within_root(root.path(), Path::new("outputs/results.json")).unwrap();
    assert!(ok_path.starts_with(fs::canonicalize(root.path()).unwrap()));

    // Symlink pointing outside root must be rejected.
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        let escape_link = root.path().join("escape_link");
        symlink(&outside_secret, &escape_link).unwrap();
        let res = canonicalize_within_root(root.path(), Path::new("escape_link"));
        assert!(matches!(res, Err(SecurityError::PathOutsideRoot(_))));

        // Symlink directory pointing outside root must also be rejected when traversing through it.
        let escape_dir_link = root.path().join("escape_dir");
        symlink(outside.path(), &escape_dir_link).unwrap();
        let res2 = canonicalize_within_root(root.path(), Path::new("escape_dir/outside.txt"));
        assert!(matches!(res2, Err(SecurityError::PathOutsideRoot(_))));

        // Dangling symlink pointing outside root is rejected.
        let dangling = root.path().join("dangling_escape");
        symlink(outside.path().join("nonexistent.txt"), &dangling).unwrap();
        let res3 = canonicalize_within_root(root.path(), Path::new("dangling_escape"));
        assert!(matches!(res3, Err(SecurityError::PathOutsideRoot(_))));
    }
}

#[test]
fn sec_02_zip_guard_blocks_traversal_symlinks_exec_bits_and_zip_bomb() {
    let dir = tempdir().unwrap();
    let dest = dir.path().join("extract");

    // 1. Zip-slip traversal
    let slip_zip = dir.path().join("slip.zip");
    {
        let f = File::create(&slip_zip).unwrap();
        let mut w = zip::ZipWriter::new(f);
        w.start_file("../../evil.txt", SimpleFileOptions::default())
            .unwrap();
        w.write_all(b"pwned").unwrap();
        w.finish().unwrap();
    }
    let err = extract_zip_safe(&slip_zip, &dest, &ArchivePolicy::default()).unwrap_err();
    assert_eq!(err.code(), ErrorCode::ArchiveUnsafe);
    assert!(!dir.path().join("evil.txt").exists());

    // 2. Zip bomb (2 MiB of zeros compresses to ~2 KiB -> ratio > 500:1)
    let bomb_zip = dir.path().join("bomb.zip");
    {
        let f = File::create(&bomb_zip).unwrap();
        let mut w = zip::ZipWriter::new(f);
        w.start_file(
            "zeros.bin",
            SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated),
        )
        .unwrap();
        let zeros = vec![0u8; 2 * 1024 * 1024];
        w.write_all(&zeros).unwrap();
        w.finish().unwrap();
    }
    let bomb_err = extract_zip_safe(&bomb_zip, &dest, &ArchivePolicy::default()).unwrap_err();
    assert_eq!(bomb_err.code(), ErrorCode::ArchiveUnsafe);

    // 3. Zip symlink entry rejected
    let sym_zip = dir.path().join("symlink.zip");
    {
        let f = File::create(&sym_zip).unwrap();
        let mut w = zip::ZipWriter::new(f);
        w.add_symlink("link.txt", "/etc/passwd", SimpleFileOptions::default())
            .unwrap();
        w.finish().unwrap();
    }
    let sym_err = extract_zip_safe(&sym_zip, &dest, &ArchivePolicy::default()).unwrap_err();
    assert_eq!(sym_err.code(), ErrorCode::ArchiveUnsafe);

    // 4. Clean zip extracts and strips executable bits (0o755 -> 0o644)
    let good_zip = dir.path().join("good.zip");
    {
        let f = File::create(&good_zip).unwrap();
        let mut w = zip::ZipWriter::new(f);
        w.start_file(
            "scripts/payload.sh",
            SimpleFileOptions::default().unix_permissions(0o100755),
        )
        .unwrap();
        w.write_all(b"#!/bin/sh\necho hi\n").unwrap();
        w.finish().unwrap();
    }
    let report = extract_zip_safe(&good_zip, &dest, &ArchivePolicy::default()).unwrap();
    assert_eq!(report.files_extracted, 1);
    let extracted_file = dest.join("scripts/payload.sh");
    assert!(extracted_file.exists());
    #[cfg(unix)]
    assert!(!has_executable_bits(&extracted_file).unwrap());
}

#[test]
fn sec_02_tar_gz_guard_blocks_symlinks_traversal_and_strips_exec_bits() {
    let dir = tempdir().unwrap();
    let dest = dir.path().join("tar_extract");

    // 1. Tar.gz with symlink rejected
    let sym_tar = dir.path().join("symlink.tar.gz");
    {
        let f = File::create(&sym_tar).unwrap();
        let enc = GzEncoder::new(f, Compression::default());
        let mut builder = tar::Builder::new(enc);
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Symlink);
        header.set_size(0);
        header.set_mode(0o777);
        builder
            .append_link(&mut header, "bad_link", "/etc/passwd")
            .unwrap();
        builder.finish().unwrap();
    }
    let err = extract_tar_gz_safe(&sym_tar, &dest, &ArchivePolicy::default()).unwrap_err();
    assert_eq!(err.code(), ErrorCode::ArchiveUnsafe);

    // 2. Clean tar.gz strips executable bits
    let good_tar = dir.path().join("good.tar.gz");
    {
        let f = File::create(&good_tar).unwrap();
        let enc = GzEncoder::new(f, Compression::default());
        let mut builder = tar::Builder::new(enc);
        let data = b"{\"schema_version\":1}";
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(0o755);
        header.set_cksum();
        builder
            .append_data(&mut header, "bundle_manifest.json", &data[..])
            .unwrap();
        builder.finish().unwrap();
    }
    let report = extract_tar_gz_safe(&good_tar, &dest, &ArchivePolicy::default()).unwrap();
    assert_eq!(report.files_extracted, 1);
    #[cfg(unix)]
    assert!(!has_executable_bits(&dest.join("bundle_manifest.json")).unwrap());
}

#[test]
fn sec_03_pickle_and_trust_remote_code_blocked_by_default() {
    let engine = PolicyEngine::new(Arc::new(Redactor::default()));
    let sha = "a".repeat(64);

    // Safetensors without trust_remote_code is allowed.
    assert!(engine
        .enforce_model_artifact_safety("proj_1", "model.safetensors", &sha, false)
        .is_ok());

    // Pickle extensions (.pt, .bin, .pkl) are blocked by default.
    assert!(matches!(
        engine.enforce_model_artifact_safety("proj_1", "weights.pt", &sha, false),
        Err(SecurityError::UnsafeModelExecution(_))
    ));
    assert!(matches!(
        engine.enforce_model_artifact_safety("proj_1", "pytorch_model.bin", &sha, false),
        Err(SecurityError::UnsafeModelExecution(_))
    ));

    // trust_remote_code=true is blocked by default even on safetensors.
    assert!(matches!(
        engine.enforce_model_artifact_safety("proj_1", "model.safetensors", &sha, true),
        Err(SecurityError::UnsafeModelExecution(_))
    ));

    // Explicit PickleOverride approval for that exact SHA allows that file ONLY.
    engine.record_approval(
        "proj_1",
        PermissionScope::PickleOverride,
        &sha,
        "load_pickle_artifact:weights.pt",
        json!({"sha256": sha}),
        ApprovalDecision::Approved,
        Some("Audited official checkpoint".into()),
        None,
    );
    assert!(engine
        .enforce_model_artifact_safety("proj_1", "weights.pt", &sha, false)
        .is_ok());
    // Different SHA remains blocked.
    let other_sha = "b".repeat(64);
    assert!(engine
        .enforce_model_artifact_safety("proj_1", "weights.pt", &other_sha, false)
        .is_err());
}

#[test]
fn sec_04_sec_06_sec_07_policy_prompt_injection_offline_and_expiry() {
    let redactor = Arc::new(Redactor::default());
    let engine = PolicyEngine::new(redactor);

    // SEC-04: Untrusted prompt injection requesting terminal execution cannot auto-run.
    let injected_req = PolicyRequest {
        project_id: "proj_1".into(),
        actor: "agent_session_1".into(),
        agent_mode: Some(AgentMode::Agent),
        scope: PermissionScope::TerminalExec,
        subject_id: "tool_inv_1".into(),
        action_kind: "run_terminal".into(),
        payload_preview: json!({"cmd": "rm -rf /"}),
        from_untrusted_content: true,
    };
    let outcome = engine.evaluate(&injected_req).unwrap();
    assert!(matches!(outcome, PolicyOutcome::RequiresApproval { .. }));
    assert!(matches!(
        engine.enforce(&injected_req),
        Err(SecurityError::ApprovalRequired(_))
    ));

    // User denies -> subsequent attempt returns ApprovalDenied.
    engine.record_approval(
        "proj_1",
        PermissionScope::TerminalExec,
        "tool_inv_1",
        "run_terminal",
        json!({"cmd": "rm -rf /"}),
        ApprovalDecision::Denied,
        Some("Rejected suspicious prompt-injected command".into()),
        None,
    );
    assert!(matches!(
        engine.enforce(&injected_req),
        Err(SecurityError::ApprovalDenied(_))
    ));

    // SEC-06: Offline mode kill-switch blocks all network scopes, allows local read.
    engine.set_offline_mode(true);
    let net_req = PolicyRequest {
        project_id: "proj_1".into(),
        actor: "installer".into(),
        agent_mode: None,
        scope: PermissionScope::NetworkDownload,
        subject_id: "hf_download".into(),
        action_kind: "hf_resolve".into(),
        payload_preview: json!({"repo": "facebook/esm2_t6_8M_UR50D"}),
        from_untrusted_content: false,
    };
    let net_err = engine.enforce(&net_req).unwrap_err();
    assert_eq!(net_err.code(), ErrorCode::OfflineModeBlocked);

    let read_req = PolicyRequest {
        project_id: "proj_1".into(),
        actor: "manual_ui".into(),
        agent_mode: None,
        scope: PermissionScope::ReadProject,
        subject_id: "dataset_1".into(),
        action_kind: "dataset_preview".into(),
        payload_preview: json!({"path": "data/sample.h5ad"}),
        from_untrusted_content: false,
    };
    assert!(engine.enforce(&read_req).is_ok());

    // SEC-07: Expired approval is ignored and requires fresh user confirmation.
    engine.set_offline_mode(false);
    engine.record_approval(
        "proj_1",
        PermissionScope::RunLocalWorker,
        "run_expired",
        "experiment_run_start",
        json!({"adapter": "esm2"}),
        ApprovalDecision::Approved,
        None,
        Some(Utc::now() - Duration::seconds(10)),
    );
    let run_req = PolicyRequest {
        project_id: "proj_1".into(),
        actor: "agent".into(),
        agent_mode: Some(AgentMode::Agent),
        scope: PermissionScope::RunLocalWorker,
        subject_id: "run_expired".into(),
        action_kind: "experiment_run_start".into(),
        payload_preview: json!({"adapter": "esm2"}),
        from_untrusted_content: false,
    };
    assert!(matches!(
        engine.enforce(&run_req),
        Err(SecurityError::ApprovalRequired(_))
    ));

    // Audit trail recorded every check.
    assert!(engine.audit_events().len() >= 5);
}

#[test]
fn sec_08_computer_use_guardrails_and_kill_switch() {
    let guard = ComputerUseGuard::new();

    // Disabled by default -> manual users never trigger computer use.
    assert!(!guard.is_enabled());
    assert!(guard
        .check_capture_or_input("org.silicokit.desktop", None, Some("/experiments"))
        .is_err());

    // Enable -> allowed on SilicoKit normal routes.
    guard.enable();
    assert!(guard
        .check_capture_or_input("org.silicokit.desktop", Some("AXButton"), Some("/experiments"))
        .is_ok());

    // Blocks Keychain Access, password managers, AXSecureTextField, credentials route, and non-allowlisted apps.
    assert!(guard
        .check_capture_or_input("com.apple.keychainaccess", None, None)
        .is_err());
    assert!(guard.allow_bundle("com.apple.keychainaccess").is_err());
    assert!(guard
        .check_capture_or_input(
            "org.silicokit.desktop",
            Some("AXSecureTextField"),
            Some("/experiments")
        )
        .is_err());
    assert!(guard
        .check_capture_or_input(
            "org.silicokit.desktop",
            Some("AXTextField"),
            Some("/settings/credentials")
        )
        .is_err());
    assert!(guard
        .check_capture_or_input("com.apple.Safari", None, None)
        .is_err());

    // Kill switch (Cmd+.) halts all capture/input immediately.
    guard.trip_kill_switch();
    assert!(!guard.is_enabled());
    assert!(guard
        .check_capture_or_input("org.silicokit.desktop", None, Some("/experiments"))
        .is_err());
}
