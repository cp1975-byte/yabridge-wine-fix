//! Per-plugin compatibility options in `yabridge.toml` (README.md:351-359).

use std::fs;
use std::path::PathBuf;
use toml::value::{Table, Value};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Entry {
    pub pattern: String,
    pub group: String,
    pub disable_pipes: bool,
    pub editor_disable_host_scaling: bool,
    pub editor_force_dnd: bool,
    pub frame_rate: Option<f32>,
    pub hide_daw: bool,
    pub vst3_prefer_32bit: bool,
    /// Keys this app doesn't know, kept as they were.
    pub extra: Table,
}

pub const DEFAULT_FRAME_RATE: f32 = 60.0;

/// Options that only existed in older versions and are ignored now (CHANGELOG).
pub const REMOVED_OPTIONS: [&str; 2] = ["editor_xembed", "editor_coordinate_hack"];

impl Entry {
    fn from_table(pattern: &str, t: &Table) -> Entry {
        let b = |k: &str| t.get(k).and_then(|v| v.as_bool()).unwrap_or(false);
        let mut extra = t.clone();
        for k in [
            "group",
            "disable_pipes",
            "editor_disable_host_scaling",
            "editor_force_dnd",
            "frame_rate",
            "hide_daw",
            "vst3_prefer_32bit",
        ] {
            extra.remove(k);
        }
        Entry {
            pattern: pattern.to_string(),
            group: t.get("group").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            disable_pipes: t.get("disable_pipes").map(|v| v.as_bool().unwrap_or(true)).unwrap_or(false),
            editor_disable_host_scaling: b("editor_disable_host_scaling"),
            editor_force_dnd: b("editor_force_dnd"),
            frame_rate: t
                .get("frame_rate")
                .and_then(|v| v.as_float().or_else(|| v.as_integer().map(|i| i as f64)))
                .map(|f| f as f32),
            hide_daw: b("hide_daw"),
            vst3_prefer_32bit: b("vst3_prefer_32bit"),
            extra,
        }
    }

    fn to_table(&self) -> Table {
        let mut t = self.extra.clone();
        for k in REMOVED_OPTIONS {
            t.remove(k);
        }
        if !self.group.trim().is_empty() {
            t.insert("group".into(), Value::String(self.group.trim().into()));
        }
        let mut flag = |k: &str, v: bool| {
            if v {
                t.insert(k.into(), Value::Boolean(true));
            }
        };
        flag("disable_pipes", self.disable_pipes);
        flag("editor_disable_host_scaling", self.editor_disable_host_scaling);
        flag("editor_force_dnd", self.editor_force_dnd);
        flag("hide_daw", self.hide_daw);
        flag("vst3_prefer_32bit", self.vst3_prefer_32bit);
        if let Some(f) = self.frame_rate {
            t.insert("frame_rate".into(), Value::Float(f as f64));
        }
        t
    }

    pub fn uses_removed_option(&self) -> bool {
        REMOVED_OPTIONS.iter().any(|k| self.extra.contains_key(*k))
    }
}

pub fn file_for(home: &PathBuf) -> PathBuf {
    home.join("yabridge.toml")
}

pub fn load(home: &PathBuf) -> Result<Vec<Entry>, String> {
    let path = file_for(home);
    let text = match fs::read_to_string(&path) {
        Ok(t) => t,
        Err(_) => return Ok(Vec::new()),
    };
    let v: Value = toml::from_str(&text).map_err(|e| format!("'{}' tem um erro: {e}", path.display()))?;
    let table = v.as_table().cloned().unwrap_or_default();
    Ok(table
        .iter()
        .filter_map(|(k, v)| v.as_table().map(|t| Entry::from_table(k, t)))
        .collect())
}

pub fn save(home: &PathBuf, entries: &[Entry]) -> Result<(), String> {
    let mut root = Table::new();
    for e in entries {
        if !e.pattern.trim().is_empty() {
            root.insert(e.pattern.trim().to_string(), Value::Table(e.to_table()));
        }
    }
    fs::create_dir_all(home).map_err(|e| e.to_string())?;
    let text = toml::to_string_pretty(&Value::Table(root)).map_err(|e| e.to_string())?;
    let header = "# yabridge compatibility options (written by WinVST Bridge)\n\n";
    fs::write(file_for(home), format!("{header}{text}")).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip() {
        let dir = std::env::temp_dir().join(format!("winvst-compat-{}", std::process::id()));
        let entries = vec![Entry {
            pattern: "FabFilter Pro-Q 3.so".into(),
            group: "fabfilter".into(),
            frame_rate: Some(30.0),
            hide_daw: true,
            ..Default::default()
        }];
        save(&dir, &entries).unwrap();
        let back = load(&dir).unwrap();
        assert_eq!(back[0].group, "fabfilter");
        assert!(back[0].hide_daw);
        assert_eq!(back[0].frame_rate, Some(30.0));
        let _ = fs::remove_dir_all(dir);
    }
}
