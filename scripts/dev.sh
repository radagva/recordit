#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT_DIR"

PROFILE="debug"
for arg in "$@"; do
    case "$arg" in
        --reset-perms)
            echo "Resetting macOS Screen Recording / Camera / Mic entries for com.recordit.studio..."
            tccutil reset ScreenCapture com.recordit.studio || true
            tccutil reset Camera com.recordit.studio || true
            tccutil reset Microphone com.recordit.studio || true
            ;;
        --release)
            PROFILE="release"
            ;;
    esac
done

if [[ "$PROFILE" == "release" ]]; then
    cargo build -p recordit-app --release
else
    cargo build -p recordit-app
fi

APP_DIR="$ROOT_DIR/target/Recordit.app"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources"

# Pick a stable signing certificate if available so macOS TCC remembers Screen Recording
# permissions across rebuilds (ad-hoc `-` changes CDHash every build).
SIGN_ID="${RECORDIT_SIGN_ID:-}"
if [[ -z "$SIGN_ID" ]]; then
    if security find-identity -v -p codesigning 2>/dev/null | grep -q '"Recordit Dev"'; then
        SIGN_ID="Recordit Dev"
    else
        # Fallback to any Apple Development certificate if present
        APPLE_DEV=$(security find-identity -v -p codesigning 2>/dev/null | grep "Apple Development" | head -n 1 | sed -E 's/.*"([^"]+)".*/\1/' || true)
        if [[ -n "$APPLE_DEV" ]]; then
            SIGN_ID="$APPLE_DEV"
        else
            SIGN_ID="-"
        fi
    fi
fi

BIN_PATH="$ROOT_DIR/target/$PROFILE/recordit"
NEED_SIGN=0
if ! cmp -s "$BIN_PATH" "$APP_DIR/Contents/MacOS/recordit" 2>/dev/null; then
    cp "$BIN_PATH" "$APP_DIR/Contents/MacOS/recordit"
    NEED_SIGN=1
fi
if ! cmp -s "$ROOT_DIR/crates/recordit-app/macos/Info.plist" "$APP_DIR/Contents/Info.plist" 2>/dev/null; then
    cp "$ROOT_DIR/crates/recordit-app/macos/Info.plist" "$APP_DIR/Contents/Info.plist"
    NEED_SIGN=1
fi
if [[ -f "$ROOT_DIR/crates/recordit-app/macos/AppIcon.icns" ]] && ! cmp -s "$ROOT_DIR/crates/recordit-app/macos/AppIcon.icns" "$APP_DIR/Contents/Resources/AppIcon.icns" 2>/dev/null; then
    cp "$ROOT_DIR/crates/recordit-app/macos/AppIcon.icns" "$APP_DIR/Contents/Resources/AppIcon.icns"
    touch "$APP_DIR"
    NEED_SIGN=1
fi

if [[ "$NEED_SIGN" -eq 1 ]]; then
    if [[ "$SIGN_ID" == "-" ]]; then
        echo "Signing ad-hoc (tip: run ./scripts/setup-dev-cert.sh once so macOS remembers Screen Recording across rebuilds)."
        codesign --force --deep --sign - --identifier com.recordit.studio "$APP_DIR"
    else
        echo "Signing with stable certificate: $SIGN_ID"
        codesign --force --deep --sign "$SIGN_ID" --identifier com.recordit.studio "$APP_DIR"
    fi
fi

pkill -x recordit 2>/dev/null || true
sleep 0.15

echo "Launching $APP_DIR ..."
open "$APP_DIR"
