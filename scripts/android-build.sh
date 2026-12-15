#!/usr/bin/env bash
# Baut die Android-App (Debug-APK, mit dem Debug-Keystore signiert) und installiert sie optional.
#
#   scripts/android-build.sh                 # APK für arm64 bauen
#   scripts/android-build.sh --install       # zusätzlich per adb auf Gerät/Emulator installieren und starten
#   ZIELE="aarch64 x86_64" scripts/android-build.sh   # weitere ABIs (aarch64, armv7, i686, x86_64)
#
# Voraussetzungen (einmalig): Android-SDK mit NDK, JDK 17, Rust-Ziele
#   rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android i686-linux-android
#   cargo install tauri-cli --locked --version "^2"
# Die Pfade unten passen zu Homebrew (openjdk@17, android-commandlinetools); anderswo vorher setzen.
set -euo pipefail

export JAVA_HOME="${JAVA_HOME:-/opt/homebrew/opt/openjdk@17}"
export ANDROID_HOME="${ANDROID_HOME:-/opt/homebrew/share/android-commandlinetools}"
if [ -z "${NDK_HOME:-}" ]; then
  NDK_HOME="$(ls -d "$ANDROID_HOME"/ndk/* 2>/dev/null | sort -V | tail -1)"
  export NDK_HOME
fi
export PATH="$JAVA_HOME/bin:$ANDROID_HOME/platform-tools:$ANDROID_HOME/emulator:$PATH"
# openssl-src (für libssh2/libgit2) sucht sonst „<ziel>-ranlib", das es seit NDK r23 nicht mehr gibt
RANLIB_NDK="$(ls "$NDK_HOME"/toolchains/llvm/prebuilt/*/bin/llvm-ranlib | head -1)"
for z in aarch64_linux_android armv7_linux_androideabi i686_linux_android x86_64_linux_android; do
  export "RANLIB_$z=$RANLIB_NDK"
done

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ZIELE="${ZIELE:-aarch64}"
INSTALL=0
[ "${1:-}" = "--install" ] && INSTALL=1

echo "JAVA_HOME=$JAVA_HOME"
echo "ANDROID_HOME=$ANDROID_HOME"
echo "NDK_HOME=$NDK_HOME"

# Oberfläche bauen (wird in die App eingebettet)
(cd "$ROOT/web" && { [ -d node_modules ] || npm install; } && npm run build)

cd "$ROOT/crates/app"
# gen/android ist Teil des Repositorys (angepasst: compile/targetSdk 36, network_security_config
# für 127.0.0.1). Nur wenn es fehlt, neu erzeugen – dann die Anpassungen erneut vornehmen.
if [ ! -d gen/android ]; then
  cargo tauri android init --ci
  echo "Achtung: gen/android neu erzeugt – network_security_config und SDK-Versionen prüfen (README, Android)" >&2
fi

# shellcheck disable=SC2086
cargo tauri android build --debug --apk --ci --target $ZIELE

APK="$(ls -t gen/android/app/build/outputs/apk/universal/debug/*.apk 2>/dev/null | head -1 || true)"
[ -z "$APK" ] && APK="$(find gen/android/app/build/outputs/apk -name '*.apk' -print | head -1)"
echo "APK: $ROOT/crates/app/$APK ($(du -h "$APK" | cut -f1))"

if [ "$INSTALL" = 1 ]; then
  adb install -r "$APK"
  adb shell am start -n dev.belegbar.app/.MainActivity
fi
