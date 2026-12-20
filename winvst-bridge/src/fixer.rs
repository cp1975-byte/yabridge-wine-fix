//! Checking Wine and building a yabridge with the editor fix from `yabridge-fix/`.

use crate::config::{find_program, work_dir, yabridge_data_home, Config, KnownConfig, HOST_EXE_NAME};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

/// The fixed editor sources, built into the app so it works without this folder.
pub const FIXED_EDITOR_CPP: &str = include_str!("../../src/wine-host/editor.cpp");
pub const FIXED_EDITOR_H: &str = include_str!("../../src/wine-host/editor.h");
pub const FIX_PATCH: &str = include_str!("../../patches/wine-editor-fix.patch");

/// First Wine release that broke the plugin windows of yabridge 5.1.1 (README.md:596).
pub const FIRST_BROKEN_WINE: (u32, u32) = (9, 22);

pub const HOST_EXPECTED_OUTPUT_PREFIX: &str = "Usage: yabridge-";

#[derive(Debug, Clone, Default)]
pub struct WineInfo {
    pub version_text: Option<String>,
    pub version: Option<(u32, u32)>,
    pub error: Option<String>,
}

impl WineInfo {
    pub fn needs_fix(&self) -> bool {
        self.version.map(|v| v >= FIRST_BROKEN_WINE).unwrap_or(false)
    }
}

pub fn parse_wine_version(text: &str) -> Option<(u32, u32)> {
    let t = text.trim();
    let t = t.strip_prefix("wine-").unwrap_or(t);
    let num: String = t.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    let mut it = num.split('.');
    let major = it.next()?.parse().ok()?;
    let minor = it.next().and_then(|m| m.parse().ok()).unwrap_or(0);
    Some((major, minor))
}

pub fn wine_binary() -> String {
    std::env::var("WINELOADER").unwrap_or_else(|_| "wine".into())
}

pub fn detect_wine() -> WineInfo {
    match Command::new(wine_binary()).arg("--version").env_remove("WAYLAND_DISPLAY").output() {
        Ok(out) => {
            let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
            WineInfo { version: parse_wine_version(&text), version_text: Some(text), error: None }
        }
        Err(e) => WineInfo { error: Some(format!("Wine not found ({}): {e}", wine_binary())), ..Default::default() },
    }
}

#[derive(Debug, Clone)]
pub struct Tool {
    pub name: &'static str,
    pub why: &'static str,
    pub found: Option<PathBuf>,
}

pub fn check_tools() -> Vec<Tool> {
    let t = |name: &'static str, why: &'static str| Tool { name, why, found: find_program(name) };
    vec![
        t("meson", "build system"),
        t("ninja", "runs the compile"),
        t("winegcc", "Wine compiler (wine-stable-dev / wine-staging-dev package)"),
        t("wineg++", "Wine C++ compiler"),
        t("g++", "C++ compiler (GCC 10+)"),
        t("pkg-config", "finds the libraries below"),
        t("git", "downloads yabridge's dependencies on the first build"),
        t("unzip", "opens the source .zip"),
        Tool {
            name: "libxcb1-dev",
            why: "X11 window library headers (meson.build: dependency('xcb'))",
            found: pkg_config_has("xcb"),
        },
        Tool {
            name: "libdbus-1-dev",
            why: "D-Bus headers for desktop notifications (meson.build: dependency('dbus-1'))",
            found: pkg_config_has("dbus-1"),
        },
        Tool {
            name: "wine-*-dev",
            why: "Wine headers (windows.h) — wine-stable-dev or wine-staging-dev",
            found: wine_headers(),
        },
    ]
}

/// Whether the development files of a library are installed, as meson would see them.
fn pkg_config_has(module: &str) -> Option<PathBuf> {
    let ok = Command::new("pkg-config").args(["--exists", module]).status().map(|s| s.success()).unwrap_or(false);
    ok.then(|| PathBuf::from(format!("pkg-config {module}")))
}

/// Wine's headers live next to the real `winegcc` (e.g. /opt/wine-staging/include/wine/windows).
fn wine_headers() -> Option<PathBuf> {
    let winegcc = std::fs::canonicalize(find_program("winegcc")?).ok()?;
    let prefix = winegcc.parent()?.parent()?;
    [prefix.join("include/wine/windows/windows.h"), PathBuf::from("/usr/include/wine/windows/windows.h")]
        .into_iter()
        .find(|p| p.exists())
}

/// A background job whose output the window shows live.
#[derive(Clone, Default)]
pub struct Job {
    pub log: Arc<Mutex<Vec<String>>>,
    pub running: Arc<Mutex<bool>>,
    pub result: Arc<Mutex<Option<bool>>>,
}

impl Job {
    pub fn push(&self, line: impl Into<String>) {
        self.log.lock().unwrap().push(line.into());
    }
    pub fn is_running(&self) -> bool {
        *self.running.lock().unwrap()
    }
}

fn run_logged(job: &Job, dir: &Path, program: &str, args: &[&str]) -> Result<(), String> {
    job.push(format!("$ {} {}", program, args.join(" ")));
    let mut child = Command::new(program)
        .args(args)
        .current_dir(dir)
        .env_remove("WAYLAND_DISPLAY")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Could not run '{program}': {e}"))?;
    let stderr = child.stderr.take().unwrap();
    let job2 = job.clone();
    let t = std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            job2.push(line);
        }
    });
    for line in BufReader::new(child.stdout.take().unwrap()).lines().map_while(Result::ok) {
        job.push(line);
    }
    let _ = t.join();
    let status = child.wait().map_err(|e| e.to_string())?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("'{program}' failed ({status})"))
    }
}

/// Find the folder holding `meson.build` and `src/wine-host/editor.cpp` inside `root`.
pub fn find_source_root(root: &Path) -> Option<PathBuf> {
    let ok = |p: &Path| p.join("meson.build").exists() && p.join("src/wine-host/editor.cpp").exists();
    if ok(root) {
        return Some(root.to_owned());
    }
    fs::read_dir(root).ok()?.filter_map(|e| e.ok()).map(|e| e.path()).find(|p| p.is_dir() && ok(p))
}

/// Unzip (if needed), put the fixed editor files in, build and install. Runs on its own thread.
pub fn start_build(job: Job, source: PathBuf, install: bool) {
    *job.running.lock().unwrap() = true;
    *job.result.lock().unwrap() = None;
    job.log.lock().unwrap().clear();
    std::thread::spawn(move || {
        let r = build_inner(&job, &source, install);
        match &r {
            Ok(()) => job.push("✔ Finished."),
            Err(e) => job.push(format!("✖ {e}")),
        }
        *job.result.lock().unwrap() = Some(r.is_ok());
        *job.running.lock().unwrap() = false;
    });
}

fn build_inner(job: &Job, source: &Path, install: bool) -> Result<(), String> {
    let src_root = if source.is_file() {
        let dest = work_dir().join("source");
        if dest.exists() {
            fs::remove_dir_all(&dest).map_err(|e| e.to_string())?;
        }
        fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
        job.push(format!("Unpacking {} into {}", source.display(), dest.display()));
        run_logged(job, &dest, "unzip", &["-q", &source.to_string_lossy()])?;
        find_source_root(&dest).ok_or("The .zip does not look like yabridge source code (no meson.build).")?
    } else {
        find_source_root(source).ok_or("This folder does not look like yabridge source code (no meson.build).")?
    };
    job.push(format!("Source code in {}", src_root.display()));

    let editor = src_root.join("src/wine-host/editor.cpp");
    let header = src_root.join("src/wine-host/editor.h");
    let current = fs::read_to_string(&editor).map_err(|e| e.to_string())?;
    if current.contains("WINE-FIX") {
        job.push("The fix was already applied.");
    } else {
        fs::copy(&editor, editor.with_extension("cpp.orig")).map_err(|e| e.to_string())?;
        fs::copy(&header, header.with_extension("h.orig")).map_err(|e| e.to_string())?;
        fs::write(&editor, FIXED_EDITOR_CPP).map_err(|e| e.to_string())?;
        fs::write(&header, FIXED_EDITOR_H).map_err(|e| e.to_string())?;
        job.push("Window fix applied (originals kept as .orig).");
    }

    let missing: Vec<_> = check_tools().into_iter().filter(|t| t.found.is_none() && t.name != "unzip").collect();
    if !missing.is_empty() {
        let names: Vec<_> = missing.iter().map(|t| t.name).collect();
        return Err(format!(
            "Missing build tools: {}. The fixed source code is in {} — install them and press the button again.",
            names.join(", "),
            src_root.display()
        ));
    }

    let build_dir = src_root.join("build");
    if !build_dir.join("build.ninja").exists() {
        run_logged(
            job,
            &src_root,
            "meson",
            &["setup", "build", "--buildtype=release", "--cross-file=cross-wine.conf", "--unity=on", "--unity-size=1000"],
        )?;
    }
    run_logged(job, &src_root, "ninja", &["-C", "build"])?;

    if install {
        let dest = yabridge_data_home();
        fs::create_dir_all(&dest).map_err(|e| e.to_string())?;
        let mut copied = 0;
        for entry in fs::read_dir(&build_dir).map_err(|e| e.to_string())?.filter_map(|e| e.ok()) {
            let name = entry.file_name().to_string_lossy().into_owned();
            let wanted = (name.starts_with("libyabridge") && name.ends_with(".so")) || name.starts_with("yabridge-host");
            if wanted && entry.path().is_file() {
                fs::copy(entry.path(), dest.join(&name)).map_err(|e| format!("{name}: {e}"))?;
                copied += 1;
                job.push(format!("Installed {}", dest.join(&name).display()));
            }
        }
        if copied == 0 {
            return Err("The build did not produce the expected files.".into());
        }
        job.push("Now press 'Set up plugins' to update the copies your DAW uses.");
    }
    Ok(())
}

/// Same check as the command line tool: run the host once and look for its usage line.
pub fn verify_host(config: &mut Config) -> Result<String, String> {
    let files = config.files();
    let host = files.host_exe.clone().ok_or(format!("{HOST_EXE_NAME} not found"))?;
    let wine = detect_wine();
    let out = Command::new(&host)
        .env_remove("WAYLAND_DISPLAY")
        .output()
        .map_err(|e| format!("Could not run '{}': {e}", host.display()))?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    let mut last_error = None;
    for line in stderr.lines() {
        if line.starts_with(HOST_EXPECTED_OUTPUT_PREFIX) {
            if let (Some(v), Some(so)) = (wine.version_text.clone(), files.host_exe_so.as_ref()) {
                if let Ok(h) = crate::sync::hash_file(so) {
                    config.last_known_config = Some(KnownConfig { wine_version: v, yabridge_host_hash: h });
                    let _ = config.write();
                }
            }
            return Ok("yabridge starts correctly with this Wine.".into());
        }
        if line.get(5..10) != Some("fixme") {
            last_error = Some(line.to_string());
        }
    }
    Err(format!(
        "Wine reported an error: {}",
        last_error.unwrap_or_else(|| "<no output>".into())
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn versions() {
        assert_eq!(parse_wine_version("wine-10.5 (Staging)"), Some((10, 5)));
        assert_eq!(parse_wine_version("wine-9.21"), Some((9, 21)));
        assert!(WineInfo { version: Some((9, 22)), ..Default::default() }.needs_fix());
        assert!(!WineInfo { version: Some((9, 21)), ..Default::default() }.needs_fix());
    }
    #[test]
    fn fix_is_embedded() {
        assert!(FIXED_EDITOR_CPP.contains("sync_wine_window_config"));
        assert!(FIX_PATCH.contains("+++ b/src/wine-host/editor.cpp"));
    }
}

#[cfg(test)]
mod apply_tests {
    use super::*;

    #[test]
    fn applies_fix_to_a_source_folder() {
        let root = std::env::temp_dir().join(format!("winvst-fix-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let wh = root.join("yabridge-master/src/wine-host");
        fs::create_dir_all(&wh).unwrap();
        fs::write(root.join("yabridge-master/meson.build"), "project('x')").unwrap();
        fs::write(wh.join("editor.cpp"), "// original").unwrap();
        fs::write(wh.join("editor.h"), "// original").unwrap();
        let job = Job::default();
        let r = build_inner(&job, &root, false);
        let applied = fs::read_to_string(wh.join("editor.cpp")).unwrap();
        assert!(applied.contains("WINE-FIX"));
        assert_eq!(fs::read_to_string(wh.join("editor.cpp.orig")).unwrap(), "// original");
        if find_program("meson").is_none() {
            assert!(r.unwrap_err().contains("meson"));
        }
        // running it again must not overwrite the saved original
        let _ = build_inner(&job, &root, false);
        assert_eq!(fs::read_to_string(wh.join("editor.cpp.orig")).unwrap(), "// original");
        let _ = fs::remove_dir_all(&root);
    }
}

/// Text that only the fixed editor code contains (from `Editor::retrack_ancestor_windows`).
pub const FIX_MARKER: &[u8] = b"Could not track the editor's ancestor windows";

/// Whether the installed `yabridge-host.exe.so` was built with the window fix.
pub fn installed_has_fix(files: &crate::config::YabridgeFiles) -> bool {
    files
        .host_exe_so
        .as_ref()
        .and_then(|p| fs::read(p).ok())
        .map(|b| b.windows(FIX_MARKER.len()).any(|w| w == FIX_MARKER))
        .unwrap_or(false)
}
