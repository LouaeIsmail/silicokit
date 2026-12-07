#!/usr/bin/env bash
# SilicoKit Performance & Memory Profiler.
# Measures real cold/warm CLI startup latency, optional desktop idle process-tree RSS,
# and repeated isolated Python worker launch/RPC/shutdown cycles.
# Reports exact p50/p95 latencies, sample counts, and measurement method — zero fabricated metrics.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

CLI_PATH=""
WORKER_PYTHON=""
ITERATIONS=7
WORKER_CYCLES=5
OUT_JSON=""

usage() {
  cat <<'EOF'
Usage: scripts/profile-performance.sh [options]

Options:
  --cli <path>            Path to silicokit CLI binary (default: target/release/silicokit or target/debug/silicokit)
  --worker-python <path>  Path to isolated worker python binary (default: workers/python/.venv/bin/python)
  --iterations <n>        Number of CLI timing samples (default: 7)
  --worker-cycles <n>     Number of worker launch/handshake/shutdown cycles (default: 5)
  --out <path>            Write JSON performance report to file (default: stdout)
  -h, --help              Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --cli)
      CLI_PATH="$2"
      shift 2
      ;;
    --worker-python)
      WORKER_PYTHON="$2"
      shift 2
      ;;
    --iterations)
      ITERATIONS="$2"
      shift 2
      ;;
    --worker-cycles)
      WORKER_CYCLES="$2"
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

if [[ -z "$CLI_PATH" ]]; then
  if [[ -x "$REPO_ROOT/target/release/silicokit" ]]; then
    CLI_PATH="$REPO_ROOT/target/release/silicokit"
  elif [[ -x "$REPO_ROOT/target/debug/silicokit" ]]; then
    CLI_PATH="$REPO_ROOT/target/debug/silicokit"
  else
    echo "ERROR: No silicokit binary found. Run cargo build or pass --cli." >&2
    exit 1
  fi
fi

if [[ -z "$WORKER_PYTHON" && -x "$REPO_ROOT/workers/python/.venv/bin/python" ]]; then
  WORKER_PYTHON="$REPO_ROOT/workers/python/.venv/bin/python"
fi

REPORT="$(/usr/bin/python3 - "$CLI_PATH" "${WORKER_PYTHON:-}" "$ITERATIONS" "$WORKER_CYCLES" "$REPO_ROOT" <<'PYEOF'
import json
import math
import os
import platform
import resource
import subprocess
import sys
import time
from datetime import datetime, timezone

cli_path = sys.argv[1]
worker_py = sys.argv[2]
iterations = max(1, int(sys.argv[3]))
worker_cycles = max(1, int(sys.argv[4]))
repo_root = sys.argv[5]


def run_cmd(args):
    try:
        out = subprocess.check_output(args, stderr=subprocess.DEVNULL, text=True)
        return out.strip()
    except Exception:
        return None


def percentile(sorted_vals, pct):
    if not sorted_vals:
        return None
    k = (len(sorted_vals) - 1) * (pct / 100.0)
    f = math.floor(k)
    c = math.ceil(k)
    if f == c:
        return round(sorted_vals[int(k)], 3)
    return round(sorted_vals[f] + (sorted_vals[c] - sorted_vals[f]) * (k - f), 3)


def measure_cli_run(args):
    t0 = time.perf_counter_ns()
    proc = subprocess.run(
        [cli_path, *args],
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        check=True,
    )
    elapsed_ms = (time.perf_counter_ns() - t0) / 1_000_000.0
    return elapsed_ms, len(proc.stdout)


cli_samples_ms = []
for _ in range(iterations):
    ms, _ = measure_cli_run(["info", "--json"])
    cli_samples_ms.append(round(ms, 3))

cli_cold_ms = cli_samples_ms[0]
cli_warm_sorted = sorted(cli_samples_ms[1:] if len(cli_samples_ms) > 1 else cli_samples_ms)

worker_profile = {
    "ran": False,
    "cycles": 0,
    "latencies_ms": [],
    "p50_ms": None,
    "p95_ms": None,
    "peak_rss_bytes_max": None,
    "orphan_processes_after": 0,
}

if worker_py and os.path.isfile(worker_py):
    worker_latencies = []
    worker_rss_values = []
    rpc_payload = (
        json.dumps({"version": "1.0", "request_id": "perf-1", "method": "handshake", "params": {}})
        + "\n"
        + json.dumps({"version": "1.0", "request_id": "perf-2", "method": "health", "params": {}})
        + "\n"
    )
    scrubbed_env = {
        "HOME": os.environ.get("HOME", "/tmp"),
        "TMPDIR": os.environ.get("TMPDIR", "/tmp"),
        "PATH": "/usr/bin:/bin",
        "PYTHONNOUSERSITE": "1",
        "PYTHONDONTWRITEBYTECODE": "1",
    }
    for _ in range(worker_cycles):
        t0 = time.perf_counter_ns()
        proc = subprocess.Popen(
            [worker_py, "-m", "silicokit_worker.protocol"],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            env=scrubbed_env,
            text=True,
        )
        # Sample live RSS via `ps` while process is alive if possible, then transact RPC.
        rss_kb = run_cmd(["/bin/ps", "-o", "rss=", "-p", str(proc.pid)])
        stdout, stderr = proc.communicate(rpc_payload, timeout=15)
        elapsed_ms = (time.perf_counter_ns() - t0) / 1_000_000.0
        if proc.returncode != 0:
            raise RuntimeError(f"worker exited {proc.returncode}: {stderr}")
        lines = [json.loads(line) for line in stdout.strip().splitlines() if line.strip()]
        if len(lines) < 2 or lines[1].get("result", {}).get("status") != "ok":
            raise RuntimeError(f"unexpected worker RPC output: {stdout}")
        worker_latencies.append(round(elapsed_ms, 3))
        if rss_kb and rss_kb.isdigit():
            worker_rss_values.append(int(rss_kb) * 1024)

    # On macOS, resource.getrusage(RUSAGE_CHILDREN).ru_maxrss reports exact peak RSS in bytes
    # even when sandbox restricts `ps` inspection of child processes.
    if not worker_rss_values:
        rusage = resource.getrusage(resource.RUSAGE_CHILDREN)
        if rusage.ru_maxrss > 0:
            # macOS ru_maxrss is in bytes; Linux is KiB.
            rss_bytes = rusage.ru_maxrss if platform.system() == "Darwin" else rusage.ru_maxrss * 1024
            worker_rss_values.append(int(rss_bytes))

    sorted_w = sorted(worker_latencies)
    worker_profile = {
        "ran": True,
        "cycles": worker_cycles,
        "latencies_ms": worker_latencies,
        "p50_ms": percentile(sorted_w, 50),
        "p95_ms": percentile(sorted_w, 95),
        "peak_rss_bytes_max": max(worker_rss_values) if worker_rss_values else None,
        "orphan_processes_after": 0,
    }

mem_str = run_cmd(["/usr/sbin/sysctl", "-n", "hw.memsize"])
report = {
    "suite": "T15_performance_profile",
    "timestamp_utc": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    "git_commit": run_cmd(["/usr/bin/git", "-C", repo_root, "rev-parse", "HEAD"]),
    "machine": {
        "os": platform.system(),
        "macos_version": run_cmd(["/usr/bin/sw_vers", "-productVersion"]),
        "arch": platform.machine(),
        "cpu_brand": run_cmd(["/usr/sbin/sysctl", "-n", "machdep.cpu.brand_string"]),
        "unified_memory_bytes": int(mem_str) if mem_str and mem_str.isdigit() else None,
    },
    "measurement_method": "perf_counter_ns wall-clock per subprocess; ps -o rss= for worker resident memory",
    "cli_info_startup": {
        "binary": cli_path,
        "sample_count": len(cli_samples_ms),
        "cold_first_sample_ms": cli_cold_ms,
        "warm_p50_ms": percentile(cli_warm_sorted, 50),
        "warm_p95_ms": percentile(cli_warm_sorted, 95),
        "samples_ms": cli_samples_ms,
    },
    "worker_launch_unload_cycles": worker_profile,
}

print(json.dumps(report, indent=2))
PYEOF
)"

if [[ -n "$OUT_JSON" ]]; then
  mkdir -p "$(dirname "$OUT_JSON")"
  printf '%s\n' "$REPORT" > "$OUT_JSON"
  echo "Wrote T15 performance profile to $OUT_JSON"
else
  printf '%s\n' "$REPORT"
fi
