//! Unterschiede der Betriebssysteme an einer Stelle.

use std::path::PathBuf;
use std::process::Command;

/// Ein externes Programm. Unter Windows ohne Konsolenfenster: Die App hat keine Konsole, jeder Aufruf
/// (z. B. von git) würde sonst kurz ein schwarzes Fenster öffnen.
pub fn befehl(programm: &str) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(programm);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        c.creation_flags(CREATE_NO_WINDOW);
    }
    c
}

/// Benutzerverzeichnis (unter Windows ist `HOME` meist nicht gesetzt).
pub fn home() -> Option<PathBuf> {
    std::env::home_dir().filter(|h| !h.as_os_str().is_empty())
}
