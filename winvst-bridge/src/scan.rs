//! Finding Windows plugins in the plugin folders (MECHANICS.md section B, "scan").

use crate::config::{clap_home, vst2_home, vst3_home, Arch, Config, Vst2Location, YabridgeFiles};
use crate::pe;
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use walkdir::WalkDir;

pub const VST2_ENTRY_POINTS: [&str; 2] = ["VSTPluginMain", "main"];
pub const VST3_ENTRY_POINTS: [&str; 1] = ["GetPluginFactory"];
pub const CLAP_ENTRY_POINTS: [&str; 1] = ["clap_entry"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NativeFile {
    Symlink(PathBuf),
    Regular(PathBuf),
    Directory(PathBuf),
}

impl NativeFile {
    pub fn path(&self) -> &Path {
        match self {
            NativeFile::Symlink(p) | NativeFile::Regular(p) | NativeFile::Directory(p) => p,
        }
    }
}

pub fn file_type(path: PathBuf) -> Option<NativeFile> {
    match path.symlink_metadata() {
        Ok(m) if m.file_type().is_symlink() => Some(NativeFile::Symlink(path)),
        Ok(m) if m.is_dir() => Some(NativeFile::Directory(path)),
        Ok(_) => Some(NativeFile::Regular(path)),
        Err(_) => None,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plugin {
    Vst2 { path: PathBuf, arch: Arch, subdir: Option<PathBuf> },
    Vst3 { module: Vst3Kind, arch: Arch, subdir: Option<PathBuf> },
    Clap { path: PathBuf, arch: Arch, subdir: Option<PathBuf> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Vst3Kind {
    Legacy(PathBuf),
    Bundle(PathBuf),
}

fn under(home: PathBuf, subdir: &Option<PathBuf>, name: &Path) -> PathBuf {
    match subdir {
        Some(d) => home.join(d).join(name),
        None => home.join(name),
    }
}

fn file_name(p: &Path) -> PathBuf {
    PathBuf::from(p.file_name().unwrap_or_default())
}

impl Plugin {
    pub fn format(&self) -> &'static str {
        match self {
            Plugin::Vst2 { .. } => "VST2",
            Plugin::Vst3 { .. } => "VST3",
            Plugin::Clap { .. } => "CLAP",
        }
    }
    pub fn arch(&self) -> Arch {
        match self {
            Plugin::Vst2 { arch, .. } | Plugin::Vst3 { arch, .. } | Plugin::Clap { arch, .. } => *arch,
        }
    }
    pub fn original_path(&self) -> &Path {
        match self {
            Plugin::Vst2 { path, .. } | Plugin::Clap { path, .. } => path,
            Plugin::Vst3 { module: Vst3Kind::Legacy(p) | Vst3Kind::Bundle(p), .. } => p,
        }
    }
    pub fn name(&self) -> String {
        self.original_path()
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
    pub fn kind_label(&self) -> String {
        match self {
            Plugin::Vst3 { module: Vst3Kind::Legacy(_), .. } => format!("VST3, legacy, {}", self.arch().label()),
            Plugin::Vst3 { module: Vst3Kind::Bundle(_), .. } => format!("VST3, bundle, {}", self.arch().label()),
            _ => format!("{}, {}", self.format(), self.arch().label()),
        }
    }

    // --- VST2 targets
    pub fn vst2_centralized_native(&self) -> Option<PathBuf> {
        let Plugin::Vst2 { path, subdir, .. } = self else { return None };
        Some(under(vst2_home(), subdir, &file_name(path).with_extension("so")))
    }
    pub fn vst2_centralized_windows(&self) -> Option<PathBuf> {
        let Plugin::Vst2 { path, subdir, .. } = self else { return None };
        Some(under(vst2_home(), subdir, &file_name(path)))
    }
    pub fn vst2_inline_native(&self) -> Option<PathBuf> {
        let Plugin::Vst2 { path, .. } = self else { return None };
        Some(path.with_extension("so"))
    }

    // --- VST3 targets
    fn vst3_module_name(&self) -> PathBuf {
        file_name(self.original_path())
    }
    pub fn vst3_original_module(&self) -> Option<PathBuf> {
        match self {
            Plugin::Vst3 { module: Vst3Kind::Legacy(p), .. } => Some(p.clone()),
            Plugin::Vst3 { module: Vst3Kind::Bundle(b), arch, .. } => {
                Some(b.join("Contents").join(arch.vst_arch()).join(self.vst3_module_name()))
            }
            _ => None,
        }
    }
    pub fn vst3_original_resources(&self) -> Option<PathBuf> {
        let Plugin::Vst3 { module: Vst3Kind::Bundle(b), .. } = self else { return None };
        Some(b.join("Contents/Resources")).filter(|p| p.exists())
    }
    pub fn vst3_original_moduleinfo(&self) -> Option<PathBuf> {
        let Plugin::Vst3 { module: Vst3Kind::Bundle(b), .. } = self else { return None };
        Some(b.join("Contents/moduleinfo.json")).filter(|p| p.exists())
    }
    pub fn vst3_bundle_home(&self) -> Option<PathBuf> {
        let Plugin::Vst3 { subdir, .. } = self else { return None };
        Some(under(vst3_home(), subdir, &self.vst3_module_name()))
    }
    pub fn vst3_native_module(&self, files: Option<&YabridgeFiles>) -> Option<PathBuf> {
        let mut p = self.vst3_bundle_home()?.join("Contents");
        match files.and_then(|f| f.vst3_chainloader.as_ref()) {
            Some((_, Arch::Lib32)) => p.push("i386-linux"),
            _ => p.push("x86_64-linux"),
        }
        p.push(self.vst3_module_name().with_extension("so"));
        Some(p)
    }
    pub fn vst3_windows_module(&self) -> Option<PathBuf> {
        Some(self.vst3_bundle_home()?.join("Contents").join(self.arch().vst_arch()).join(self.vst3_module_name()))
    }

    // --- CLAP targets
    pub fn clap_native(&self) -> Option<PathBuf> {
        let Plugin::Clap { path, subdir, .. } = self else { return None };
        Some(under(clap_home(), subdir, &file_name(path).with_extension("clap")))
    }
    pub fn clap_windows(&self) -> Option<PathBuf> {
        let Plugin::Clap { path, subdir, .. } = self else { return None };
        Some(under(clap_home(), subdir, &file_name(path).with_extension("clap-win")))
    }

    /// Where the Linux-side file that the DAW loads lives for this plugin.
    pub fn native_target(&self, config: &Config, files: Option<&YabridgeFiles>) -> Option<PathBuf> {
        match self {
            Plugin::Vst2 { .. } => match config.vst2_location {
                Vst2Location::Centralized => self.vst2_centralized_native(),
                Vst2Location::Inline => self.vst2_inline_native(),
            },
            Plugin::Vst3 { .. } => self.vst3_native_module(files),
            Plugin::Clap { .. } => self.clap_native(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Synced,
    Symlink,
    Invalid,
    NotSynced,
}

impl Status {
    pub fn label(&self) -> &'static str {
        match self {
            Status::Synced => "ready",
            Status::Symlink => "symlink",
            Status::Invalid => "invalid",
            Status::NotSynced => "not set up yet",
        }
    }
}

pub fn status_of(plugin: &Plugin, config: &Config, files: Option<&YabridgeFiles>) -> Status {
    match plugin.native_target(config, files).and_then(file_type) {
        Some(NativeFile::Regular(_)) => Status::Synced,
        Some(NativeFile::Symlink(_)) => Status::Symlink,
        Some(NativeFile::Directory(_)) => Status::Invalid,
        None => Status::NotSynced,
    }
}

#[derive(Debug, Default, Clone)]
pub struct SearchResults {
    pub plugins: Vec<Plugin>,
    pub skipped_files: Vec<PathBuf>,
    pub so_files: Vec<NativeFile>,
    pub warnings: Vec<String>,
    pub files_indexed: usize,
}

impl SearchResults {
    /// `.so` files in a plugin folder that don't belong to a VST2 plugin set up inline.
    pub fn vst2_inline_orphans(&self, config: &Config) -> Vec<NativeFile> {
        let mut keep: HashSet<PathBuf> = HashSet::new();
        if config.vst2_location == Vst2Location::Inline {
            for p in &self.plugins {
                if let Plugin::Vst2 { path, .. } = p {
                    keep.insert(path.with_extension("so"));
                }
            }
        }
        self.so_files.iter().filter(|f| !keep.contains(f.path())).cloned().collect()
    }
}

fn subdir_of(path: &Path, root: &Path) -> Option<PathBuf> {
    path.parent().and_then(|p| p.strip_prefix(root).ok()).map(|p| p.to_owned())
}

pub fn search(directory: &Path, blacklist: &HashSet<PathBuf>) -> SearchResults {
    search_with(directory, blacklist, true)
}

/// `follow_links` is off for whole-prefix scans: Wine links `drive_c/users/<name>/Documents`
/// and friends to the person's real home folders, which must not be walked.
pub fn search_with(directory: &Path, blacklist: &HashSet<PathBuf>, follow_links: bool) -> SearchResults {
    let mut r = SearchResults::default();
    let mut dll = Vec::new();
    let mut vst3 = Vec::new();
    let mut clap = Vec::new();

    let walker = WalkDir::new(directory).follow_links(follow_links).into_iter().filter_entry(|e| {
        e.path().canonicalize().map(|p| !blacklist.contains(&p)).unwrap_or(false)
    });
    for entry in walker {
        let path = match entry {
            Ok(e) => e.path().to_owned(),
            Err(err) => match err.path() {
                Some(p) => p.to_owned(),
                None => continue,
            },
        };
        if path.is_dir() {
            continue;
        }
        r.files_indexed += 1;
        if r.files_indexed == 100_000 {
            r.warnings.push(format!(
                "Over 100,000 files in '{}'. Make sure this really is a plugin folder.",
                directory.display()
            ));
        }
        match path.extension().and_then(|e| e.to_str()) {
            Some("dll") => dll.push(path),
            Some("vst3") => vst3.push(path),
            Some("clap") => clap.push(path),
            Some("so") => r.so_files.push(if path.is_symlink() {
                NativeFile::Symlink(path)
            } else {
                NativeFile::Regular(path)
            }),
            _ => {}
        }
    }

    let arch_of = |i: &pe::PeInfo| if i.is_64_bit { Arch::Lib64 } else { Arch::Lib32 };
    let has = |i: &pe::PeInfo, names: &[&str]| i.exports.iter().any(|e| names.contains(&e.as_str()));

    for path in dll {
        match pe::parse(&path) {
            Ok(info) if has(&info, &VST2_ENTRY_POINTS) => {
                let subdir = subdir_of(&path, directory);
                r.plugins.push(Plugin::Vst2 { arch: arch_of(&info), path, subdir })
            }
            Ok(_) => r.skipped_files.push(path),
            Err(e) => r.warnings.push(format!("Skipped: {e}")),
        }
    }

    for path in vst3 {
        match pe::parse(&path) {
            Ok(info) if has(&info, &VST3_ENTRY_POINTS) => {
                let arch = arch_of(&info);
                let subdir = subdir_of(&path, directory);
                // <Name>.vst3/Contents/<arch>/<Name>.vst3 means it's a bundle
                let bundle_root = path.parent().and_then(|a| a.parent()).and_then(|c| c.parent());
                let in_bundle = match (bundle_root.and_then(|b| b.parent()), path.file_name()) {
                    (Some(parent), Some(name)) => {
                        parent.join(name).join("Contents").join(arch.vst_arch()).join(name).exists()
                    }
                    _ => false,
                };
                if in_bundle {
                    let subdir = subdir.and_then(|s| Some(s.parent()?.parent()?.parent()?.to_owned()));
                    r.plugins.push(Plugin::Vst3 {
                        module: Vst3Kind::Bundle(bundle_root.unwrap().to_owned()),
                        arch,
                        subdir,
                    });
                } else {
                    r.plugins.push(Plugin::Vst3 { module: Vst3Kind::Legacy(path), arch, subdir });
                }
            }
            Ok(_) => r.skipped_files.push(path),
            Err(e) => r.warnings.push(format!("Skipped: {e}")),
        }
    }

    for path in clap {
        match pe::parse(&path) {
            Ok(info) if has(&info, &CLAP_ENTRY_POINTS) => {
                let subdir = subdir_of(&path, directory);
                r.plugins.push(Plugin::Clap { arch: arch_of(&info), path, subdir })
            }
            Ok(_) => r.skipped_files.push(path),
            Err(e) => r.warnings.push(format!("Skipped: {e}")),
        }
    }
    r
}

pub fn search_all(config: &Config) -> BTreeMap<PathBuf, SearchResults> {
    let blacklist: HashSet<PathBuf> = config.blacklist.iter().cloned().collect();
    config.plugin_dirs.iter().map(|d| (d.clone(), search(d, &blacklist))).collect()
}

// ---- scanning a whole Wine prefix ------------------------------------------------------------

/// A Wine prefix (its `drive_c`) found on this computer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WinePrefix {
    pub label: String,
    pub drive_c: PathBuf,
}

/// The normal Wine prefix (`~/.wine`) and `$WINEPREFIX` if set. Bottles is left out on purpose.
pub fn find_prefixes() -> Vec<WinePrefix> {
    let home = crate::config::home();
    let mut out: Vec<WinePrefix> = Vec::new();
    let mut push = |label: String, prefix: PathBuf| {
        let drive_c = prefix.join("drive_c");
        if drive_c.is_dir() && !out.iter().any(|p| p.drive_c == drive_c) {
            out.push(WinePrefix { label, drive_c });
        }
    };
    if let Ok(p) = std::env::var("WINEPREFIX") {
        push(format!("WINEPREFIX ({p})"), PathBuf::from(p));
    }
    push("Wine (~/.wine)".into(), home.join(".wine"));
    out
}

/// A folder inside a prefix that holds plugins, with how many of each kind.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FoundFolder {
    pub path: PathBuf,
    pub vst2: usize,
    pub vst3: usize,
    pub clap: usize,
}

impl FoundFolder {
    pub fn total(&self) -> usize {
        self.vst2 + self.vst3 + self.clap
    }
}

/// Where a plugin "lives" for grouping: a VST3 bundle counts as one item in its parent folder.
fn plugin_root(p: &Plugin) -> Option<PathBuf> {
    match p {
        Plugin::Vst3 { module: Vst3Kind::Bundle(b), .. } => b.parent().map(|x| x.to_owned()),
        _ => p.original_path().parent().map(|x| x.to_owned()),
    }
}

/// Group plugins into the fewest folders: a folder inside another found folder is merged into it.
pub fn group_plugin_folders(plugins: &[Plugin]) -> Vec<FoundFolder> {
    let mut map: BTreeMap<PathBuf, FoundFolder> = BTreeMap::new();
    for p in plugins {
        let Some(root) = plugin_root(p) else { continue };
        let f = map.entry(root.clone()).or_insert_with(|| FoundFolder { path: root, ..Default::default() });
        match p {
            Plugin::Vst2 { .. } => f.vst2 += 1,
            Plugin::Vst3 { .. } => f.vst3 += 1,
            Plugin::Clap { .. } => f.clap += 1,
        }
    }
    // BTreeMap order puts a parent right before its children
    let mut out: Vec<FoundFolder> = Vec::new();
    for (path, f) in map {
        if let Some(parent) = out.iter_mut().find(|o| path.starts_with(&o.path)) {
            parent.vst2 += f.vst2;
            parent.vst3 += f.vst3;
            parent.clap += f.clap;
        } else {
            out.push(f);
        }
    }
    out
}

/// Search a whole `drive_c`, skipping Wine's own `windows` folder (thousands of system DLLs).
pub fn scan_prefix(drive_c: &Path) -> (Vec<FoundFolder>, usize) {
    let mut skip = HashSet::new();
    for sub in ["windows"] {
        if let Ok(c) = drive_c.join(sub).canonicalize() {
            skip.insert(c);
        }
    }
    let r = search_with(drive_c, &skip, false);
    (group_plugin_folders(&r.plugins), r.files_indexed)
}

#[cfg(test)]
mod prefix_tests {
    use super::*;

    #[test]
    fn groups_into_parent_folders_and_skips_windows() {
        let root = std::env::temp_dir().join(format!("winvst-prefix-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let c = root.join("drive_c");
        let vst3 = c.join("Program Files/Common Files/VST3");
        std::fs::create_dir_all(vst3.join("Vendor/Comp.vst3/Contents/x86_64-win")).unwrap();
        std::fs::write(
            vst3.join("Vendor/Comp.vst3/Contents/x86_64-win/Comp.vst3"),
            crate::pe::tests::fake_pe(&["GetPluginFactory"]),
        )
        .unwrap();
        std::fs::write(vst3.join("Old.vst3"), crate::pe::tests::fake_pe(&["GetPluginFactory"])).unwrap();
        let vst2 = c.join("Program Files/Steinberg/VstPlugins");
        std::fs::create_dir_all(&vst2).unwrap();
        std::fs::write(vst2.join("Synth.dll"), crate::pe::tests::fake_pe(&["VSTPluginMain"])).unwrap();
        let sys = c.join("windows/system32");
        std::fs::create_dir_all(&sys).unwrap();
        std::fs::write(sys.join("fake.dll"), crate::pe::tests::fake_pe(&["VSTPluginMain"])).unwrap();

        let (found, _) = scan_prefix(&c);
        assert_eq!(found.len(), 2, "{found:?}");
        let v3 = found.iter().find(|f| f.path.ends_with("Common Files/VST3")).unwrap();
        assert_eq!(v3.vst3, 2);
        let v2 = found.iter().find(|f| f.path.ends_with("VstPlugins")).unwrap();
        assert_eq!(v2.vst2, 1);
        let _ = std::fs::remove_dir_all(&root);
    }
}
