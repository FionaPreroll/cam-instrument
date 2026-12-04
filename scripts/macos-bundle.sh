#!/usr/bin/env bash
# Baut cam-instrument.app (macOS). Die App fragt beim ersten Start nach der
# Kamera-Berechtigung. Liegt ONNX Runtime vor (z. B. `brew install onnxruntime`),
# wird sie mit in die App gepackt.
#
#   scripts/macos-bundle.sh            # baut im Release-Modus und packt
#   scripts/macos-bundle.sh --no-build # packt nur das vorhandene Release-Binary
set -euo pipefail

cd "$(dirname "$0")/.."
if [[ "$(uname)" != "Darwin" ]]; then
    echo "Dieses Skript ist nur für macOS." >&2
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
    # Symlinks auflösen, damit die echte Bibliothek kopiert wird.
    cp -L "$ort" "$app/Contents/Frameworks/libonnxruntime.dylib"
    echo "ONNX Runtime eingepackt: $ort"
else
    echo "Hinweis: keine ONNX Runtime gefunden, die App nutzt tract (langsamer)."
    echo "         Mit 'brew install onnxruntime' und erneutem Aufruf wird sie eingepackt."
fi

# Ad-hoc-Signatur, damit macOS die Kamera-Berechtigung der App zuordnet.
codesign --force --deep --sign - "$app"
echo "Fertig: $app"
