//! Helpers that keep plugin displays (step lights, meters, playheads) in time
//! with the audio in REAPER.
//!
//! Measured on 2026-12-23 with the Roland Cloud TR-808 VST3 in REAPER 7.86 on
//! PipeWire (see `test-reaper/` and MECHANICS.md, section D):
//! - REAPER's anticipative FX processing renders plugins ahead of time, so the
//!   step light ran about 310 ms ahead of the sound. "Prevent anticipative FX"
//!   on the track brings that down to the audio latency.
//! - Through PipeWire's PulseAudio layer REAPER got about 155 ms of latency and
//!   processed audio only about 12 times per second, so the plugin's position
//!   moved in jumps and about 1 in 5 steps was never drawn. With
//!   `PULSE_LATENCY_MSEC=15` that became 86 ms, about 29 updates per second,
//!   no skipped steps, and the light within about 30 ms of the sound.

use std::fs;
use std::path::{Path, PathBuf};

use crate::config;

/// The latency asked from PipeWire/PulseAudio by the low-latency launcher.
pub const LOW_LATENCY_MSEC: u32 = 15;

/// File name of the launcher this app creates.
pub const LAUNCHER_FILE_NAME: &str = "reaper-low-latency.desktop";

/// Where REAPER is installed, if it can be found.
pub fn find_reaper() -> Option<PathBuf> {
    let home = config::home();
    let candidates = [
        PathBuf::from("/opt/REAPER/reaper"),
        home.join("opt/REAPER/reaper"),
        home.join(".local/opt/REAPER/reaper"),
        home.join("REAPER/reaper"),
    ];
    if let Some(found) = candidates.into_iter().find(|p| p.is_file()) {
        return Some(found);
    }
    // `/usr/local/bin/reaper` is usually a symlink to the real binary
    config::find_program("reaper").map(|p| p.canonicalize().unwrap_or(p))
}

/// Where the low-latency launcher goes (shows up in the app menu).
pub fn launcher_path() -> PathBuf {
    let data = match std::env::var("XDG_DATA_HOME") {
        Ok(v) if !v.is_empty() && Path::new(&v).is_absolute() => PathBuf::from(v),
        _ => config::home().join(".local/share"),
    };
    data.join("applications").join(LAUNCHER_FILE_NAME)
}

/// The contents of the launcher for the REAPER binary at `reaper`.
pub fn launcher_contents(reaper: &Path) -> String {
    let quoted = reaper.display().to_string().replace('\\', "\\\\").replace('"', "\\\"");
    format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name=REAPER (low latency)\n\
         Comment=REAPER with {LOW_LATENCY_MSEC} ms audio latency, so plugin displays stay in time with the sound\n\
         Exec=env PULSE_LATENCY_MSEC={LOW_LATENCY_MSEC} \"{quoted}\" %F\n\
         Icon=cockos-reaper\n\
         Terminal=false\n\
         Categories=AudioVideo;Audio;Midi;\n\
         MimeType=application/x-reaper-project;\n\
         StartupWMClass=REAPER\n"
    )
}

/// Write the launcher. Returns where it was written.
pub fn create_low_latency_launcher(reaper: &Path) -> Result<PathBuf, String> {
    write_launcher(&launcher_path(), reaper)
}

fn write_launcher(path: &Path, reaper: &Path) -> Result<PathBuf, String> {
    let path = path.to_path_buf();
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    }
    fs::write(&path, launcher_contents(reaper)).map_err(|e| format!("Could not write {}: {e}", path.display()))?;
    Ok(path)
}

/// Remove the launcher again.
pub fn remove_low_latency_launcher() -> Result<(), String> {
    remove_launcher(&launcher_path())
}

fn remove_launcher(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("Could not remove {}: {e}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launcher_sets_latency_and_quotes_path() {
        let text = launcher_contents(Path::new("/opt/My \"REAPER\"/reaper"));
        assert!(text.starts_with("[Desktop Entry]\n"));
        assert!(text.contains("Exec=env PULSE_LATENCY_MSEC=15 \"/opt/My \\\"REAPER\\\"/reaper\" %F\n"));
        assert!(text.contains("Name=REAPER (low latency)\n"));
    }

    #[test]
    fn launcher_is_written_and_removed() {
        let dir = std::env::temp_dir().join(format!("winvst-daw-test-{}", std::process::id()));
        let path = dir.join("applications").join(LAUNCHER_FILE_NAME);
        let written = write_launcher(&path, Path::new("/opt/REAPER/reaper")).unwrap();
        assert_eq!(written, path);
        assert!(fs::read_to_string(&written).unwrap().contains("PULSE_LATENCY_MSEC=15"));
        remove_launcher(&path).unwrap();
        assert!(!written.exists());
        // Removing a launcher that isn't there is fine
        remove_launcher(&path).unwrap();
        let _ = fs::remove_dir_all(dir);
    }
}
