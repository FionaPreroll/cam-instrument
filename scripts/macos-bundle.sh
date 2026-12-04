#!/usr/bin/env bash
# Builds cam-instrument.app (macOS). The app asks for camera permission
# on first launch. If ONNX Runtime is available (e.g. `brew install onnxruntime`),
# it is bundled into the app.
#
#   scripts/macos-bundle.sh            # release build, then package
#   scripts/macos-bundle.sh --no-build # only package the existing release binary
set -euo pipefail

cd "$(dirname "$0")/.."
if [[ "$(uname)" != "Darwin" ]]; then
    echo "This script is for macOS only." >&2
    exit 1
fi

if [[ "${1:-}" != "--no-build" ]]; then
    cargo build --release -p cam-app
fi

version=$(grep -m1 '^version' Cargo.toml | sed -E 's/.*"(.*)".*/\1/')
app=target/release/cam-instrument.app
rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Frameworks" "$app/Contents/Resources"
cp target/release/cam-instrument "$app/Contents/MacOS/"
sed "s/__VERSION__/$version/g" packaging/macos/Info.plist > "$app/Contents/Info.plist"

ort=""
for candidate in "${ORT_DYLIB_PATH:-}" /opt/homebrew/lib/libonnxruntime.dylib /usr/local/lib/libonnxruntime.dylib; do
    if [[ -n "$candidate" && -f "$candidate" ]]; then
        ort="$candidate"
        break
    fi
done
if [[ -n "$ort" ]]; then
    # Resolve symlinks so that the real library is copied.
    cp -L "$ort" "$app/Contents/Frameworks/libonnxruntime.dylib"
    echo "ONNX Runtime eingepackt: $ort"
else
    echo "Note: no ONNX Runtime found, the app will use tract (slower)."
    echo "      Run 'brew install onnxruntime' and this script again to bundle it."
fi

# Ad-hoc signature so that macOS associates the camera permission with the app.
codesign --force --deep --sign - "$app"
echo "Fertig: $app"
