//! MCP über stdio (`belegbar mcp`): JSON-RPC 2.0, eine Nachricht (oder ein Batch) je Zeile auf
//! stdin, Antworten je Zeile auf stdout. stdout gehört allein dem Protokoll; alle Meldungen
//! gehen nach stderr. Die Nachrichten bearbeitet derselbe Code wie `POST /mcp` ([`crate::mcp`]).

use crate::{Zustand, dienste, mcp};
use serde_json::Value;
use std::io::{BufRead, Write};
use std::path::PathBuf;

/// Zustand einer stdio-Sitzung: die mit `initialize` ausgehandelte Protokollversion.
#[derive(Debug, Default)]
pub struct Sitzung {
    pub protokoll: Option<String>,
}

/// Bearbeitet eine Zeile; `None` = keine Antwort (Benachrichtigung, Leerzeile).
pub fn zeile(z: &Zustand, sitzung: &mut Sitzung, zeile: &str) -> Option<String> {
    let zeile = zeile.trim();
    if zeile.is_empty() {
        return None;
    }
    let antwort = match serde_json::from_str::<Value>(zeile) {
        Ok(wert) => {
            let antwort = mcp::body(z, &wert, sitzung.protokoll.as_deref())?;
            if wert.get("method").and_then(Value::as_str) == Some("initialize")
                && let Some(v) = antwort.pointer("/result/protocolVersion").and_then(Value::as_str)
            {
                sitzung.protokoll = Some(v.to_string());
            }
            antwort
        }
        Err(e) => mcp::rpc_fehler(&Value::Null, -32700, format!("Parse error: {e}")),
    };
    // kompakt serialisiert: enthält keine Zeilenumbrüche
    Some(serde_json::to_string(&antwort).unwrap_or_else(|e| {
        mcp::rpc_fehler(&Value::Null, -32603, format!("Serialisierung fehlgeschlagen: {e}")).to_string()
    }))
}

/// Liest bis EOF von `eingabe` und schreibt die Antworten nach `ausgabe`.
pub fn bedienen(z: &Zustand, eingabe: impl BufRead, mut ausgabe: impl Write) -> std::io::Result<()> {
    let mut sitzung = Sitzung::default();
    for text in eingabe.lines() {
        if let Some(antwort) = zeile(z, &mut sitzung, &text?) {
            ausgabe.write_all(antwort.as_bytes())?;
            ausgabe.write_all(b"\n")?;
            ausgabe.flush()?;
        }
    }
    Ok(())
}

/// Startet den MCP-Server auf stdin/stdout und läuft bis stdin endet.
pub fn starten(root: PathBuf, commit: bool) -> anyhow::Result<()> {
    let konfig = dienste::konfig(&root).map_err(|e| anyhow::anyhow!(e.meldung))?;
    belegbar_import::regeln::Regelwerk::neu(&konfig).map_err(|e| anyhow::anyhow!("belegbar.toml: {e}"))?;
    eprintln!("Belegbar MCP (stdio) – Firma: {}, Daten: {}", konfig.firma.name, root.display());
    eprintln!("git: {}", crate::git_zeile(&root, commit));
    let z = Zustand::neu(root, commit);
    bedienen(&z, std::io::stdin().lock(), std::io::stdout().lock())?;
    Ok(())
}
