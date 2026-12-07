pub mod agent;
pub mod compute;
pub mod error;
pub mod extensions;
pub mod mcp;
pub mod redact;
pub mod remote;
pub mod rpc;

pub use error::{ErrorCode, Result, StructuredError, WorkerError};
pub use redact::{ensure_contained_path, SecretScrubber, StderrRingBuffer};
pub use rpc::{
    CancellationToken, FramingMode, JsonRpcRequest, JsonRpcResponse, ProjectScope, RpcErrorBody,
    RpcMethod, RpcRequest, RpcResponse, RpcStreamEvent, WorkerHandle, WorkerSpawnConfig,
    WorkerStreamEvent, JSONRPC_VERSION, MAX_RPC_FRAME_BYTES, RPC_PROTOCOL_VERSION,
};

pub const WORKER_SCHEMA_VERSION: u32 = silicokit_core::SCHEMA_VERSION;

/// Validates that the local PTY subsystem is constructible without spawning a shell.
pub fn pty_subsystem_available() -> bool {
    let _system = portable_pty::native_pty_system();
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn rpc_request_roundtrip() {
        let req = RpcRequest {
            version: RPC_PROTOCOL_VERSION.to_string(),
            request_id: "req-1".to_string(),
            method: RpcMethod::Handshake,
            project_scope: Some("proj-demo".to_string()),
            params: json!({ "client": "silicokit-rust" }),
        };
        let encoded = serde_json::to_string(&req).expect("serialize");
        let decoded: RpcRequest = serde_json::from_str(&encoded).expect("deserialize");
        assert_eq!(decoded.method, RpcMethod::Handshake);
        assert_eq!(decoded.request_id, "req-1");
        assert_eq!(WORKER_SCHEMA_VERSION, 1);
    }
}
