//! Setting plugins up so a Linux DAW can load them (MECHANICS.md section B, "sync").

use crate::config::{clap_home, vst2_home, vst3_home, Config, Vst2Location, YabridgeFiles};
use crate::scan::{self, file_type, NativeFile, Plugin};
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::hash::Hasher;
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

#[derive(Debug, Clone, Copy, Default)]
pub struct SyncOptions {
    pub force: bool,
    pub prune: bool,
}

#[derive(Debug, Default, Clone)]
pub struct SyncReport {
    pub lines: Vec<String>,
    pub managed: usize,
    pub new: usize,
    pub skipped: usize,
    pub orphans: Vec<PathBuf>,
    pub ok: bool,
}

pub fn hash_file(p: &Path) -> Result<i64, String> {
    let bytes = fs::read(p).map_err(|e| format!("Could not read '{}': {e}", p.display()))?;
    let mut h = DefaultHasher::new();
    h.write(&bytes);
    Ok(h.finish() as i64)
}

pub fn normalize_path(path: &Path) -> PathBuf {
    for prefix in path.ancestors() {
        if let Ok(n) = fs::canonicalize(prefix) {
            return n.join(path.strip_prefix(prefix).unwrap());
        }
    }
    path.to_owned()
}

enum Method {
    Copy,
    Symlink,
}

fn mkdirs(p: &Path) -> Result<(), String> {
    fs::create_dir_all(p).map_err(|e| format!("Could not create '{}': {e}", p.display()))
}

/// Returns `true` when a new file was written.
fn install_file(force: bool, method: Method, from: &Path, from_hash: Option<i64>, to: &Path) -> Result<bool, String> {
    if let Ok(meta) = fs::symlink_metadata(to) {
        if !force {
            match method {
                Method::Copy => {
                    if let Some(h) = from_hash {
                        if meta.file_type().is_file() && hash_file(to)? == h {
                            return Ok(false);
                        }
                    }
                }
                Method::Symlink => {
                    if meta.file_type().is_symlink() && fs::read_link(to).ok().as_deref() == Some(from) {
                        return Ok(false);
                    }
                }
            }
        }
        if meta.is_dir() && !meta.file_type().is_symlink() {
            fs::remove_dir_all(to)
        } else {
            fs::remove_file(to)
        }
        .map_err(|e| format!("Could not delete '{}': {e}", to.display()))?;
    }
    match method {
        Method::Copy => fs::copy(from, to).map(|_| ()),
        Method::Symlink => std::os::unix::fs::symlink(from, to),
    }
    .map_err(|e| format!("Could not create '{}': {e}", to.display()))?;
    Ok(true)
}

// ---- VST3 moduleinfo.json: rewrite class IDs from the Windows (COM) byte order -------------

/// moduleinfo.json is JSON5-ish: drop comments and trailing commas so a strict parser reads it.
pub fn relax_json(src: &str) -> String {
    let c: Vec<char> = src.chars().collect();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    let mut in_str = false;
    while i < c.len() {
        let ch = c[i];
        if in_str {
            out.push(ch);
            if ch == '\\' && i + 1 < c.len() {
                out.push(c[i + 1]);
                i += 2;
                continue;
            }
            if ch == '"' {
                in_str = false;
            }
            i += 1;
            continue;
        }
        match ch {
            '"' => {
                in_str = true;
                out.push(ch);
                i += 1;
            }
            '/' if c.get(i + 1) == Some(&'/') => {
                while i < c.len() && c[i] != '\n' {
                    i += 1;
                }
            }
            '/' if c.get(i + 1) == Some(&'*') => {
                i += 2;
                while i + 1 < c.len() && !(c[i] == '*' && c[i + 1] == '/') {
                    i += 1;
                }
                i += 2;
            }
            ',' => {
                let mut j = i + 1;
                while j < c.len() && c[j].is_whitespace() {
                    j += 1;
                }
                if !matches!(c.get(j), Some('}') | Some(']')) {
                    out.push(',');
                }
                i += 1;
            }
            _ => {
                out.push(ch);
                i += 1;
            }
        }
    }
    out
}

pub fn rewrite_uid(hex: &str) -> Result<String, String> {
    if hex.len() != 32 {
        return Err(format!("UID has the wrong length: {hex:?}"));
    }
    let mut old = [0u8; 16];
    for (i, b) in old.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).map_err(|_| format!("Invalid UID: {hex:?}"))?;
    }
    let mut new = old;
    new[0] = old[3];
    new[1] = old[2];
    new[2] = old[1];
    new[3] = old[0];
    new[4] = old[5];
    new[5] = old[4];
    new[6] = old[7];
    new[7] = old[6];
    Ok(new.iter().map(|b| format!("{b:02X}")).collect())
}

pub fn rewrite_moduleinfo(src: &str) -> Result<String, String> {
    let mut v: serde_json::Value =
        serde_json::from_str(&relax_json(src)).map_err(|e| format!("Invalid JSON: {e}"))?;
    let fix = |s: &mut serde_json::Value| -> Result<(), String> {
        if let Some(text) = s.as_str() {
            *s = serde_json::Value::String(rewrite_uid(text)?);
        }
        Ok(())
    };
    if let Some(classes) = v.get_mut("Classes").and_then(|c| c.as_array_mut()) {
        for class in classes {
            if let Some(cid) = class.get_mut("CID") {
                fix(cid)?;
            }
        }
    }
    if let Some(maps) = v.get_mut("Compatibility").and_then(|c| c.as_array_mut()) {
        for m in maps {
            if let Some(n) = m.get_mut("New") {
                fix(n)?;
            }
            if let Some(olds) = m.get_mut("Old").and_then(|o| o.as_array_mut()) {
                for o in olds {
                    fix(o)?;
                }
            }
        }
    }
    serde_json::to_string_pretty(&v).map_err(|e| e.to_string())
}

// ---- the sync itself --------------------------------------------------------------------------

pub fn do_sync(config: &Config, files: &YabridgeFiles, options: SyncOptions) -> SyncReport {
    let mut report = SyncReport::default();
    match sync_inner(config, files, options, &mut report) {
        Ok(()) => report.ok = true,
        Err(e) => {
            report.lines.push(format!("ERROR: {e}"));
            report.ok = false;
        }
    }
    report
}

fn sync_inner(config: &Config, files: &YabridgeFiles, options: SyncOptions, rep: &mut SyncReport) -> Result<(), String> {
    let (vst2_loader, _) = files.vst2_chainloader.clone().ok_or_else(|| {
        "yabridge is not installed (libyabridge-chainloader-vst2.so not found). Install it or use the 'Fix for new Wine' tab.".to_string()
    })?;
    let vst2_hash = hash_file(&vst2_loader)?;
    let vst3_hash = files.vst3_chainloader.as_ref().map(|(p, _)| hash_file(p)).transpose()?;
    let clap_hash = files.clap_chainloader.as_ref().map(|(p, _)| hash_file(p)).transpose()?;

    rep.lines.push("Setting up plugins using:".into());
    rep.lines.push(format!("  {}", vst2_loader.display()));
    for (p, _) in files.vst3_chainloader.iter().chain(files.clap_chainloader.iter()) {
        rep.lines.push(format!("  {}", p.display()));
    }

    let (h2, h3, hc) = (vst2_home(), vst3_home(), clap_home());
    for home in [&h2, &h3, &hc] {
        if let Ok(canon) = fs::canonicalize(home) {
            if &canon != home {
                for d in &config.plugin_dirs {
                    if fs::canonicalize(d).map(|c| c.starts_with(&canon)).unwrap_or(false) {
                        return Err(format!(
                            "'{}' is a symlink to '{}', which is inside the plugin folder '{}'. Stopped so nothing gets damaged.",
                            home.display(), canon.display(), d.display()
                        ));
                    }
                }
            }
        }
    }

    let results = scan::search_all(config);
    let mut managed: HashSet<PathBuf> = HashSet::new();
    let mut new: HashSet<PathBuf> = HashSet::new();
    let mut orphans: Vec<NativeFile> = Vec::new();
    let mut known_vst2: HashSet<PathBuf> = HashSet::new();
    let mut known_vst3: HashMap<PathBuf, HashSet<PathBuf>> = HashMap::new();
    let mut known_clap: HashSet<PathBuf> = HashSet::new();

    for (_dir, res) in &results {
        orphans.extend(res.vst2_inline_orphans(config));
        rep.skipped += res.skipped_files.len();
        rep.lines.extend(res.warnings.iter().cloned());

        for plugin in &res.plugins {
            match plugin {
                Plugin::Vst2 { path, .. } => match config.vst2_location {
                    Vst2Location::Centralized => {
                        let native = plugin.vst2_centralized_native().unwrap();
                        let windows = plugin.vst2_centralized_windows().unwrap();
                        let mut is_new = known_vst2.insert(native.clone());
                        is_new |= known_vst2.insert(windows.clone());
                        if !is_new {
                            rep.lines.push(format!("WARNING: '{}' is already provided by another folder, skipped", windows.display()));
                            continue;
                        }
                        mkdirs(native.parent().unwrap())?;
                        let norm = normalize_path(&native);
                        if install_file(options.force, Method::Copy, &vst2_loader, Some(vst2_hash), &native)? {
                            new.insert(norm.clone());
                        }
                        managed.insert(norm);
                        install_file(true, Method::Symlink, path, None, &windows)?;
                    }
                    Vst2Location::Inline => {
                        let target = plugin.vst2_inline_native().unwrap();
                        let norm = normalize_path(&target);
                        if install_file(options.force, Method::Copy, &vst2_loader, Some(vst2_hash), &target)? {
                            new.insert(norm.clone());
                        }
                        managed.insert(norm);
                    }
                },
                Plugin::Vst3 { arch, .. } => {
                    let (Some((loader, _)), Some(hash)) = (&files.vst3_chainloader, vst3_hash) else { continue };
                    let bundle = plugin.vst3_bundle_home().unwrap();
                    let native = plugin.vst3_native_module(Some(files)).unwrap();
                    let windows = plugin.vst3_windows_module().unwrap();
                    let bundle_files = known_vst3.entry(bundle.clone()).or_default();
                    if bundle_files.contains(&windows) {
                        rep.lines.push(format!(
                            "WARNING: the {} version of '{}' is already provided by another folder, skipped",
                            arch.label(),
                            bundle.display()
                        ));
                        continue;
                    }
                    mkdirs(native.parent().unwrap())?;
                    let norm = normalize_path(&native);
                    if install_file(options.force, Method::Copy, loader, Some(hash), &native)? {
                        new.insert(norm.clone());
                    }
                    managed.insert(norm);
                    bundle_files.insert(native);

                    mkdirs(windows.parent().unwrap())?;
                    install_file(true, Method::Symlink, &plugin.vst3_original_module().unwrap(), None, &windows)?;
                    bundle_files.insert(windows);

                    if let Some(res_dir) = plugin.vst3_original_resources() {
                        let target = bundle.join("Contents/Resources");
                        install_file(false, Method::Symlink, &res_dir, None, &target)?;
                        bundle_files.insert(target);
                    }
                    if let Some(info) = plugin.vst3_original_moduleinfo() {
                        let target = bundle.join("Contents/moduleinfo.json");
                        let result = fs::read_to_string(&info)
                            .map_err(|e| e.to_string())
                            .and_then(|s| rewrite_moduleinfo(&s))
                            .and_then(|s| fs::write(&target, s).map_err(|e| e.to_string()));
                        match result {
                            Ok(()) => {
                                bundle_files.insert(target);
                            }
                            Err(e) => rep.lines.push(format!("Erro a converter '{}': {e}", info.display())),
                        }
                    }
                }
                Plugin::Clap { path, .. } => {
                    let (Some((loader, _)), Some(hash)) = (&files.clap_chainloader, clap_hash) else { continue };
                    let native = plugin.clap_native().unwrap();
                    let windows = plugin.clap_windows().unwrap();
                    let mut is_new = known_clap.insert(native.clone());
                    is_new |= known_clap.insert(windows.clone());
                    if !is_new {
                        rep.lines.push(format!("WARNING: '{}' is already provided by another folder, skipped", windows.display()));
                        continue;
                    }
                    mkdirs(native.parent().unwrap())?;
                    let norm = normalize_path(&native);
                    if install_file(options.force, Method::Copy, loader, Some(hash), &native)? {
                        new.insert(norm.clone());
                    }
                    managed.insert(norm);
                    install_file(true, Method::Symlink, path, None, &windows)?;
                }
            }
        }
    }

    // Leftover files in the central folders
    let walk_files = |home: &Path, exts: &'static [&'static str]| -> Vec<PathBuf> {
        WalkDir::new(home)
            .follow_links(true)
            .same_file_system(true)
            .into_iter()
            .filter_map(|e| match e {
                Ok(e) => Some(e.path().to_owned()),
                Err(err) => err.path().map(|p| p.to_owned()),
            })
            .filter(|p| !p.is_dir() && p.extension().and_then(|e| e.to_str()).map(|e| exts.contains(&e)).unwrap_or(false))
            .collect()
    };
    for p in walk_files(&h2, &["dll", "so"]) {
        if !known_vst2.contains(&p) {
            orphans.extend(file_type(p));
        }
    }
    for p in walk_files(&hc, &["clap", "clap-win", "so"]) {
        if !known_clap.contains(&p) {
            orphans.extend(file_type(p));
        }
    }
    let bundles: Vec<PathBuf> = WalkDir::new(&h3)
        .follow_links(true)
        .same_file_system(true)
        .into_iter()
        .filter_entry(|e| e.file_type().is_dir())
        .filter_map(|e| e.ok().map(|e| e.path().to_owned()))
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("vst3"))
        .collect();
    for bundle in bundles {
        match known_vst3.get(&bundle) {
            None => orphans.push(NativeFile::Directory(bundle)),
            Some(known) => {
                for e in WalkDir::new(&bundle).follow_links(false).into_iter().filter_map(|e| e.ok()) {
                    let p = e.path().to_owned();
                    let is_known = known.contains(&p);
                    match file_type(p) {
                        Some(NativeFile::Directory(_)) | None => {}
                        Some(f) if !is_known => orphans.push(f),
                        _ => {}
                    }
                }
            }
        }
    }

    if !orphans.is_empty() {
        orphans.sort_by(|a, b| b.path().cmp(a.path()));
        orphans.dedup();
        rep.lines.push(if options.prune {
            format!("Removing {} leftover file(s):", orphans.len())
        } else {
            format!("Found {} leftover file(s) (tick 'Remove leftovers' to delete them):", orphans.len())
        });
        for f in &orphans {
            rep.lines.push(format!("  - {}", f.path().display()));
            if options.prune {
                let r = match f {
                    NativeFile::Directory(p) => fs::remove_dir_all(p),
                    NativeFile::Regular(p) | NativeFile::Symlink(p) => fs::remove_file(p),
                };
                if let Err(e) = r {
                    rep.lines.push(format!("    could not delete: {e}"));
                }
                let mut parent = f.path().parent();
                while let Some(dir) = parent.and_then(|d| fs::remove_dir(d).ok().map(|_| d)) {
                    parent = dir.parent();
                }
            }
        }
        rep.orphans = orphans.into_iter().map(|f| f.path().to_owned()).collect();
    }

    rep.managed = managed.len();
    rep.new = new.len();
    rep.lines.push(format!(
        "Done: {} plugins set up ({} new), {} non-plugin .dll files skipped.",
        rep.managed, rep.new, rep.skipped
    ));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uid_byte_order() {
        assert_eq!(rewrite_uid("00112233445566778899AABBCCDDEEFF").unwrap(), "33221100554477668899AABBCCDDEEFF");
    }

    #[test]
    fn json5ish() {
        let src = "{ // c\n \"Classes\": [ {\"CID\": \"00112233445566778899AABBCCDDEEFF\", }, ], }";
        let out = rewrite_moduleinfo(src).unwrap();
        assert!(out.contains("33221100554477668899AABBCCDDEEFF"));
    }
}

#[cfg(test)]
mod end_to_end {
    use super::*;
    use crate::config::{Config, Vst2Location};

    fn fake_elf() -> Vec<u8> {
        let mut b = vec![0u8; 64];
        b[0..4].copy_from_slice(b"\x7fELF");
        b[5] = 1;
        b[0x12] = 0x3E;
        b
    }

    #[test]
    fn sync_sets_up_vst2_vst3_and_prunes() {
        let root = std::env::temp_dir().join(format!("winvst-e2e-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let home = root.join("home");
        let lib = root.join("lib");
        let plugins = root.join("plugins");
        fs::create_dir_all(&home).unwrap();
        fs::create_dir_all(&lib).unwrap();
        fs::create_dir_all(plugins.join("Vendor")).unwrap();
        std::env::set_var("HOME", &home);
        for v in ["LXVST_PATH", "VST_PATH", "VST3_PATH", "CLAP_PATH"] {
            std::env::remove_var(v);
        }
        for n in [crate::config::VST2_CHAINLOADER_NAME, crate::config::VST3_CHAINLOADER_NAME] {
            fs::write(lib.join(n), fake_elf()).unwrap();
        }
        fs::write(plugins.join("Vendor/Synth.dll"), crate::pe::tests::fake_pe(&["VSTPluginMain"])).unwrap();
        fs::write(plugins.join("Vendor/helper.dll"), crate::pe::tests::fake_pe(&["DllMain"])).unwrap();
        let bundle = plugins.join("Comp.vst3/Contents/x86_64-win");
        fs::create_dir_all(&bundle).unwrap();
        fs::write(bundle.join("Comp.vst3"), crate::pe::tests::fake_pe(&["GetPluginFactory"])).unwrap();
        fs::write(
            plugins.join("Comp.vst3/Contents/moduleinfo.json"),
            "{\"Classes\": [{\"CID\": \"00112233445566778899AABBCCDDEEFF\",},],}",
        )
        .unwrap();

        let mut config = Config::default();
        config.yabridge_home = Some(lib.clone());
        config.vst2_location = Vst2Location::Centralized;
        config.plugin_dirs.insert(plugins.clone());
        let files = config.files();

        // a leftover from an older sync
        fs::create_dir_all(home.join(".vst/yabridge")).unwrap();
        fs::write(home.join(".vst/yabridge/Old.so"), b"x").unwrap();

        let r = do_sync(&config, &files, SyncOptions { force: false, prune: true });
        assert!(r.ok, "{:?}", r.lines);
        assert_eq!(r.managed, 2);
        assert_eq!(r.new, 2);
        assert_eq!(r.skipped, 1);
        assert!(home.join(".vst/yabridge/Vendor/Synth.so").is_file());
        assert!(home.join(".vst/yabridge/Vendor/Synth.dll").is_symlink());
        assert!(home.join(".vst3/yabridge/Comp.vst3/Contents/x86_64-linux/Comp.so").is_file());
        assert!(home.join(".vst3/yabridge/Comp.vst3/Contents/x86_64-win/Comp.vst3").is_symlink());
        let info = fs::read_to_string(home.join(".vst3/yabridge/Comp.vst3/Contents/moduleinfo.json")).unwrap();
        assert!(info.contains("33221100554477668899AABBCCDDEEFF"));
        assert!(!home.join(".vst/yabridge/Old.so").exists());

        // second run: nothing new
        let r2 = do_sync(&config, &files, SyncOptions::default());
        assert_eq!(r2.new, 0);
        let results = crate::scan::search_all(&config);
        for res in results.values() {
            for p in &res.plugins {
                assert_eq!(crate::scan::status_of(p, &config, Some(&files)), crate::scan::Status::Synced);
            }
        }
        let _ = fs::remove_dir_all(&root);
    }
}
