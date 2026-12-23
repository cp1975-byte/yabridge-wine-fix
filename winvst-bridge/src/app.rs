use crate::compat::{self, Entry, DEFAULT_FRAME_RATE};
use crate::daw;
use crate::config::{self, clap_home, vst2_home, vst3_home, Config, Vst2Location, YabridgeFiles};
use crate::fixer::{self, Job, Tool, WineInfo};
use crate::scan::{self, SearchResults, Status};
use crate::sync::{self, SyncOptions, SyncReport};
use eframe::egui::{self, Color32, RichText};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

const ACCENT: Color32 = Color32::from_rgb(64, 196, 170);
const WARN: Color32 = Color32::from_rgb(240, 180, 70);
const BAD: Color32 = Color32::from_rgb(235, 95, 95);
const GOOD: Color32 = Color32::from_rgb(110, 205, 120);
const MUTED: Color32 = Color32::from_rgb(150, 156, 166);
const PANEL: Color32 = Color32::from_rgb(32, 36, 43);

#[derive(PartialEq, Eq, Clone, Copy)]
enum Tab {
    Plugins,
    Fix,
    Options,
    Settings,
}

type Shared<T> = Arc<Mutex<T>>;

pub struct BridgeApp {
    config: Config,
    config_error: Option<String>,
    files: YabridgeFiles,
    has_fix: bool,
    wine: Shared<Option<WineInfo>>,
    tools: Vec<Tool>,
    tab: Tab,

    new_dir: String,
    dir_msg: Option<String>,
    filter: String,
    scan_results: Shared<Option<BTreeMap<PathBuf, SearchResults>>>,
    scanning: Shared<bool>,
    sync_opts: SyncOptions,
    sync_report: Shared<Option<SyncReport>>,
    syncing: Shared<bool>,
    rescan_after_sync: bool,

    prefixes: Vec<scan::WinePrefix>,
    prefix_idx: usize,
    deep_scanning: Shared<bool>,
    deep_result: Shared<Option<(Vec<scan::FoundFolder>, usize)>>,
    deep_found: Vec<(scan::FoundFolder, bool)>,
    deep_msg: Option<String>,

    build_job: Job,
    source_path: String,
    install_after: bool,
    patch_msg: Option<String>,

    compat_kind: usize,
    compat_loaded_for: Option<usize>,
    compat_entries: Vec<Entry>,
    compat_selected: Option<usize>,
    compat_new_pattern: String,
    compat_msg: Option<(bool, String)>,

    manual_path: String,
    new_blacklist: String,
    reaper_path: Option<PathBuf>,
    daw_msg: Option<Result<String, String>>,
    verify_msg: Shared<Option<Result<String, String>>>,

    screenshot: Option<PathBuf>,
    frame: u32,
    shot_requested: bool,
}

fn spawn<T: Send + 'static>(busy: &Shared<bool>, out: &Shared<Option<T>>, f: impl FnOnce() -> T + Send + 'static) {
    *busy.lock().unwrap() = true;
    let (busy, out) = (busy.clone(), out.clone());
    std::thread::spawn(move || {
        let r = f();
        *out.lock().unwrap() = Some(r);
        *busy.lock().unwrap() = false;
    });
}

impl BridgeApp {
    pub fn new(cc: &eframe::CreationContext<'_>, screenshot: Option<PathBuf>) -> Self {
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = Color32::from_rgb(22, 25, 30);
        visuals.window_fill = PANEL;
        visuals.selection.bg_fill = Color32::from_rgb(30, 110, 98);
        visuals.hyperlink_color = ACCENT;
        cc.egui_ctx.set_visuals(visuals);
        let mut style = (*cc.egui_ctx.style()).clone();
        style.spacing.item_spacing = egui::vec2(8.0, 7.0);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        cc.egui_ctx.set_style(style);

        let (config, config_error) = match Config::read() {
            Ok(c) => (c, None),
            Err(e) => (Config::default(), Some(e)),
        };
        let files = config.files();
        let default_source = ["Downloads", "Transferências"]
            .iter()
            .map(|d| config::home().join(d).join("yabridge-master.zip"))
            .find(|p| p.exists())
            .unwrap_or_default();
        let mut app = BridgeApp {
            manual_path: config.yabridge_home.as_ref().map(|p| p.display().to_string()).unwrap_or_default(),
            has_fix: fixer::installed_has_fix(&files),
            config,
            config_error,
            files,
            wine: Arc::new(Mutex::new(None)),
            tools: fixer::check_tools(),
            tab: Tab::Plugins,
            new_dir: String::new(),
            dir_msg: None,
            filter: String::new(),
            scan_results: Arc::new(Mutex::new(None)),
            scanning: Arc::new(Mutex::new(false)),
            sync_opts: SyncOptions::default(),
            sync_report: Arc::new(Mutex::new(None)),
            syncing: Arc::new(Mutex::new(false)),
            rescan_after_sync: false,
            prefixes: scan::find_prefixes(),
            prefix_idx: 0,
            deep_scanning: Arc::new(Mutex::new(false)),
            deep_result: Arc::new(Mutex::new(None)),
            deep_found: Vec::new(),
            deep_msg: None,
            build_job: Job::default(),
            source_path: if default_source.exists() { default_source.display().to_string() } else { String::new() },
            install_after: true,
            patch_msg: None,
            compat_kind: 0,
            compat_loaded_for: None,
            compat_entries: Vec::new(),
            compat_selected: None,
            compat_new_pattern: String::new(),
            compat_msg: None,
            new_blacklist: String::new(),
            reaper_path: daw::find_reaper(),
            daw_msg: None,
            verify_msg: Arc::new(Mutex::new(None)),
            screenshot,
            frame: 0,
            shot_requested: false,
        };
        let wine = app.wine.clone();
        std::thread::spawn(move || {
            *wine.lock().unwrap() = Some(fixer::detect_wine());
        });
        if let Some(t) = std::env::args().skip_while(|a| a != "--tab").nth(1) {
            app.tab = match t.as_str() {
                "fix" => Tab::Fix,
                "options" => Tab::Options,
                "settings" => Tab::Settings,
                _ => Tab::Plugins,
            };
        }
        app.rescan();
        app
    }

    fn rescan(&mut self) {
        let cfg = self.config.clone();
        spawn(&self.scanning, &self.scan_results, move || scan::search_all(&cfg));
    }

    fn save_config(&mut self) {
        match self.config.write() {
            Ok(()) => self.config_error = None,
            Err(e) => self.config_error = Some(e),
        }
        self.files = self.config.files();
        self.has_fix = fixer::installed_has_fix(&self.files);
    }

    // ------------------------------------------------------------------ header

    fn header(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(egui::vec2(34.0, 34.0), egui::Sense::hover());
            let p = ui.painter();
            p.rect_filled(rect, 8.0, Color32::from_rgb(30, 110, 98));
            // two pillars and an arch: a small bridge
            let c = rect.center();
            let stroke = egui::Stroke::new(2.5_f32, Color32::WHITE);
            p.line_segment([c + egui::vec2(-11.0, 8.0), c + egui::vec2(11.0, 8.0)], stroke);
            p.line_segment([c + egui::vec2(-7.0, 8.0), c + egui::vec2(-7.0, -2.0)], stroke);
            p.line_segment([c + egui::vec2(7.0, 8.0), c + egui::vec2(7.0, -2.0)], stroke);
            p.line_segment([c + egui::vec2(-12.0, -2.0), c + egui::vec2(12.0, -2.0)], stroke);
            ui.vertical(|ui| {
                ui.label(RichText::new("WinVST Bridge").size(22.0).strong().color(Color32::WHITE));
                ui.label(RichText::new("Windows VST2, VST3 and CLAP plugins in your Linux DAW").color(MUTED));
            });
        });
        ui.add_space(4.0);

        let wine = self.wine.lock().unwrap().clone();
        let plugin_count: usize = self
            .scan_results
            .lock()
            .unwrap()
            .as_ref()
            .map(|r| r.values().map(|s| s.plugins.len()).sum())
            .unwrap_or(0);
        ui.columns(3, |cols| {
            let (wine_text, wine_sub, wine_color) = match &wine {
                None => ("Checking…".to_string(), "Wine".to_string(), MUTED),
                Some(w) => match (&w.version_text, w.needs_fix()) {
                    (Some(t), true) if self.has_fix => (t.clone(), "yabridge has the window fix".into(), GOOD),
                    (Some(t), true) => (t.clone(), "needs the window fix".into(), WARN),
                    (Some(t), false) => (t.clone(), "compatible version".into(), GOOD),
                    (None, _) => ("Wine not found".into(), "install wine-stable or wine-staging".into(), BAD),
                },
            };
            card(&mut cols[0], "Wine", &wine_text, &wine_sub, wine_color);
            let (yb, yb_sub, yb_color) = match &self.files.vst2_chainloader {
                Some((p, a)) => (
                    "Installed".to_string(),
                    format!("{} ({})", p.parent().map(|d| d.display().to_string()).unwrap_or_default(), a.label()),
                    GOOD,
                ),
                None => ("Not found".to_string(), "build it in the Fix tab".to_string(), BAD),
            };
            card(&mut cols[1], "yabridge", &yb, &yb_sub, yb_color);
            card(
                &mut cols[2],
                "Plugins found",
                &plugin_count.to_string(),
                &format!("in {} folder(s)", self.config.plugin_dirs.len()),
                ACCENT,
            );
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            for (tab, label) in [
                (Tab::Plugins, "Plugins"),
                (Tab::Fix, "Fix for new Wine"),
                (Tab::Options, "Per-plugin options"),
                (Tab::Settings, "Settings"),
            ] {
                let selected = self.tab == tab;
                let text = RichText::new(label).size(15.0);
                let text = if selected { text.strong().color(Color32::WHITE) } else { text.color(MUTED) };
                let b = egui::Button::new(text)
                    .fill(if selected { Color32::from_rgb(30, 110, 98) } else { PANEL })
                    .corner_radius(6);
                if ui.add(b).clicked() {
                    self.tab = tab;
                }
            }
        });
        ui.add_space(4.0);
    }

    // ------------------------------------------------------------------ plugins tab

    fn plugins_tab(&mut self, ui: &mut egui::Ui) {
        section(ui, "Windows plugin folders", |ui| {
            let mut remove = None;
            if self.config.plugin_dirs.is_empty() {
                ui.label(RichText::new("No folders yet. Add the folder where the plugin installer put it inside Wine.").color(MUTED));
            }
            for dir in &self.config.plugin_dirs {
                ui.horizontal(|ui| {
                    let exists = dir.is_dir();
                    ui.label(RichText::new(if exists { "📁" } else { "⚠" }).color(if exists { ACCENT } else { WARN }));
                    ui.label(RichText::new(dir.display().to_string()).monospace());
                    if !exists {
                        ui.label(RichText::new("(missing)").color(WARN));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Remove").clicked() {
                            remove = Some(dir.clone());
                        }
                    });
                });
            }
            if let Some(d) = remove {
                self.config.plugin_dirs.remove(&d);
                self.save_config();
                self.dir_msg = Some(format!(
                    "Folder removed. Press 'Set up plugins' with 'Remove leftovers' ticked to delete the copies left from '{}'.",
                    d.display()
                ));
                self.rescan();
            }
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.new_dir)
                        .hint_text("/home/…/.wine/drive_c/Program Files/Common Files/VST3")
                        .desired_width(ui.available_width() - 110.0),
                );
                if ui.button("Add folder").clicked() {
                    self.add_dir(self.new_dir.clone());
                }
            });
            let suggestions: Vec<PathBuf> = config::suggested_plugin_dirs()
                .into_iter()
                .filter(|p| !self.config.plugin_dirs.contains(p))
                .collect();
            if !suggestions.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Found in Wine:").color(MUTED));
                    for s in suggestions {
                        let name = s.strip_prefix(config::home()).map(|p| format!("~/{}", p.display())).unwrap_or(s.display().to_string());
                        if ui.small_button(format!("+ {name}")).clicked() {
                            self.add_dir(s.display().to_string());
                        }
                    }
                });
            }
            if let Some(m) = &self.dir_msg {
                ui.label(RichText::new(m).color(WARN));
            }
        });

        self.whole_prefix_section(ui);

        let scanning = *self.scanning.lock().unwrap();
        let syncing = *self.syncing.lock().unwrap();
        section(ui, "Set up for your DAW", |ui| {
            ui.horizontal(|ui| {
                let sync_btn = egui::Button::new(RichText::new("▶  Set up plugins").strong().color(Color32::WHITE))
                    .fill(Color32::from_rgb(30, 110, 98));
                if ui.add_enabled(!syncing && !scanning, sync_btn).clicked() {
                    let (cfg, files, opts) = (self.config.clone(), self.files.clone(), self.sync_opts);
                    spawn(&self.syncing, &self.sync_report, move || {
                        let mut cfg = cfg;
                        let mut r = sync::do_sync(&cfg, &files, opts);
                        // Same post-setup check as the command line tool, unless switched off
                        if r.ok && !cfg.no_verify {
                            match fixer::verify_host(&mut cfg) {
                                Ok(m) => r.lines.insert(r.lines.len() - 1, m),
                                Err(m) => r.lines.insert(r.lines.len() - 1, format!("Warning: {m}")),
                            }
                        }
                        r
                    });
                    self.rescan_after_sync = true;
                }
                ui.checkbox(&mut self.sync_opts.force, "Redo everything")
                    .on_hover_text("Copy again even files that are already up to date");
                ui.checkbox(&mut self.sync_opts.prune, "Remove leftovers")
                    .on_hover_text("Delete copies of plugins that no longer exist");
                if ui.add_enabled(!scanning, egui::Button::new("⟳ Rescan")).clicked() {
                    self.rescan();
                }
                if scanning || syncing {
                    ui.spinner();
                    ui.label(if syncing { "Setting up…" } else { "Scanning…" });
                }
            });
            ui.label(
                RichText::new(format!(
                    "Point your DAW at  {}  ·  {}  ·  {}",
                    vst2_home().display(),
                    vst3_home().display(),
                    clap_home().display()
                ))
                .color(MUTED)
                .small(),
            );
            let report = self.sync_report.lock().unwrap().clone();
            if let Some(r) = report {
                let color = if r.ok { GOOD } else { BAD };
                if let Some(last) = r.lines.last() {
                    ui.label(RichText::new(last).color(color).strong());
                }
                egui::CollapsingHeader::new("Details").id_salt("sync_details").show(ui, |ui| {
                    egui::ScrollArea::vertical().max_height(120.0).show(ui, |ui| {
                        for l in &r.lines {
                            ui.label(RichText::new(l).monospace().small());
                        }
                    });
                });
            }
        });

        section(ui, "Plugins", |ui| {
            ui.horizontal(|ui| {
                ui.label("Filter:");
                ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("plugin name").desired_width(220.0));
            });
            let results = self.scan_results.lock().unwrap().clone();
            let Some(results) = results else {
                ui.spinner();
                return;
            };
            let filter = self.filter.to_lowercase();
            let mut rows = Vec::new();
            for (dir, res) in &results {
                for p in &res.plugins {
                    if filter.is_empty() || p.name().to_lowercase().contains(&filter) {
                        rows.push((dir.clone(), p.clone(), scan::status_of(p, &self.config, Some(&self.files))));
                    }
                }
            }
            if rows.is_empty() {
                ui.label(RichText::new("No plugins found in the folders.").color(MUTED));
                return;
            }
            rows.sort_by(|a, b| a.1.name().to_lowercase().cmp(&b.1.name().to_lowercase()));
            egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                egui::Grid::new("plugins_grid").striped(true).num_columns(4).spacing([18.0, 6.0]).show(ui, |ui| {
                    ui.label(RichText::new("Name").strong());
                    ui.label(RichText::new("Format").strong());
                    ui.label(RichText::new("Status").strong());
                    ui.label(RichText::new("Location").strong());
                    ui.end_row();
                    for (dir, p, st) in rows {
                        ui.label(RichText::new(p.name()).color(Color32::WHITE));
                        let fmt_color = match p.format() {
                            "VST2" => Color32::from_rgb(110, 190, 235),
                            "VST3" => Color32::from_rgb(205, 130, 230),
                            _ => Color32::from_rgb(235, 205, 100),
                        };
                        ui.label(RichText::new(p.kind_label()).color(fmt_color));
                        let c = match st {
                            Status::Synced => GOOD,
                            Status::NotSynced => MUTED,
                            Status::Symlink => WARN,
                            Status::Invalid => BAD,
                        };
                        ui.label(RichText::new(format!("● {}", st.label())).color(c));
                        let rel = p.original_path().strip_prefix(&dir).unwrap_or(p.original_path());
                        ui.label(RichText::new(rel.display().to_string()).color(MUTED).small());
                        ui.end_row();
                    }
                });
            });
        });
    }

    /// Search a whole Wine prefix (its drive C:) for plugins and offer the folders to add.
    fn whole_prefix_section(&mut self, ui: &mut egui::Ui) {
        if let Some((found, files)) = self.deep_result.lock().unwrap().take() {
            self.deep_msg = Some(if found.is_empty() {
                format!("Looked at {files} files and found no plugins. Did you install the plugin with Wine in this prefix?")
            } else {
                let total: usize = found.iter().map(|f| f.total()).sum();
                format!("Found {total} plugin(s) in {} folder(s) after looking at {files} files.", found.len())
            });
            self.deep_found = found
                .into_iter()
                .map(|f| {
                    let already = self.config.plugin_dirs.iter().any(|d| f.path.starts_with(d));
                    (f, !already)
                })
                .collect();
        }
        let busy = *self.deep_scanning.lock().unwrap();

        section(ui, "Scan the whole Wine drive (Windows C: drive)", |ui| {
            if self.prefixes.is_empty() {
                ui.label(
                    RichText::new("No Wine prefix yet. Install a plugin with  wine installer.exe  and come back.")
                        .color(MUTED),
                );
                if ui.small_button("Check again").clicked() {
                    self.prefixes = scan::find_prefixes();
                }
                return;
            }
            ui.horizontal(|ui| {
                ui.label("Where:");
                let all = self.prefixes.len();
                let label = |i: usize| {
                    if i == all { "All Wine prefixes".to_string() } else { self.prefixes[i].label.clone() }
                };
                if all == 1 {
                    self.prefix_idx = 0;
                    ui.label(RichText::new(format!("{}  ({})", self.prefixes[0].label, self.prefixes[0].drive_c.display())).color(Color32::WHITE));
                } else {
                egui::ComboBox::from_id_salt("prefix_pick")
                    .selected_text(label(self.prefix_idx.min(all)))
                    .width(280.0)
                    .show_ui(ui, |ui| {
                        for i in 0..=all {
                            ui.selectable_value(&mut self.prefix_idx, i, label(i));
                        }
                    });
                }
                let btn = egui::Button::new(RichText::new("🔍  Scan everything").strong().color(Color32::WHITE))
                    .fill(Color32::from_rgb(30, 110, 98));
                if ui.add_enabled(!busy, btn).clicked() {
                    let targets: Vec<PathBuf> = if self.prefix_idx >= all {
                        self.prefixes.iter().map(|p| p.drive_c.clone()).collect()
                    } else {
                        vec![self.prefixes[self.prefix_idx].drive_c.clone()]
                    };
                    self.deep_found.clear();
                    self.deep_msg = None;
                    spawn(&self.deep_scanning, &self.deep_result, move || {
                        let mut folders = Vec::new();
                        let mut files = 0;
                        for c in targets {
                            let (f, n) = scan::scan_prefix(&c);
                            folders.extend(f);
                            files += n;
                        }
                        (folders, files)
                    });
                }
                if busy {
                    ui.spinner();
                    ui.label("Scanning the whole C: drive… (this can take a moment)");
                }
            });
            ui.label(
                RichText::new("Looks for VST2, VST3 and CLAP plugins in every Windows folder except the system folder (C:\\windows).")
                    .color(MUTED)
                    .small(),
            );
            if let Some(m) = &self.deep_msg {
                ui.label(RichText::new(m).color(if self.deep_found.is_empty() { WARN } else { GOOD }));
            }
            if !self.deep_found.is_empty() {
                egui::Grid::new("deep_found").num_columns(3).spacing([14.0, 4.0]).striped(true).show(ui, |ui| {
                    for (f, checked) in &mut self.deep_found {
                        let already = self.config.plugin_dirs.iter().any(|d| f.path.starts_with(d));
                        let short = f
                            .path
                            .to_string_lossy()
                            .split("/drive_c/")
                            .nth(1)
                            .map(|r| format!("C:\\{}", r.replace('/', "\\")))
                            .unwrap_or_else(|| f.path.display().to_string());
                        ui.add_enabled(!already, egui::Checkbox::new(checked, RichText::new(short).monospace()));
                        let mut kinds = Vec::new();
                        if f.vst3 > 0 {
                            kinds.push(format!("{} VST3", f.vst3));
                        }
                        if f.vst2 > 0 {
                            kinds.push(format!("{} VST2", f.vst2));
                        }
                        if f.clap > 0 {
                            kinds.push(format!("{} CLAP", f.clap));
                        }
                        ui.label(RichText::new(kinds.join(" · ")).color(ACCENT));
                        ui.label(if already { RichText::new("already listed").color(MUTED).small() } else { RichText::new("") });
                        ui.end_row();
                    }
                });
                let chosen: Vec<PathBuf> = self
                    .deep_found
                    .iter()
                    .filter(|(f, c)| *c && !self.config.plugin_dirs.iter().any(|d| f.path.starts_with(d)))
                    .map(|(f, _)| f.path.clone())
                    .collect();
                let btn = egui::Button::new(
                    RichText::new(format!("➕  Add {} folder(s) to the list", chosen.len())).strong().color(Color32::WHITE),
                )
                .fill(Color32::from_rgb(30, 110, 98));
                if ui.add_enabled(!chosen.is_empty(), btn).clicked() {
                    for p in chosen {
                        if let Ok(c) = p.canonicalize() {
                            self.config.plugin_dirs.insert(c);
                        }
                    }
                    self.save_config();
                    self.rescan();
                    self.deep_msg = Some("Folders added. Now press 'Set up plugins'.".into());
                }
            }
        });
    }

    fn add_dir(&mut self, text: String) {
        let t = text.trim();
        let t = if let Some(rest) = t.strip_prefix("~/") { config::home().join(rest) } else { PathBuf::from(t) };
        if t.as_os_str().is_empty() {
            return;
        }
        match t.canonicalize() {
            Ok(p) if p.is_dir() => {
                self.config.plugin_dirs.insert(p);
                self.save_config();
                self.new_dir.clear();
                self.dir_msg = None;
                self.rescan();
            }
            Ok(_) => self.dir_msg = Some("That is not a folder.".into()),
            Err(_) => self.dir_msg = Some("Folder not found.".into()),
        }
    }

    // ------------------------------------------------------------------ fix tab

    fn fix_tab(&mut self, ui: &mut egui::Ui) {
        let wine = self.wine.lock().unwrap().clone();
        section(ui, "What is wrong with new Wine versions", |ui| {
            match &wine {
                Some(w) if w.needs_fix() && self.has_fix => {
                    ui.label(
                        RichText::new(format!(
                            "You have {} and the installed yabridge already has the window fix. Open your plugins in the DAW and report any remaining problems.",
                            w.version_text.clone().unwrap_or_default()
                        ))
                        .color(GOOD),
                    );
                }
                Some(w) if w.needs_fix() => {
                    ui.label(
                        RichText::new(format!(
                            "You have {}. Since Wine 9.22, Wine manages windows more strictly, and yabridge 5.1.1 leaves plugin windows with offset clicks, menus in the wrong place and black screens.",
                            w.version_text.clone().unwrap_or_default()
                        ))
                        .color(WARN),
                    );
                }
                Some(w) if w.version.is_some() => {
                    ui.label(RichText::new(format!("You have {} — older than 9.22; the fix is not required, but it does no harm.", w.version_text.clone().unwrap_or_default())).color(GOOD));
                }
                Some(w) => {
                    ui.label(RichText::new(w.error.clone().unwrap_or("Wine not found.".into())).color(BAD));
                }
                None => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Checking Wine…");
                    });
                }
            }
            ui.add_space(4.0);
            ui.label(RichText::new("What the fix changes in the part of yabridge that embeds the plugin window in your DAW:").strong());
            for (title, text) in [
                ("Correct size", "tells Wine the plugin window's real size (it used to send the DAW window's size, or 0×0)."),
                ("Correct position", "follows every surrounding window, including the frame, so moving the DAW no longer offsets clicks or menus."),
                ("Answers Wine", "every time Wine changes its window it gets the reply a window manager would send."),
                ("Hide and show again", "marks the window as hidden, so reopening a plugin no longer shows a blank editor."),
                ("Mouse enter", "re-checks the position when the mouse enters the plugin."),
                ("Off-screen windows", "signed maths, so it no longer breaks when the window is dragged past the top/left edge."),
                ("No active window", "no longer reads garbage when no window is active."),
            ] {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("✔").color(ACCENT));
                    ui.label(RichText::new(title).strong().color(Color32::WHITE));
                    ui.label(RichText::new(text).color(MUTED));
                });
            }
        });

        section(ui, "Apply the fix and build", |ui| {
            ui.label("yabridge source code (the downloaded .zip or an unpacked folder):");
            ui.add(egui::TextEdit::singleline(&mut self.source_path).desired_width(f32::INFINITY).hint_text("~/Downloads/yabridge-master.zip"));
            ui.checkbox(&mut self.install_after, "Install when done (into ~/.local/share/yabridge)");
            let running = self.build_job.is_running();
            ui.horizontal(|ui| {
                let btn = egui::Button::new(RichText::new("🔧  Fix and build").strong().color(Color32::WHITE))
                    .fill(Color32::from_rgb(30, 110, 98));
                if ui.add_enabled(!running && !self.source_path.trim().is_empty(), btn).clicked() {
                    let p = self.source_path.trim();
                    let p = if let Some(rest) = p.strip_prefix("~/") { config::home().join(rest) } else { PathBuf::from(p) };
                    fixer::start_build(self.build_job.clone(), p, self.install_after);
                }
                if ui.button("Save the patch only").clicked() {
                    let dest = config::work_dir().join("wine-editor-fix.patch");
                    let r = std::fs::create_dir_all(config::work_dir()).and_then(|_| std::fs::write(&dest, fixer::FIX_PATCH));
                    self.patch_msg = Some(match r {
                        Ok(()) => format!("Patch saved to {} (apply with patch -p1).", dest.display()),
                        Err(e) => format!("Could not save: {e}"),
                    });
                }
                if running {
                    ui.spinner();
                    ui.label("Working…");
                }
                if let Some(ok) = *self.build_job.result.lock().unwrap() {
                    if !running {
                        ui.label(if ok { RichText::new("Done").color(GOOD) } else { RichText::new("Stopped with an error").color(BAD) });
                        if ok {
                            self.files = self.config.files();
                            self.has_fix = fixer::installed_has_fix(&self.files);
                        }
                    }
                }
            });
            if let Some(m) = &self.patch_msg {
                ui.label(RichText::new(m).color(MUTED));
            }
            let log = self.build_job.log.lock().unwrap().clone();
            if !log.is_empty() {
                egui::Frame::default().fill(Color32::from_rgb(14, 16, 19)).inner_margin(8).corner_radius(6).show(ui, |ui| {
                    egui::ScrollArea::vertical().max_height(170.0).stick_to_bottom(true).auto_shrink([false, true]).show(ui, |ui| {
                        for l in &log {
                            let c = if l.starts_with('✖') { BAD } else if l.starts_with('✔') { GOOD } else { Color32::from_gray(200) };
                            ui.label(RichText::new(l).monospace().small().color(c));
                        }
                    });
                });
            }
        });

        section(ui, "Tools needed to build", |ui| {
            egui::Grid::new("tools").num_columns(3).spacing([16.0, 4.0]).show(ui, |ui| {
                for t in &self.tools {
                    ui.label(if t.found.is_some() { RichText::new("✔").color(GOOD) } else { RichText::new("✖").color(BAD) });
                    ui.label(RichText::new(t.name).monospace().color(Color32::WHITE));
                    ui.label(RichText::new(t.why).color(MUTED));
                    ui.end_row();
                }
            });
            if ui.small_button("Check again").clicked() {
                self.tools = fixer::check_tools();
            }
        });
    }

    // ------------------------------------------------------------------ options tab

    fn options_tab(&mut self, ui: &mut egui::Ui) {
        let homes = [vst2_home(), vst3_home(), clap_home()];
        let examples = ["Plugin Name.so", "Plugin Name.vst3", "Plugin Name.clap"];
        if self.compat_loaded_for != Some(self.compat_kind) {
            match compat::load(&homes[self.compat_kind]) {
                Ok(e) => {
                    self.compat_entries = e;
                    self.compat_msg = None;
                }
                Err(e) => {
                    self.compat_entries.clear();
                    self.compat_msg = Some((false, e));
                }
            }
            self.compat_selected = if self.compat_entries.is_empty() { None } else { Some(0) };
            self.compat_loaded_for = Some(self.compat_kind);
        }

        section(ui, "Compatibility options", |ui| {
            ui.horizontal(|ui| {
                for (i, name) in ["VST2", "VST3", "CLAP"].iter().enumerate() {
                    ui.selectable_value(&mut self.compat_kind, i, *name);
                }
                ui.label(RichText::new(compat::file_for(&homes[self.compat_kind]).display().to_string()).color(MUTED).small());
            });
            ui.label(RichText::new("Each entry applies to one plugin (or a whole folder) inside this folder. Only use these when a plugin misbehaves.").color(MUTED));
        });

        ui.columns(2, |cols| {
            let ui = &mut cols[0];
            section(ui, "Entries", |ui| {
                if self.compat_entries.is_empty() {
                    ui.label(RichText::new("No entries.").color(MUTED));
                }
                let mut remove = None;
                for (i, e) in self.compat_entries.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if ui.selectable_label(self.compat_selected == Some(i), &e.pattern).clicked() {
                            self.compat_selected = Some(i);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("✖").on_hover_text("Delete entry").clicked() {
                                remove = Some(i);
                            }
                        });
                    });
                }
                if let Some(i) = remove {
                    self.compat_entries.remove(i);
                    self.compat_selected = None;
                }
                ui.separator();
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.compat_new_pattern).hint_text(examples[self.compat_kind]).desired_width(200.0));
                    if ui.button("Add").clicked() && !self.compat_new_pattern.trim().is_empty() {
                        self.compat_entries.push(Entry { pattern: self.compat_new_pattern.trim().into(), ..Default::default() });
                        self.compat_selected = Some(self.compat_entries.len() - 1);
                        self.compat_new_pattern.clear();
                    }
                });
                if ui.button("💾  Save").clicked() {
                    self.compat_msg = Some(match compat::save(&homes[self.compat_kind], &self.compat_entries) {
                        Ok(()) => (true, "Saved. Reopen the plugin in your DAW to apply.".into()),
                        Err(e) => (false, e),
                    });
                }
                if let Some((ok, m)) = &self.compat_msg {
                    ui.label(RichText::new(m).color(if *ok { GOOD } else { BAD }));
                }
            });
            let ui = &mut cols[1];
            section(ui, "Options", |ui| {
                let Some(e) = self.compat_selected.and_then(|i| self.compat_entries.get_mut(i)) else {
                    ui.label(RichText::new("Pick an entry on the left.").color(MUTED));
                    return;
                };
                ui.label(RichText::new(&e.pattern).strong().color(Color32::WHITE));
                ui.horizontal(|ui| {
                    ui.label("Group:");
                    ui.add(egui::TextEdit::singleline(&mut e.group).hint_text("e.g. fabfilter").desired_width(150.0));
                })
                .response
                .on_hover_text("Plugins in the same group run in one process and can share data");
                ui.checkbox(&mut e.editor_force_dnd, "Force drag-and-drop (REAPER)");
                ui.checkbox(&mut e.editor_disable_host_scaling, "Ignore the DAW's HiDPI scaling");
                ui.checkbox(&mut e.hide_daw, "Hide the DAW's name from the plugin");
                ui.checkbox(&mut e.disable_pipes, "Disable output pipes (Gorilla Engine, ujam)");
                ui.checkbox(&mut e.vst3_prefer_32bit, "Prefer the 32-bit version (VST3)");
                let mut custom = e.frame_rate.is_some();
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut custom, "Frames per second:").changed() {
                        e.frame_rate = if custom { Some(DEFAULT_FRAME_RATE) } else { None };
                    }
                    let mut v = e.frame_rate.unwrap_or(DEFAULT_FRAME_RATE);
                    if ui.add_enabled(custom, egui::Slider::new(&mut v, 10.0..=144.0).integer()).changed() {
                        e.frame_rate = Some(v);
                    }
                });
                if e.uses_removed_option() {
                    ui.label(RichText::new("This entry has old options (editor_xembed / editor_coordinate_hack) that no longer exist; they will be removed on save.").color(WARN));
                }
            });
        });
    }

    // ------------------------------------------------------------------ settings tab

    fn settings_tab(&mut self, ui: &mut egui::Ui) {
        if let Some(e) = &self.config_error {
            ui.label(RichText::new(e).color(BAD));
        }
        section(ui, "Where yabridge is", |ui| {
            let mut auto = self.config.yabridge_home.is_none();
            ui.horizontal(|ui| {
                if ui.radio_value(&mut auto, true, "Find automatically").changed() {
                    self.config.yabridge_home = None;
                    self.save_config();
                }
                if ui.radio_value(&mut auto, false, "Chosen folder:").changed() && !self.manual_path.is_empty() {
                    self.config.yabridge_home = Some(PathBuf::from(&self.manual_path));
                    self.save_config();
                }
                let r = ui.add_enabled(!auto, egui::TextEdit::singleline(&mut self.manual_path).desired_width(360.0));
                if r.lost_focus() && !auto {
                    self.config.yabridge_home = Some(PathBuf::from(self.manual_path.trim()));
                    self.save_config();
                }
            });
            let f = &self.files;
            let line = |ui: &mut egui::Ui, name: &str, v: Option<String>| {
                ui.horizontal(|ui| {
                    ui.label(if v.is_some() { RichText::new("✔").color(GOOD) } else { RichText::new("✖").color(BAD) });
                    ui.label(RichText::new(name).monospace());
                    ui.label(RichText::new(v.unwrap_or("not found".into())).color(MUTED).small());
                });
            };
            let fmt = |o: &Option<(PathBuf, config::Arch)>| o.as_ref().map(|(p, a)| format!("{} ({})", p.display(), a.label()));
            line(ui, config::VST2_CHAINLOADER_NAME, fmt(&f.vst2_chainloader));
            line(ui, config::VST3_CHAINLOADER_NAME, fmt(&f.vst3_chainloader));
            line(ui, config::CLAP_CHAINLOADER_NAME, fmt(&f.clap_chainloader));
            line(ui, config::HOST_EXE_NAME, f.host_exe.as_ref().map(|p| p.display().to_string()));
            line(ui, config::HOST_32_EXE_NAME, f.host_32_exe.as_ref().map(|p| p.display().to_string()));
            ui.horizontal(|ui| {
                let busy = Arc::new(Mutex::new(false));
                if ui.button("Test yabridge with Wine").clicked() {
                    let mut cfg = self.config.clone();
                    spawn(&busy, &self.verify_msg, move || fixer::verify_host(&mut cfg));
                }
                if let Some(r) = self.verify_msg.lock().unwrap().as_ref() {
                    match r {
                        Ok(m) => ui.label(RichText::new(m).color(GOOD)),
                        Err(m) => ui.label(RichText::new(m).color(BAD)),
                    };
                }
            });
        });

        section(ui, "Plugin display in time with the sound (REAPER)", |ui| {
            ui.label(
                "Drum machines and sequencers (Roland TR-808, TR-707…) draw their step lights from the audio \
                 they are processing. Two REAPER settings make them run ahead of what you hear, or skip steps:",
            );
            ui.add_space(4.0);
            ui.label(RichText::new("1. Anticipative FX processing").strong());
            ui.label(
                "REAPER computes plugins ahead of time, so the display can be about 0.3 s early. Right-click the \
                 track > Track performance options > Prevent anticipative FX (or turn off Anticipative FX \
                 processing under Preferences > Audio > Buffering for all tracks).",
            );
            ui.add_space(4.0);
            ui.label(RichText::new("2. Audio latency").strong());
            ui.label(format!(
                "Through PipeWire's PulseAudio layer REAPER can get about 150 ms of latency and only handles audio \
                 about 12 times per second, so the display jumps and skips steps. Starting REAPER with \
                 PULSE_LATENCY_MSEC={} fixes that.",
                daw::LOW_LATENCY_MSEC
            ));
            ui.horizontal(|ui| {
                match &self.reaper_path {
                    Some(reaper) => {
                        ui.label(RichText::new("✔").color(GOOD));
                        ui.label(RichText::new(reaper.display().to_string()).monospace());
                        if ui.button("Add \"REAPER (low latency)\" to the app menu").clicked() {
                            self.daw_msg = Some(daw::create_low_latency_launcher(reaper).map(|p| {
                                format!("Added. Open \"REAPER (low latency)\" from the app menu ({})", p.display())
                            }));
                        }
                        if daw::launcher_path().exists() && ui.button("Remove it").clicked() {
                            self.daw_msg = Some(daw::remove_low_latency_launcher().map(|_| "Removed".to_string()));
                        }
                    }
                    None => {
                        ui.label(RichText::new("✖").color(BAD));
                        ui.label("REAPER not found");
                        if ui.small_button("Look again").clicked() {
                            self.reaper_path = daw::find_reaper();
                        }
                    }
                }
            });
            if let Some(r) = &self.daw_msg {
                match r {
                    Ok(m) => ui.label(RichText::new(m).color(GOOD)),
                    Err(m) => ui.label(RichText::new(m).color(BAD)),
                };
            }
            ui.label(
                RichText::new(
                    "Measured with the TR-808 in REAPER: 310 ms early and 1 in 5 steps skipped before; \
                     about 30 ms and no skipped steps with both changes.",
                )
                .color(MUTED)
                .small(),
            );
        });

        section(ui, "Plugins VST2", |ui| {
            let mut loc = self.config.vst2_location;
            ui.radio_value(&mut loc, Vst2Location::Centralized, format!("Gather them all in {} (recommended)", vst2_home().display()));
            ui.radio_value(&mut loc, Vst2Location::Inline, "Next to each .dll file (legacy mode)");
            if loc != self.config.vst2_location {
                self.config.vst2_location = loc;
                self.save_config();
            }
            let mut nv = self.config.no_verify;
            if ui.checkbox(&mut nv, "Skip the checks after setting up").changed() {
                self.config.no_verify = nv;
                self.save_config();
            }
        });

        section(ui, "Ignore files or folders", |ui| {
            let mut remove = None;
            for p in &self.config.blacklist {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(p.display().to_string()).monospace());
                    if ui.small_button("Remove").clicked() {
                        remove = Some(p.clone());
                    }
                });
            }
            if let Some(p) = remove {
                self.config.blacklist.remove(&p);
                self.save_config();
                self.rescan();
            }
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.new_blacklist).hint_text("path to ignore").desired_width(360.0));
                if ui.button("Ignore").clicked() {
                    if let Ok(p) = PathBuf::from(self.new_blacklist.trim()).canonicalize() {
                        self.config.blacklist.insert(p);
                        self.new_blacklist.clear();
                        self.save_config();
                        self.rescan();
                    }
                }
                if !self.config.blacklist.is_empty() && ui.button("Clear list").clicked() {
                    self.config.blacklist.clear();
                    self.save_config();
                    self.rescan();
                }
            });
            ui.label(RichText::new(format!("Settings are saved in {}", config::config_file().display())).color(MUTED).small());
        });
    }

    fn handle_screenshot(&mut self, ctx: &egui::Context) {
        let Some(path) = self.screenshot.clone() else { return };
        self.frame += 1;
        ctx.request_repaint();
        if self.frame >= 120 && !self.shot_requested {
            self.shot_requested = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
        }
        let image = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(image) = image {
            let [w, h] = image.size;
            let mut buf = Vec::with_capacity(w * h * 4);
            for px in &image.pixels {
                buf.extend_from_slice(&px.to_array());
            }
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            match image::RgbaImage::from_raw(w as u32, h as u32, buf) {
                Some(img) => {
                    if let Err(e) = img.save(&path) {
                        eprintln!("Could not save the picture: {e}");
                    }
                }
                None => eprintln!("Invalid picture"),
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

fn card(ui: &mut egui::Ui, title: &str, value: &str, sub: &str, color: Color32) {
    egui::Frame::default().fill(PANEL).corner_radius(8).inner_margin(10).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(title).color(MUTED).small());
        ui.label(RichText::new(value).size(18.0).strong().color(color));
        ui.label(RichText::new(sub).color(MUTED).small());
    });
}

fn section(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::default().fill(PANEL).corner_radius(8).inner_margin(12).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(title).size(16.0).strong().color(Color32::WHITE));
        ui.add_space(2.0);
        add(ui);
    });
    ui.add_space(6.0);
}

impl eframe::App for BridgeApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_screenshot(ctx);
        if *self.scanning.lock().unwrap() || *self.deep_scanning.lock().unwrap() || *self.syncing.lock().unwrap() || self.build_job.is_running() || self.wine.lock().unwrap().is_none() {
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
        }
        // After a sync finished, refresh the plugin list once so the states update
        if self.rescan_after_sync && !*self.syncing.lock().unwrap() {
            self.rescan_after_sync = false;
            self.files = self.config.files();
            self.rescan();
        }

        egui::TopBottomPanel::top("header").frame(egui::Frame::default().fill(Color32::from_rgb(18, 20, 24)).inner_margin(egui::Margin::symmetric(16, 8))).show(ctx, |ui| {
            self.header(ui);
        });
        egui::CentralPanel::default().frame(egui::Frame::default().fill(Color32::from_rgb(22, 25, 30)).inner_margin(14)).show(ctx, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| match self.tab {
                Tab::Plugins => self.plugins_tab(ui),
                Tab::Fix => self.fix_tab(ui),
                Tab::Options => self.options_tab(ui),
                Tab::Settings => self.settings_tab(ui),
            });
        });
    }
}
