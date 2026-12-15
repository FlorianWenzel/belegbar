#!/usr/bin/env bash
# Baut das signierte Release-APK (arm64) nach dist/<version>/.
# Schlüssel: ~/.android/belegbar-release.jks, Passwort im macOS-Schlüsselbund (belegbar-android-keystore).
# Updates lassen sich nur installieren, wenn sie mit demselben Schlüssel signiert sind.
set -euo pipefail
export JAVA_HOME="${JAVA_HOME:-/opt/homebrew/opt/openjdk@17}"
export ANDROID_HOME="${ANDROID_HOME:-/opt/homebrew/share/android-commandlinetools}"
export NDK_HOME="${NDK_HOME:-$(ls -d "$ANDROID_HOME"/ndk/* | sort -V | tail -1)}"
export PATH="$JAVA_HOME/bin:$PATH"
RANLIB_aarch64_linux_android="$(ls "$NDK_HOME"/toolchains/llvm/prebuilt/*/bin/llvm-ranlib | head -1)"
export RANLIB_aarch64_linux_android
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)"
ZIEL="$ROOT/dist/$VERSION/belegbar-$VERSION-android-arm64.apk"
mkdir -p "$(dirname "$ZIEL")"
(cd "$ROOT/web" && npm run build)
cd "$ROOT/crates/app"
cargo tauri android build --apk --ci --target aarch64
BT="$(ls -d "$ANDROID_HOME"/build-tools/* | sort -V | tail -1)"
TMP="$(mktemp -d)"
trap 'rm -r "$TMP"' EXIT
"$BT/zipalign" -f -p 4 gen/android/app/build/outputs/apk/universal/release/app-universal-release-unsigned.apk "$TMP/a.apk"
# Passwort über die Umgebung statt als Argument (Argumente sind für andere Prozesse sichtbar)
KS_PW="$(security find-generic-password -a belegbar -s belegbar-android-keystore -w)"
export KS_PW
"$BT/apksigner" sign --ks "${KEYSTORE:-$HOME/.android/belegbar-release.jks}" --ks-key-alias belegbar --ks-pass env:KS_PW --key-pass env:KS_PW --out "$ZIEL" "$TMP/a.apk"
rm -f "$ZIEL.idsig"
"$BT/apksigner" verify --print-certs "$ZIEL" | grep -E 'SHA-256'
ls -lh "$ZIEL"
