#!/usr/bin/env bash
# Sammelt die gebauten Programme als Release-Dateien in dist/. Aufruf: scripts/pakete.sh <rust-ziel>
# Vorher: npm run build (web), cargo build --release -p belegbar, cargo tauri build (crates/app)
set -euo pipefail
ZIEL="$1"
cd "$(dirname "$0")/.."
V="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1 | tr -d '\r')"
N="belegbar-$V-$ZIEL"
mkdir -p dist
TMP="$(mktemp -d)"
trap 'rm -rf "${TMP:?}"' EXIT
mkdir -p "$TMP/$N/beispiel"
cp -R web/dist "$TMP/$N/web"
cp README.md LICENSE "$TMP/$N/"
cp beispiel/belegbar.toml "$TMP/$N/beispiel/"
B=target/release/bundle
case "$ZIEL" in
  *windows*)
    cp target/release/belegbar.exe "$TMP/$N/"
    (cd "$TMP" && 7z a -tzip -bso0 "$N.zip" "$N")
    mv "$TMP/$N.zip" dist/
    cp "$B/nsis/Belegbar_${V}_x64-setup.exe" dist/
    ;;
  *linux*)
    cp target/release/belegbar "$TMP/$N/"
    tar -C "$TMP" -czf "dist/$N.tar.gz" "$N"
    cp "$B/deb/Belegbar_${V}_amd64.deb" "$B/appimage/Belegbar_${V}_amd64.AppImage" dist/
    ;;
  *apple-darwin)
    cp target/release/belegbar "$TMP/$N/"
    tar -C "$TMP" -czf "dist/$N.tar.gz" "$N"
    case "$ZIEL" in aarch64*) A=aarch64 ;; *) A=x64 ;; esac
    codesign --verify --deep --strict "$B/macos/Belegbar.app"
    mkdir "$TMP/dmg"
    cp -R "$B/macos/Belegbar.app" "$TMP/dmg/"
    ln -s /Applications "$TMP/dmg/Programme"
    # hdiutil statt des DMG-Skripts von Tauri: das braucht den Finder und scheitert ohne Anmeldung
    hdiutil create -quiet -volname "Belegbar $V" -srcfolder "$TMP/dmg" -ov -format UDZO "dist/Belegbar_${V}_$A.dmg"
    ;;
esac
ls -l dist
