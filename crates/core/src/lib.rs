//! Kern von Belegbar: liest Journale im Beancount-Format und prüft sie.
//!
//! Unterstützt wird bewusst nur die Teilmenge, die eine Euro-Buchhaltung ohne
//! Bestände, Wertpapiere oder Fremdwährungen braucht: `option`, `include` (mit Glob),
//! `open`, Buchungen (`*`/`!`) mit Metadaten, `balance` und `document`.
//! Die Dateien bleiben dadurch mit Beancount/Fava kompatibel und können dort
//! unabhängig gegengeprüft werden.

pub mod belege;
pub mod fristen;
pub mod git;
pub mod klaerung;
pub mod konfig;
pub mod ledger;
pub mod model;
pub mod parse;
pub mod sprache;
pub mod system;
pub mod ustva;

pub use konfig::{Firma, Konfig, Konten};
pub use ledger::{Fehler, Ledger};
pub use model::*;
pub use sprache::{Sprache, Text};
