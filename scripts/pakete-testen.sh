#!/usr/bin/env bash
# Probiert die fertigen Pakete aus dist/ aus: Kommandozeile entpacken und benutzen, App installieren
# und starten. Aufruf: scripts/pakete-testen.sh <rust-ziel>
set -euo pipefail
ZIEL="$1"
cd "$(dirname "$0")/.."
WURZEL="$PWD"
TMP="$(mktemp -d)"
PIDS=()
aufraeumen() {
  for p in "${PIDS[@]:-}"; do [ -n "$p" ] && kill "$p" 2>/dev/null || true; done
  [ -n "${VOL:-}" ] && hdiutil detach -quiet "$VOL" || true
}
trap aufraeumen EXIT
fehler() { echo "FEHLER: $*" >&2; exit 1; }

# wartet, bis die Adresse antwortet, und prüft den HTTP-Status
erwarte() { # <url> <status> <sekunden>
  local c=000
  for _ in $(seq 1 "$3"); do
    c="$(curl -s -m 3 -o /dev/null -w '%{http_code}' "$1" || true)"
    [ "$c" = "$2" ] && { echo "ok  $1 → $c"; return; }
    sleep 1
  done
  fehler "$1 → $c statt $2"
}

echo "=== Kommandozeile"
case "$ZIEL" in
  *windows*) 7z x -bso0 -o"$TMP" dist/belegbar-*-"$ZIEL".zip; EXE=.exe ;;
  *) tar -C "$TMP" -xzf dist/belegbar-*-"$ZIEL".tar.gz; EXE= ;;
esac
CLI="$(echo "$TMP"/belegbar-*)/belegbar$EXE"
"$CLI" --version
cp -R testdaten "$TMP/daten"
AUS="$("$CLI" --daten "$TMP/daten" pruefen || true)"
echo "$AUS"
echo "$AUS" | grep -q ' 0 Fehler' || fehler "pruefen meldet Fehler"
"$CLI" --daten "$TMP/daten" serve --port 18461 >"$TMP/serve.log" 2>&1 &
PIDS+=($!)
erwarte http://127.0.0.1:18461/api/status 200 20
erwarte http://127.0.0.1:18461/journal 200 5
erwarte http://127.0.0.1:18461/belege/bank/2026/Kontoauszug_2026-01_FYRST.pdf 200 5

echo "=== Desktop-App"
case "$ZIEL" in
  *windows*)
    SETUP="$(cygpath -w "$(ls "$WURZEL"/dist/*-setup.exe)")"
    powershell -NoProfile -Command "\$p = Start-Process -FilePath '$SETUP' -ArgumentList '/S' -Wait -PassThru; exit \$p.ExitCode"
    APP="$(cygpath "$LOCALAPPDATA")/Belegbar/belegbar-app.exe"
    ;;
  *linux*)
    sudo apt-get install -y "$WURZEL"/dist/*.deb
    APP="xvfb-run -a belegbar-app"
    ;;
  *)
    VOL="$(hdiutil attach -nobrowse -readonly dist/Belegbar_*.dmg | grep -oE '/Volumes/.*')"
    APP="$VOL/Belegbar.app/Contents/MacOS/belegbar-app"
    codesign --verify --deep --strict "$VOL/Belegbar.app"
    ;;
esac
case "$ZIEL" in *linux*) $APP >"$TMP/app.log" 2>&1 & ;; *) "$APP" >"$TMP/app.log" 2>&1 & ;; esac
PIDS+=($!)
# die App verlangt ihr Zugriffstoken (401); die Oberfläche selbst wird ausgeliefert
erwarte http://127.0.0.1:7347/api/app/zustand 401 60 || { cat "$TMP/app.log"; exit 1; }
erwarte http://127.0.0.1:7347/ 200 5
cat "$TMP/app.log"

if [[ "$ZIEL" == *linux* ]]; then
  kill "${PIDS[-1]}" 2>/dev/null || true; pkill belegbar-app || true; sleep 2
  echo "=== AppImage"
  chmod +x dist/*.AppImage
  APPIMAGE_EXTRACT_AND_RUN=1 xvfb-run -a dist/*.AppImage >"$TMP/appimage.log" 2>&1 &
  PIDS+=($!)
  erwarte http://127.0.0.1:7347/api/app/zustand 401 60
  pkill belegbar-app || true
fi
echo "Alles in Ordnung."
