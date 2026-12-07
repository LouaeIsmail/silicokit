#!/usr/bin/env bash
# SilicoKit local macOS Apple Silicon (arm64) release packager.
# Builds release CLI + Tauri desktop .app, stages uv sidecar and bundled resources,
# produces SilicoKit-<version>-arm64.dmg + SHA-256, and reports honest signing status.
# NEVER pushes, publishes, or claims signed/notarized status without real credentials.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"

OUT_DIR="$REPO_ROOT/dist/release"
SKIP_BUILD=0
DRY_RUN=0
SIGNING_IDENTITY="${APPLE_SIGNING_IDENTITY:-}"

usage() {
  cat <<'EOF'
Usage: scripts/package-macos-dmg.sh [options]

Options:
  --out-dir <dir>    Output directory for .app, .dmg, .sha256, and manifest (default: dist/release)
  --skip-build       Package already-built release binaries without recompiling
  --dry-run          Validate host architecture, version, signing status, and staged inputs without building DMG
  -h, --help         Show this help message
EOF
}

while [[ $# -gt 0 ]]; do
  case "$1" in
    --out-dir)
      OUT_DIR="$2"
      shift 2
      ;;
    --skip-build)
      SKIP_BUILD=1
      shift
      ;;
    --dry-run)
      DRY_RUN=1
      shift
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

if [[ "$(uname -s)" != "Darwin" || "$(uname -m)" != "arm64" ]]; then
  echo "ERROR: package-macos-dmg.sh targets macOS Apple Silicon (arm64) only." >&2
  exit 1
fi

VERSION="$(awk -F'"' '/^version = "/ { print $2; exit }' "$REPO_ROOT/Cargo.toml")"
if [[ -z "$VERSION" ]]; then
  echo "ERROR: Could not read workspace version from $REPO_ROOT/Cargo.toml" >&2
  exit 1
fi

UV_BIN="$(command -v uv || true)"
if [[ -z "$UV_BIN" ]]; then
  echo "ERROR: 'uv' binary not found on PATH; required to bundle relocatable arm64 sidecar." >&2
  exit 1
fi

# Honest Developer ID signing detection — never fake signed/notarized claims.
SIGNING_STATUS="unsigned_adhoc_local_only"
SIGNING_NOTE="No Developer ID identity configured; local ad-hoc signed build only, not notarized."
if [[ -n "$SIGNING_IDENTITY" ]]; then
  if security find-identity -v -p codesigning 2>/dev/null | grep -Fq "$SIGNING_IDENTITY"; then
    SIGNING_STATUS="developer_id_signed_unnotarized"
    SIGNING_NOTE="Signed with configured Developer ID identity; this script does not submit for notarization."
  else
    echo "ERROR: APPLE_SIGNING_IDENTITY='$SIGNING_IDENTITY' not found in macOS Keychain." >&2
    exit 1
  fi
fi

echo "==> SilicoKit macOS arm64 packager"
echo "    Version:        $VERSION"
echo "    Repo root:      $REPO_ROOT"
echo "    Output dir:     $OUT_DIR"
echo "    uv sidecar:     $UV_BIN"
echo "    Signing status: $SIGNING_STATUS"

if [[ "$DRY_RUN" -eq 1 ]]; then
  echo "Dry-run preflight OK. $SIGNING_NOTE"
  exit 0
fi

mkdir -p "$OUT_DIR"

if [[ "$SKIP_BUILD" -eq 0 ]]; then
  echo "==> Building frontend production bundle..."
  (cd "$REPO_ROOT" && npm run build)

  echo "==> Building release silicokit CLI and Tauri custom-protocol desktop binary (arm64)..."
  (cd "$REPO_ROOT" && cargo build --release -p silicokit-cli)
  (cd "$REPO_ROOT" && cargo build --release -p silicokit-desktop --features custom-protocol)
fi

DESKTOP_BIN="$REPO_ROOT/target/release/silicokit-desktop"
CLI_BIN="$REPO_ROOT/target/release/silicokit"
ICON_ICNS="$REPO_ROOT/apps/desktop/src-tauri/icons/icon.icns"
DMG_BG_TIFF="$REPO_ROOT/assets/brand/dmg-background.tiff"

for required_bin in "$DESKTOP_BIN" "$CLI_BIN"; do
  if [[ ! -x "$required_bin" ]]; then
    echo "ERROR: Expected release binary missing: $required_bin" >&2
    exit 1
  fi
done

# Guardrail: ensure silicokit-desktop was built with Tauri custom-protocol (embedded frontendDist).
ENTRY_JS="$(find "$REPO_ROOT/apps/desktop/dist/assets" -maxdepth 1 -name 'index-*.js' -exec basename {} \; | head -n 1)"
if [[ -z "$ENTRY_JS" ]] || ! LC_ALL=C grep -aFq "/assets/$ENTRY_JS" "$DESKTOP_BIN"; then
  echo "ERROR: $DESKTOP_BIN does not embed /assets/${ENTRY_JS:-index-*.js} — custom-protocol feature was not enabled!" >&2
  exit 1
fi

STAGE_DIR="$(mktemp -d "${TMPDIR:-/tmp}/silicokit-dmg-stage.XXXXXX")"
MOUNT_DIR=""
MOUNT_DEV=""
cleanup() {
  if [[ -n "$MOUNT_DEV" ]]; then
    hdiutil detach "$MOUNT_DEV" -force >/dev/null 2>&1 || true
  elif [[ -n "$MOUNT_DIR" && -d "$MOUNT_DIR" ]]; then
    hdiutil detach "$MOUNT_DIR" -force >/dev/null 2>&1 || true
  fi
  rm -rf "$STAGE_DIR"
}
trap cleanup EXIT

APP_DIR="$STAGE_DIR/SilicoKit.app"
CONTENTS_DIR="$APP_DIR/Contents"
MACOS_DIR="$CONTENTS_DIR/MacOS"
RESOURCES_DIR="$CONTENTS_DIR/Resources"

mkdir -p "$MACOS_DIR" "$RESOURCES_DIR"

echo "==> Staging SilicoKit.app bundle..."
cp "$DESKTOP_BIN" "$MACOS_DIR/silicokit-desktop"
cp "$CLI_BIN" "$MACOS_DIR/silicokit"
cp "$UV_BIN" "$MACOS_DIR/uv-aarch64-apple-darwin"
chmod 755 "$MACOS_DIR/silicokit-desktop" "$MACOS_DIR/silicokit" "$MACOS_DIR/uv-aarch64-apple-darwin"

if [[ -f "$ICON_ICNS" ]]; then
  cp "$ICON_ICNS" "$RESOURCES_DIR/icon.icns"
fi

cat > "$CONTENTS_DIR/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key>
  <string>en</string>
  <key>CFBundleDisplayName</key>
  <string>SilicoKit</string>
  <key>CFBundleExecutable</key>
  <string>silicokit-desktop</string>
  <key>CFBundleIconFile</key>
  <string>icon.icns</string>
  <key>CFBundleIdentifier</key>
  <string>org.silicokit.desktop</string>
  <key>CFBundleInfoDictionaryVersion</key>
  <string>6.0</string>
  <key>CFBundleName</key>
  <string>SilicoKit</string>
  <key>CFBundlePackageType</key>
  <string>APPL</string>
  <key>CFBundleShortVersionString</key>
  <string>${VERSION}</string>
  <key>CFBundleVersion</key>
  <string>${VERSION}</string>
  <key>LSMinimumSystemVersion</key>
  <string>13.0</string>
  <key>NSHighResolutionCapable</key>
  <true/>
</dict>
</plist>
EOF

# Stage Python worker sources (excluding host .venv / caches) and scientific resources.
echo "==> Staging worker sources, adapters, examples, fixtures, schemas, and notices..."
mkdir -p "$RESOURCES_DIR/workers/python"
rsync -a \
  --exclude '.venv' \
  --exclude '__pycache__' \
  --exclude '.pytest_cache' \
  --exclude '*.pyc' \
  "$REPO_ROOT/workers/python/" "$RESOURCES_DIR/workers/python/"

for dir_name in adapters examples fixtures schemas; do
  if [[ -d "$REPO_ROOT/$dir_name" ]]; then
    rsync -a \
      --exclude '.venv' \
      --exclude '__pycache__' \
      --exclude '*.safetensors' \
      --exclude '*.bin' \
      --exclude '*.pt' \
      "$REPO_ROOT/$dir_name/" "$RESOURCES_DIR/$dir_name/"
  fi
done

cp "$REPO_ROOT/LICENSE" "$RESOURCES_DIR/LICENSE"
if [[ -f "$REPO_ROOT/THIRD_PARTY_NOTICES.md" ]]; then
  cp "$REPO_ROOT/THIRD_PARTY_NOTICES.md" "$RESOURCES_DIR/THIRD_PARTY_NOTICES.md"
fi

# Strip any Python bytecode directories before signing so sealed .app resources remain clean.
find "$RESOURCES_DIR" -type d -name '__pycache__' -exec rm -rf {} + 2>/dev/null || true
find "$RESOURCES_DIR" -type f \( -name '*.pyc' -o -name '*.pyo' \) -delete 2>/dev/null || true

echo "==> Applying code signature ($SIGNING_STATUS)..."
if [[ "$SIGNING_STATUS" == "developer_id_signed_unnotarized" ]]; then
  codesign --force --options runtime --timestamp --sign "$SIGNING_IDENTITY" \
    "$MACOS_DIR/uv-aarch64-apple-darwin" \
    "$MACOS_DIR/silicokit" \
    "$MACOS_DIR/silicokit-desktop"
  codesign --force --options runtime --timestamp --sign "$SIGNING_IDENTITY" "$APP_DIR"
else
  codesign --force --deep --sign - "$APP_DIR"
  echo "WARNING: $SIGNING_NOTE" >&2
fi

# Copy staged .app into OUT_DIR for local inspection and T16 verification.
rm -rf "$OUT_DIR/SilicoKit.app"
cp -R "$APP_DIR" "$OUT_DIR/SilicoKit.app"

DMG_NAME="SilicoKit-${VERSION}-arm64.dmg"
DMG_PATH="$OUT_DIR/$DMG_NAME"
rm -f "$DMG_PATH" "${DMG_PATH}.sha256"

DMG_SRC_DIR="$STAGE_DIR/dmg-src"
mkdir -p "$DMG_SRC_DIR/.background"
cp -R "$APP_DIR" "$DMG_SRC_DIR/SilicoKit.app"
ln -s /Applications "$DMG_SRC_DIR/Applications"

if [[ -f "$DMG_BG_TIFF" ]]; then
  cp "$DMG_BG_TIFF" "$DMG_SRC_DIR/.background/background.tiff"
elif [[ -f "$REPO_ROOT/assets/brand/dmg-background-2x.png" ]]; then
  cp "$REPO_ROOT/assets/brand/dmg-background-2x.png" "$DMG_SRC_DIR/.background/background.png"
fi

if [[ -f "$ICON_ICNS" ]]; then
  cp "$ICON_ICNS" "$DMG_SRC_DIR/.VolumeIcon.icns"
fi

RW_DMG="$STAGE_DIR/SilicoKit-rw.dmg"
echo "==> Creating read-write staging DMG for Finder layout..."
hdiutil create \
  -volname "SilicoKit" \
  -srcfolder "$DMG_SRC_DIR" \
  -fs HFS+ \
  -fsargs "-c c=64,a=16,e=16" \
  -format UDRW \
  -ov \
  "$RW_DMG" >/dev/null

echo "==> Mounting staging DMG to configure Finder window & .DS_Store..."
ATTACH_OUT="$(hdiutil attach -readwrite -noverify -noautoopen "$RW_DMG")"
MOUNT_DEV="$(printf '%s\n' "$ATTACH_OUT" | awk '/\/Volumes\// {print $1; exit}')"
MOUNT_DIR="$(printf '%s\n' "$ATTACH_OUT" | sed -n 's/.*\(\/Volumes\/.*\)$/\1/p' | head -n 1)"
VOL_NAME="$(basename "$MOUNT_DIR")"

if [[ -z "$MOUNT_DIR" || ! -d "$MOUNT_DIR" ]]; then
  echo "ERROR: Failed to mount staging DMG ($RW_DMG)." >&2
  exit 1
fi

if [[ -d "$MOUNT_DIR/.background" ]]; then
  chflags hidden "$MOUNT_DIR/.background" || true
fi
if [[ -f "$MOUNT_DIR/.VolumeIcon.icns" ]]; then
  chflags hidden "$MOUNT_DIR/.VolumeIcon.icns" || true
  if command -v SetFile >/dev/null 2>&1; then
    SetFile -a C "$MOUNT_DIR" || true
  fi
fi

BG_FILE_NAME=""
if [[ -f "$MOUNT_DIR/.background/background.tiff" ]]; then
  BG_FILE_NAME="background.tiff"
elif [[ -f "$MOUNT_DIR/.background/background.png" ]]; then
  BG_FILE_NAME="background.png"
fi

if [[ "${SILICOKIT_SKIP_FINDER_DSSTORE:-0}" != "1" ]]; then
  osascript <<EOF
with timeout of 120 seconds
tell application "Finder"
  tell disk "${VOL_NAME}"
    open
    set current view of container window to icon view
    set toolbar visible of container window to false
    set statusbar visible of container window to false
    set bounds of container window to {220, 140, 820, 548}
    set viewOptions to the icon view options of container window
    set arrangement of viewOptions to not arranged
    set icon size of viewOptions to 108
    set text size of viewOptions to 13
    set label position of viewOptions to bottom
    if "${BG_FILE_NAME}" is not "" then
      set background picture of viewOptions to file ".background:${BG_FILE_NAME}"
    end if
    set position of item "SilicoKit.app" of container window to {165, 195}
    set position of item "Applications" of container window to {435, 195}
    update without registering applications
    delay 2
    close
    open
    set bounds of container window to {220, 140, 820, 548}
    set position of item "SilicoKit.app" of container window to {165, 195}
    set position of item "Applications" of container window to {435, 195}
    update without registering applications
    delay 2
    close
  end tell
end tell
end timeout
EOF
  if [[ ! -f "$MOUNT_DIR/.DS_Store" ]]; then
    echo "WARNING: Finder did not materialize $MOUNT_DIR/.DS_Store" >&2
  fi
fi

# Prevent Spotlight/fsevents clutter inside final DMG
rm -rf "$MOUNT_DIR/.fseventsd" "$MOUNT_DIR/.Trashes" || true
sync
sleep 1
hdiutil detach "$MOUNT_DEV" >/dev/null
MOUNT_DEV=""
MOUNT_DIR=""

echo "==> Compressing final arm64 DMG: $DMG_PATH"
hdiutil convert \
  "$RW_DMG" \
  -format UDZO \
  -imagekey zlib-level=9 \
  -ov \
  -o "$DMG_PATH" >/dev/null

DMG_SHA256="$(shasum -a 256 "$DMG_PATH" | awk '{print $1}')"
DMG_BYTES="$(stat -f%z "$DMG_PATH")"
printf '%s  %s\n' "$DMG_SHA256" "$DMG_NAME" > "${DMG_PATH}.sha256"

GIT_COMMIT="$(git -C "$REPO_ROOT" rev-parse --verify --quiet HEAD 2>/dev/null || echo "uncommitted")"
BUILT_AT="$(date -u +"%Y-%m-%dT%H:%M:%SZ")"

cat > "$OUT_DIR/SilicoKit-${VERSION}-arm64.manifest.json" <<EOF
{
  "product": "SilicoKit",
  "version": "${VERSION}",
  "arch": "arm64",
  "os": "macos",
  "git_commit": "${GIT_COMMIT}",
  "built_at": "${BUILT_AT}",
  "dmg_file": "${DMG_NAME}",
  "dmg_bytes": ${DMG_BYTES},
  "dmg_sha256": "${DMG_SHA256}",
  "signing_status": "${SIGNING_STATUS}",
  "signing_note": "${SIGNING_NOTE}",
  "published": false
}
EOF

echo "==> Packaging complete:"
echo "    DMG:      $DMG_PATH ($DMG_BYTES bytes)"
echo "    SHA-256:  $DMG_SHA256"
echo "    Signing:  $SIGNING_STATUS"
