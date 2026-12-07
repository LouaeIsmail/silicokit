#!/usr/bin/env bash
# SilicoKit T16 Clean-Environment Verification Harness.
# Executes the packaged CLI (and optional bundled uv/worker) inside a fresh temporary HOME
# with a minimal scrubbed PATH (/usr/bin:/bin — no global Python, Rust, Node, or Homebrew).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

APP_PATH=""
CLI_PATH=""
WORKER_PYTHON=""
OUT_JSON=""

usage() {
  cat <<'EOF'
Usage: scripts/verify-clean-env.sh [options]

Options:
  --app <path>            Path to packaged SilicoKit.app bundle
  --cli <path>            Path to standalone silicokit CLI binary
  --worker-python <path>  Optional path to isolated worker python binary for JSON-RPC smoke test
  --out <path>            Write JSON evidence report to file (default: stdout)
  -h, --help              Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --app)
      APP_PATH="$2"
      shift 2
      ;;
    --cli)
      CLI_PATH="$2"
      shift 2
      ;;
    --worker-python)
      WORKER_PYTHON="$2"
      shift 2
      ;;
    --out)
      OUT_JSON="$2"
      shift 2
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "Unknown argument: $1" >&2
      usage >&2
      exit 2
      ;;
  esac
done

if [[ -n "$APP_PATH" ]]; then
  CLI_PATH="$APP_PATH/Contents/MacOS/silicokit"
elif [[ -z "$CLI_PATH" ]]; then
  if [[ -x "$REPO_ROOT/dist/release/SilicoKit.app/Contents/MacOS/silicokit" ]]; then
    APP_PATH="$REPO_ROOT/dist/release/SilicoKit.app"
    CLI_PATH="$APP_PATH/Contents/MacOS/silicokit"
  elif [[ -x "$REPO_ROOT/target/release/silicokit" ]]; then
    CLI_PATH="$REPO_ROOT/target/release/silicokit"
  elif [[ -x "$REPO_ROOT/target/debug/silicokit" ]]; then
    CLI_PATH="$REPO_ROOT/target/debug/silicokit"
  else
    echo "ERROR: No silicokit binary found. Build first or pass --cli / --app." >&2
    exit 1
  fi
fi

if [[ ! -x "$CLI_PATH" ]]; then
  echo "ERROR: CLI binary is not executable: $CLI_PATH" >&2
  exit 1
fi

SANDBOX_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/silicokit-clean-env.XXXXXX")"
cleanup() {
  rm -rf "$SANDBOX_ROOT"
}
trap cleanup EXIT

CLEAN_HOME="$SANDBOX_ROOT/home"
CLEAN_TMP="$SANDBOX_ROOT/tmp"
CLEAN_OUT="$SANDBOX_ROOT/reports"
mkdir -p "$CLEAN_HOME" "$CLEAN_TMP" "$CLEAN_OUT"

# Check 1: CLI --version and info --json under strictly scrubbed PATH (/usr/bin:/bin)
VERSION_OUT="$(env -i HOME="$CLEAN_HOME" TMPDIR="$CLEAN_TMP" PATH="/usr/bin:/bin" "$CLI_PATH" --version)"
INFO_JSON="$(env -i HOME="$CLEAN_HOME" TMPDIR="$CLEAN_TMP" PATH="/usr/bin:/bin" "$CLI_PATH" info --json)"

# Check 2: Offline report generation (Markdown, HTML, PDF) under scrubbed environment
SAMPLE_DOC="$SANDBOX_ROOT/sample_report.json"
cat > "$SAMPLE_DOC" <<'EOF'
{
  "title": "Clean-Environment Verification Report",
  "project_name": "t16-clean-env-check",
  "generated_at": "2026-12-06T00:00:00Z",
  "provenance": [
    {
      "category": "Runtime",
      "name": "silicokit-cli",
      "revision": "0.1.0",
      "sha256": "0000000000000000000000000000000000000000000000000000000000000000",
      "license": "MIT",
      "data_origin": "synthetic_fixture",
      "backend_actual": "local_cli"
    }
  ],
  "caveats": [
    "Synthetic T16 clean-environment packaging check only; not biological data."
  ]
}
EOF

REPORT_JSON="$(env -i HOME="$CLEAN_HOME" TMPDIR="$CLEAN_TMP" PATH="/usr/bin:/bin" \
  "$CLI_PATH" --json report render --input "$SAMPLE_DOC" --output-dir "$CLEAN_OUT" --stem clean-check --format all)"

if [[ ! -s "$CLEAN_OUT/clean-check.md" || ! -s "$CLEAN_OUT/clean-check.html" || ! -s "$CLEAN_OUT/clean-check.pdf" ]]; then
  echo "ERROR: Expected Markdown, HTML, and PDF outputs missing in $CLEAN_OUT" >&2
  exit 1
fi

PDF_HEADER="$(head -c 8 "$CLEAN_OUT/clean-check.pdf")"
if [[ "$PDF_HEADER" != "%PDF-1.4" ]]; then
  echo "ERROR: Generated PDF missing %PDF-1.4 header (got '$PDF_HEADER')" >&2
  exit 1
fi

# Check 3: Bundle contents & uv sidecar check when --app is provided
BUNDLE_UV_OK="null"
BUNDLE_RESOURCES_OK="null"
if [[ -n "$APP_PATH" ]]; then
  if [[ -x "$APP_PATH/Contents/MacOS/uv-aarch64-apple-darwin" ]]; then
    if env -i HOME="$CLEAN_HOME" TMPDIR="$CLEAN_TMP" PATH="/usr/bin:/bin" \
      "$APP_PATH/Contents/MacOS/uv-aarch64-apple-darwin" --version >/dev/null 2>&1; then
      BUNDLE_UV_OK="true"
    else
      BUNDLE_UV_OK="false"
    fi
  else
    BUNDLE_UV_OK="false"
  fi
  if [[ -f "$APP_PATH/Contents/Resources/LICENSE" && -d "$APP_PATH/Contents/Resources/workers/python" ]]; then
    BUNDLE_RESOURCES_OK="true"
  else
    BUNDLE_RESOURCES_OK="false"
  fi
fi

# Check 4: Optional isolated worker JSON-RPC handshake + health check under scrubbed env
WORKER_RPC_STATUS='"skipped"'
if [[ -z "$WORKER_PYTHON" && -x "$REPO_ROOT/workers/python/.venv/bin/python" ]]; then
  WORKER_PYTHON="$REPO_ROOT/workers/python/.venv/bin/python"
fi

if [[ -n "$WORKER_PYTHON" && -x "$WORKER_PYTHON" ]]; then
  RPC_INPUT='{"version":"1.0","request_id":"t16-1","method":"handshake","params":{}}
{"version":"1.0","request_id":"t16-2","method":"health","params":{}}'
  RPC_OUT="$(printf '%s\n' "$RPC_INPUT" | env -i HOME="$CLEAN_HOME" TMPDIR="$CLEAN_TMP" PATH="/usr/bin:/bin" PYTHONNOUSERSITE=1 PYTHONDONTWRITEBYTECODE=1 \
    "$WORKER_PYTHON" -m silicokit_worker.protocol)"
  if printf '%s\n' "$RPC_OUT" | grep -q '"t16-1"' && printf '%s\n' "$RPC_OUT" | grep -q '"t16-2"'; then
    WORKER_RPC_STATUS='"passed"'
  else
    echo "ERROR: Worker JSON-RPC clean-env check failed. Output: $RPC_OUT" >&2
    exit 1
  fi
fi

TIMESTAMP="$(date -u +"%Y-%m-%dT%H:%M:%SZ")"
RESULT_PAYLOAD="$(cat <<EOF
{
  "suite": "T16_clean_env",
  "timestamp_utc": "${TIMESTAMP}",
  "cli_path": "${CLI_PATH}",
  "cli_version": "${VERSION_OUT}",
  "scrubbed_path": "/usr/bin:/bin",
  "info_preflight": ${INFO_JSON},
  "offline_reports": ${REPORT_JSON},
  "pdf_header_valid": true,
  "bundle_uv_sidecar_ok": ${BUNDLE_UV_OK},
  "bundle_resources_ok": ${BUNDLE_RESOURCES_OK},
  "worker_rpc_status": ${WORKER_RPC_STATUS},
  "status": "passed"
}
EOF
)"

if [[ -n "$OUT_JSON" ]]; then
  mkdir -p "$(dirname "$OUT_JSON")"
  printf '%s\n' "$RESULT_PAYLOAD" > "$OUT_JSON"
  echo "Wrote T16 clean-env evidence to $OUT_JSON"
else
  printf '%s\n' "$RESULT_PAYLOAD"
fi
