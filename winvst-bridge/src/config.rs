//! Settings and well-known paths. The file format is the same one the original command line
//! manager uses, so both tools can be used side by side (see MECHANICS.md, section B).

use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

pub const CLAP_CHAINLOADER_NAME: &str = "libyabridge-chainloader-clap.so";
pub const VST2_CHAINLOADER_NAME: &str = "libyabridge-chainloader-vst2.so";
pub const VST3_CHAINLOADER_NAME: &str = "libyabridge-chainloader-vst3.so";
pub const HOST_EXE_NAME: &str = "yabridge-host.exe";
pub const HOST_32_EXE_NAME: &str = "yabridge-host-32.exe";

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Vst2Location {
    #[default]
    Centralized,
    Inline,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownConfig {
    pub wine_version: String,
    pub yabridge_host_hash: i64,
}

#[derive(Debug, Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub yabridge_home: Option<PathBuf>,
    pub plugin_dirs: BTreeSet<PathBuf>,
    pub vst2_location: Vst2Location,
    pub no_verify: bool,
    pub blacklist: BTreeSet<PathBuf>,
    pub last_known_config: Option<KnownConfig>,
}

pub fn home() -> PathBuf {
    PathBuf::from(env::var("HOME").unwrap_or_else(|_| "/".into()))
}

fn xdg(var: &str, fallback: &str) -> PathBuf {
    match env::var(var) {
        Ok(v) if !v.is_empty() && Path::new(&v).is_absolute() => PathBuf::from(v),
        _ => home().join(fallback),
    }
}

pub fn config_file() -> PathBuf {
    xdg("XDG_CONFIG_HOME", ".config").join("yabridgectl").join("config.toml")
}

/// `~/.local/share/yabridge`, where yabridge itself also looks for its files.
pub fn yabridge_data_home() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share").join("yabridge")
}

/// Our own working folder for downloaded/extracted sources and builds.
pub fn work_dir() -> PathBuf {
    xdg("XDG_CACHE_HOME", ".cache").join("winvst-bridge")
}

fn first_from_env(var: &str) -> Option<PathBuf> {
    let v = env::var(var).ok()?;
    let first = v.split(':').next().unwrap_or("");
    if first.is_empty() {
        None
    } else {
        Some(PathBuf::from(first))
    }
}

pub fn vst2_home() -> PathBuf {
    first_from_env("LXVST_PATH")
        .or_else(|| first_from_env("VST_PATH"))
        .map(|p| p.join("yabridge"))
        .unwrap_or_else(|| home().join(".vst/yabridge"))
}

pub fn vst3_home() -> PathBuf {
    first_from_env("VST3_PATH")
        .map(|p| p.join("yabridge"))
        .unwrap_or_else(|| home().join(".vst3/yabridge"))
}

pub fn clap_home() -> PathBuf {
    first_from_env("CLAP_PATH")
        .map(|p| p.join("yabridge"))
        .unwrap_or_else(|| home().join(".clap/yabridge"))
}

impl Config {
    pub fn read() -> Result<Config, String> {
        let path = config_file();
        match fs::read_to_string(&path) {
            Ok(s) => toml::from_str(&s).map_err(|e| format!("Could not read '{}': {e}", path.display())),
            Err(_) => Ok(Config::default()),
        }
    }

    pub fn write(&self) -> Result<(), String> {
        let path = config_file();
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let s = toml::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(&path, s).map_err(|e| format!("Could not write '{}': {e}", path.display()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Arch {
    Lib32,
    Lib64,
}

impl Arch {
    pub fn label(&self) -> &'static str {
        match self {
            Arch::Lib32 => "32-bit",
            Arch::Lib64 => "64-bit",
        }
    }
    pub fn vst_arch(&self) -> &'static str {
        match self {
            Arch::Lib32 => "x86-win",
            Arch::Lib64 => "x86_64-win",
        }
    }
}

/// The yabridge files we found on this computer.
#[derive(Debug, Clone, Default)]
pub struct YabridgeFiles {
    pub vst2_chainloader: Option<(PathBuf, Arch)>,
    pub vst3_chainloader: Option<(PathBuf, Arch)>,
    pub clap_chainloader: Option<(PathBuf, Arch)>,
    pub host_exe: Option<PathBuf>,
    pub host_exe_so: Option<PathBuf>,
    pub host_32_exe: Option<PathBuf>,
}

pub fn elf_arch(path: &Path) -> Option<Arch> {
    let bytes = fs::read(path).ok()?;
    if bytes.len() < 0x14 || &bytes[0..4] != b"\x7fELF" {
        return None;
    }
    let machine = if bytes[5] == 1 {
        u16::from_le_bytes([bytes[0x12], bytes[0x13]])
    } else {
        u16::from_be_bytes([bytes[0x12], bytes[0x13]])
    };
    match machine {
        0x03 => Some(Arch::Lib32),
        0x3E => Some(Arch::Lib64),
        _ => None,
    }
}

fn which(name: &str, extra: &Path) -> Option<PathBuf> {
    let path = env::var("PATH").unwrap_or_default();
    path.split(':')
        .map(PathBuf::from)
        .chain(std::iter::once(extra.to_path_buf()))
        .map(|d| d.join(name))
        .find(|p| is_executable(p))
}

pub fn is_executable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(p).map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0).unwrap_or(false)
}

pub fn find_program(name: &str) -> Option<PathBuf> {
    which(name, &yabridge_data_home())
}

impl Config {
    pub fn lib_search_dirs(&self) -> Vec<PathBuf> {
        match &self.yabridge_home {
            Some(d) => vec![d.clone()],
            None => vec![
                PathBuf::from("/usr/lib"),
                PathBuf::from("/usr/lib/x86_64-linux-gnu"),
                PathBuf::from("/usr/lib64"),
                PathBuf::from("/usr/local/lib"),
                PathBuf::from("/usr/local/lib/x86_64-linux-gnu"),
                PathBuf::from("/usr/local/lib64"),
                yabridge_data_home(),
            ],
        }
    }

    pub fn files(&self) -> YabridgeFiles {
        let vst2 = self
            .lib_search_dirs()
            .into_iter()
            .map(|d| d.join(VST2_CHAINLOADER_NAME))
            .find(|p| p.exists());
        let with_arch = |p: PathBuf| elf_arch(&p).map(|a| (p, a));
        let sibling = |name: &str| {
            vst2.as_ref()
                .map(|p| p.with_file_name(name))
                .filter(|p| p.exists())
                .and_then(with_arch)
        };
        let host_exe = find_program(HOST_EXE_NAME);
        let host_exe_so = host_exe.as_ref().map(|p| p.with_extension("exe.so")).filter(|p| p.exists());
        YabridgeFiles {
            vst3_chainloader: sibling(VST3_CHAINLOADER_NAME),
            clap_chainloader: sibling(CLAP_CHAINLOADER_NAME),
            vst2_chainloader: vst2.and_then(with_arch),
            host_exe,
            host_exe_so,
            host_32_exe: find_program(HOST_32_EXE_NAME),
        }
    }
}

/// Folders where Windows plugins usually live inside the default Wine prefix. Offered as
/// one-click suggestions when they exist.
pub fn suggested_plugin_dirs() -> Vec<PathBuf> {
    let prefix = env::var("WINEPREFIX").map(PathBuf::from).unwrap_or_else(|_| home().join(".wine"));
    let c = prefix.join("drive_c");
    [
        "Program Files/Common Files/VST3",
        "Program Files/Common Files/CLAP",
        "Program Files/Steinberg/VstPlugins",
        "Program Files/VstPlugins",
        "Program Files/Common Files/VST2",
        "Program Files (x86)/Steinberg/VstPlugins",
        "Program Files (x86)/Common Files/VST3",
    ]
    .iter()
    .map(|s| c.join(s))
    .filter(|p| p.is_dir())
    .collect()
}
