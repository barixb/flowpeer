use crate::{
    DesktopBackend,
    model::*,
    native_dialog::{self, Picker},
    worker::{self, Bridge, Event},
};
use eframe::egui::{self, Align, Color32, Layout, Pos2, Rect, RichText, Sense, Stroke, Vec2};
#[path = "ui/chart.rs"]
mod chart;
#[path = "ui/details.rs"]
mod details;
#[path = "ui/dialogs.rs"]
mod dialogs;
#[path = "ui/flags.rs"]
mod flags;
#[path = "ui/geography.rs"]
mod geography;
#[path = "ui/icons.rs"]
mod icons;
#[path = "ui/import_form.rs"]
mod import_form;
#[path = "ui/layout.rs"]
mod layout;
#[path = "ui/palette.rs"]
mod palette;
#[path = "ui/peer_card.rs"]
mod peer_card;
#[path = "ui/preferences.rs"]
mod preferences;
#[cfg(test)]
#[path = "ui/regression.rs"]
mod regression;
#[path = "ui/transfers.rs"]
mod transfers;
use icons::*;
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};
use transfers::TorrentQuery;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Language {
    Italian,
    English,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Transfers,
    Map,
    Statistics,
    Diagnostics,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    General,
    Files,
    Peers,
    Pieces,
    Trackers,
}

pub(crate) fn run(backend: Box<dyn DesktopBackend>, source: Option<String>) -> Result<(), String> {
    let (bridge, join) = worker::spawn(backend)?;
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_icon(application_icon())
            .with_inner_size([1500.0, 860.0])
            .with_min_inner_size([820.0, 560.0]),
        ..Default::default()
    };
    let result = eframe::run_native(
        "flowpeer",
        native_options,
        Box::new(move |cc| {
            configure_style(&cc.egui_ctx);
            let mut desktop = Desktop::new(bridge);
            if let Some(source) = source {
                desktop.add_magnet = source.starts_with("magnet:");
                desktop.add_input = source;
                desktop.add_open = true;
            }
            Ok(Box::new(desktop))
        }),
    )
    .map_err(|e| format!("Cannot open native desktop: {e}"));
    let _ = join.join();
    result
}

fn application_icon() -> std::sync::Arc<egui::IconData> {
    static ICON: std::sync::OnceLock<std::sync::Arc<egui::IconData>> = std::sync::OnceLock::new();
    ICON.get_or_init(|| {
        let bitmap = image::load_from_memory(include_bytes!("../../../assets/flowpeer-icon.png"))
            .expect("embedded flowpeer icon")
            .into_rgba8();
        std::sync::Arc::new(egui::IconData {
            width: bitmap.width(),
            height: bitmap.height(),
            rgba: bitmap.into_raw(),
        })
    })
    .clone()
}
fn brand_logo(ui: &mut egui::Ui) {
    let id = egui::Id::new("flowpeer-brand-logo");
    let texture = ui
        .ctx()
        .data(|data| data.get_temp::<egui::TextureHandle>(id));
    let texture = texture.unwrap_or_else(|| {
        let bitmap = image::load_from_memory(include_bytes!("../../../assets/flowpeer-logo.png"))
            .expect("embedded flowpeer logo")
            .into_rgba8();
        let pixels = egui::ColorImage::from_rgba_unmultiplied(
            [bitmap.width() as usize, bitmap.height() as usize],
            bitmap.as_raw(),
        );
        let texture = ui
            .ctx()
            .load_texture("flowpeer-logo", pixels, egui::TextureOptions::LINEAR);
        ui.ctx()
            .data_mut(|data| data.insert_temp(id, texture.clone()));
        texture
    });
    ui.add(egui::Image::new(&texture).fit_to_exact_size(Vec2::new(34.0, 19.0)));
}

struct Desktop {
    bridge: Bridge,
    snapshot: DesktopSnapshot,
    language: Language,
    view: View,
    tab: Tab,
    selected: Option<u128>,
    selected_peer: Option<u128>,
    text_filter: String,
    add_open: bool,
    add_magnet: bool,
    add_input: String,
    add_destination: String,
    picker: Option<(Picker, native_dialog::PickerReceiver)>,
    setting_picker: Option<String>,
    import_submitting: bool,
    settings_open: bool,
    sidebar_open: bool,
    details_open: bool,
    table_fraction: f32,
    columns: [bool; 12],
    widths: [f32; 12],
    query: TorrentQuery,
    hide_ip: bool,
    map_tiles: crate::map_tiles::MapTiles,
    map_client_selected: bool,
    map_popup_pos: Option<Pos2>,
    popup_screen_position: Option<Pos2>,
    popup_reposition: bool,
    map_cluster: Vec<u128>,
    popup_peer_host: Option<String>,
    pending_file_selection: Option<details::FileSelectionChange>,
    edit_labels: Option<u128>,
    category_draft: String,
    tags_draft: String,
    remove_torrent: Option<u128>,
    import_preview: Option<Result<ImportPreview, String>>,
    preview_source: String,
    preview_pending: bool,
    preview_changed: Instant,
    preview_requested: String,
    add_remove_on_complete: bool,
    setting_category: String,
    advanced_settings: bool,
    action_result: Option<Result<String, String>>,
    last_refresh: Instant,
    last_snapshot: Option<Instant>,
    setting_filter: String,
    setting_drafts: BTreeMap<String, String>,
    peer_filter: PeerFilter,
    viewport: MapViewport,
    last_subscription: String,
    trace_seconds: u64,
    trace_mib: u64,
    peer_input: String,
    applied_ui_preferences: BTreeMap<String, String>,
    peer_widths: [f32; 7],
    peer_sort: Option<(usize, bool)>,
    flag_textures: BTreeMap<String, egui::TextureHandle>,
    closed_folders: std::collections::BTreeSet<String>,
    sidebar_width: f32,
    map_list_open: bool,
    layout_loaded: bool,
    layout_saved: String,
    layout_changed_at: Instant,
    layout_candidate: String,
    layout_waiting: Option<String>,
}

impl Desktop {
    fn new(bridge: Bridge) -> Self {
        bridge.refresh();
        Self {
            bridge,
            snapshot: DesktopSnapshot {
                status: "Connecting to application service…".into(),
                ..Default::default()
            },
            language: Language::Italian,
            view: View::Transfers,
            tab: Tab::General,
            selected: None,
            selected_peer: None,
            text_filter: String::new(),
            add_open: false,
            add_magnet: false,
            add_input: String::new(),
            add_destination: String::new(),
            picker: None,
            setting_picker: None,
            import_submitting: false,
            settings_open: false,
            sidebar_open: true,
            details_open: true,
            table_fraction: 0.53,
            columns: [true; 12],
            widths: [
                300.0, 90.0, 110.0, 125.0, 65.0, 65.0, 105.0, 105.0, 75.0, 60.0, 100.0, 100.0,
            ],
            query: TorrentQuery::default(),
            hide_ip: false,
            map_tiles: crate::map_tiles::MapTiles::default(),
            map_client_selected: false,
            map_popup_pos: None,
            popup_screen_position: None,
            popup_reposition: false,
            map_cluster: Vec::new(),
            popup_peer_host: None,
            pending_file_selection: None,
            edit_labels: None,
            category_draft: String::new(),
            tags_draft: String::new(),
            remove_torrent: None,
            import_preview: None,
            preview_source: String::new(),
            preview_pending: false,
            preview_changed: Instant::now(),
            preview_requested: String::new(),
            add_remove_on_complete: false,
            setting_category: "ui".into(),
            advanced_settings: false,
            action_result: None,
            last_refresh: Instant::now(),
            last_snapshot: None,
            setting_filter: String::new(),
            setting_drafts: BTreeMap::new(),
            peer_filter: PeerFilter::default(),
            viewport: MapViewport::default(),
            last_subscription: String::new(),
            trace_seconds: 30,
            trace_mib: 16,
            peer_input: String::new(),
            applied_ui_preferences: BTreeMap::new(),
            peer_widths: [65.0, 190.0, 85.0, 170.0, 105.0, 105.0, 220.0],
            peer_sort: None,
            flag_textures: BTreeMap::new(),
            closed_folders: Default::default(),
            sidebar_width: 172.0,
            map_list_open: false,
            layout_loaded: false,
            layout_saved: String::new(),
            layout_candidate: String::new(),
            layout_waiting: None,
            layout_changed_at: Instant::now(),
        }
    }

    fn text<'a>(&self, it: &'a str, en: &'a str) -> &'a str {
        if self.language == Language::Italian {
            it
        } else {
            en
        }
    }
    fn save_ui(&mut self, key: &str, value: impl ToString) {
        self.submit(DesktopAction::SetParameter {
            key: key.into(),
            value: value.to_string(),
            torrent_id: None,
        });
    }
    fn apply_preferences(&mut self, ctx: &egui::Context) {
        if !self.layout_loaded {
            if let Some(value) = self
                .snapshot
                .settings
                .iter()
                .find(|s| s.key == "ui.layout")
                .map(|s| s.requested_value.clone())
            {
                self.restore_layout(ctx, &value);
            }
        }

        for setting in &self.snapshot.settings {
            if !setting.key.starts_with("ui.")
                || self.applied_ui_preferences.get(&setting.key) == Some(&setting.requested_value)
            {
                continue;
            }
            let value = setting.requested_value.as_str();
            match setting.key.as_str() {
                "ui.language" => {
                    self.language = if value == "en" {
                        Language::English
                    } else {
                        Language::Italian
                    }
                }
                "ui.theme" => ctx.set_theme(match value {
                    "light" => egui::ThemePreference::Light,
                    "dark" => egui::ThemePreference::Dark,
                    _ => egui::ThemePreference::System,
                }),
                "ui.zoom_percent" => {
                    if let Ok(value) = value.parse::<f32>() {
                        ctx.set_zoom_factor((value / 100.0).clamp(0.85, 2.0));
                    }
                }
                "ui.sidebar" => self.sidebar_open = value == "true",
                "ui.details" => self.details_open = value == "true",
                "ui.hide_ip" => self.hide_ip = value == "true",
                _ => {}
            }
            self.applied_ui_preferences
                .insert(setting.key.clone(), setting.requested_value.clone());
        }
        if self.add_open && self.add_destination.is_empty() {
            self.add_destination = self
                .snapshot
                .settings
                .iter()
                .find(|s| s.key == "storage.download_directory")
                .map(|s| s.requested_value.clone())
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| self.snapshot.default_download_directory.clone());
        }
    }
    fn submit(&mut self, action: DesktopAction) {
        match self.bridge.send(action) {
            Ok(()) => {
                self.action_result = Some(Ok(self
                    .text(
                        "Richiesta accodata; attendo l'esito del servizio.",
                        "Request queued; waiting for the service result.",
                    )
                    .into()))
            }
            Err(e) => self.action_result = Some(Err(e)),
        }
    }

    fn receive(&mut self) {
        for _ in 0..64 {
            let Ok(event) = self.bridge.events.try_recv() else {
                break;
            };
            match event {
                Event::LayoutSaved(value, result) => {
                    self.layout_waiting = None;
                    if result.is_ok() {
                        self.layout_saved = value;
                    } else {
                        self.action_result = Some(result);
                    }
                }
                Event::Imported(result) => {
                    self.import_submitting = false;
                    if result.is_ok() {
                        self.add_open = false;
                        self.add_input.clear();
                        self.preview_requested.clear();
                        self.import_preview = None;
                    }
                    self.action_result = Some(result);
                    self.bridge.refresh();
                }
                Event::Preview(source, result) => {
                    if source == self.preview_source {
                        self.preview_pending = false;
                        self.import_preview = Some(result);
                    }
                }
                Event::Snapshot(Ok(snapshot)) => {
                    let new_session = snapshot.session_id != self.snapshot.session_id
                        || snapshot.generation != self.snapshot.generation;
                    if !new_session && snapshot.revision < self.snapshot.revision {
                        continue;
                    }
                    if new_session {
                        self.selected_peer = None;
                        self.popup_peer_host = None;
                        self.map_popup_pos = None;
                        self.selected = None;
                        self.viewport = MapViewport::default();
                    }
                    if self
                        .selected
                        .is_some_and(|id| !snapshot.torrents.iter().any(|t| t.id == id))
                    {
                        self.selected = None;
                    }
                    if self
                        .selected_peer
                        .is_some_and(|id| !snapshot.peers.iter().any(|p| p.connection_id == id))
                    {
                        self.selected_peer = self.popup_peer_host.as_ref().and_then(|host| {
                            snapshot
                                .peers
                                .iter()
                                .find(|p| geography::peer_host(&p.endpoint) == *host)
                                .map(|p| p.connection_id)
                        });
                    }
                    if let Some(host) = &self.popup_peer_host {
                        if self.map_popup_pos.is_some() && self.selected_peer.is_none() {
                            self.selected_peer = snapshot
                                .peers
                                .iter()
                                .find(|p| geography::peer_host(&p.endpoint) == *host)
                                .map(|p| p.connection_id);
                        }
                    }
                    if self
                        .peer_filter
                        .torrent_id
                        .is_some_and(|id| !snapshot.torrents.iter().any(|t| t.id == id))
                    {
                        self.peer_filter.torrent_id = None;
                    }
                    for s in &snapshot.settings {
                        let previous = self
                            .snapshot
                            .settings
                            .iter()
                            .find(|old| old.key == s.key)
                            .map(|old| old.requested_value.as_str());
                        let draft = self
                            .setting_drafts
                            .entry(s.key.clone())
                            .or_insert_with(|| s.requested_value.clone());
                        if new_session || previous.is_some_and(|value| value == draft) {
                            *draft = s.requested_value.clone();
                        }
                    }
                    self.snapshot = *snapshot;
                    self.last_snapshot = Some(Instant::now());
                }
                Event::Snapshot(Err(e)) => self.action_result = Some(Err(e)),
                Event::Result(result) => {
                    self.action_result = Some(result);
                    self.bridge.refresh();
                }
            }
        }
    }

    fn begin_import(&mut self, magnet: bool) {
        if self.picker.is_some() {
            self.add_open = true;
            return;
        }
        self.import_preview = None;
        self.preview_requested.clear();
        self.preview_source.clear();
        self.add_remove_on_complete = false;
        self.add_magnet = magnet;
        self.add_input.clear();
        self.add_destination = self
            .snapshot
            .settings
            .iter()
            .find(|s| s.key == "storage.download_directory")
            .map(|s| s.requested_value.clone())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| self.snapshot.default_download_directory.clone());
        self.add_open = true;
    }
    fn pick(&mut self, kind: Picker) {
        if self.picker.is_none() {
            match native_dialog::spawn(kind) {
                Ok(receiver) => self.picker = Some((kind, receiver)),
                Err(error) => self.action_result = Some(Err(error)),
            }
        }
    }
    fn receive_picker(&mut self) {
        let result = self
            .picker
            .as_ref()
            .and_then(|(kind, receiver)| match receiver.try_recv() {
                Ok(value) => Some((*kind, value)),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    Some((*kind, Err("File dialog worker stopped".into())))
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
            });
        if let Some((kind, result)) = result {
            self.picker = None;
            if let Some(key) = self.setting_picker.take() {
                match result {
                    Ok(Some(path)) => {
                        self.setting_drafts.insert(key, path);
                    }
                    Err(error) => self.action_result = Some(Err(error)),
                    _ => {}
                }
                return;
            }
            if !self.add_open {
                return;
            }
            match result {
                Ok(Some(path)) => match kind {
                    Picker::Torrent => self.add_input = path,
                    Picker::Folder => self.add_destination = path,
                    Picker::File => {}
                },
                Ok(None) => {}
                Err(error) => self.action_result = Some(Err(error)),
            }
        }
    }

    fn diagnostics(&mut self, ui: &mut egui::Ui) {
        ui.heading(self.text(
            "Diagnostica e registrazioni temporanee",
            "Diagnostics and temporary traces",
        ));
        ui.label(self.text(
            "Le registrazioni hanno durata e spazio massimi espliciti.",
            "Traces have explicit duration and storage limits.",
        ));
        ui.horizontal_wrapped(|ui| {
            ui.label(self.text("Durata (s)", "Duration (s)"));
            ui.add(egui::DragValue::new(&mut self.trace_seconds).range(1..=86400));
            ui.label("Max MiB");
            ui.add(egui::DragValue::new(&mut self.trace_mib).range(1..=4096));
            if ui.button(self.text("Avvia trace", "Start trace")).clicked() {
                self.submit(DesktopAction::StartTrace {
                    torrent_id: self.selected,
                    duration_secs: self.trace_seconds,
                    max_bytes: self.trace_mib.saturating_mul(1024 * 1024),
                });
            }
            if ui.button(self.text("Ferma trace", "Stop trace")).clicked() {
                self.submit(DesktopAction::StopTrace {
                    torrent_id: self.selected,
                });
            }
        });
        ui.separator();
        egui::ScrollArea::vertical().show(ui, |ui| {
            for line in &self.snapshot.diagnostics {
                ui.label(RichText::new(line).monospace());
            }
            if self.snapshot.diagnostics.is_empty() {
                ui.label(self.text(
                    "Nessun messaggio diagnostico nello snapshot.",
                    "No diagnostic messages in this snapshot.",
                ));
            }
        });
    }
}

impl eframe::App for Desktop {
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        if self.layout_loaded
            && !self.layout_candidate.is_empty()
            && self.layout_candidate != self.layout_saved
        {
            let _ = self.bridge.send(DesktopAction::SaveLayout {
                value: self.layout_candidate.clone(),
            });
        }
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.receive();
        self.apply_preferences(ctx);
        self.receive_picker();
        let refresh_ms = self
            .snapshot
            .settings
            .iter()
            .find(|s| s.key == "ui.refresh_ms")
            .and_then(|s| s.requested_value.parse::<u64>().ok())
            .unwrap_or(1000)
            .clamp(100, 60_000);
        let refresh_ms =
            if self.view == View::Map || self.tab == Tab::Peers || self.map_popup_pos.is_some() {
                refresh_ms.min(250)
            } else {
                refresh_ms
            };
        if self.last_refresh.elapsed() >= Duration::from_millis(refresh_ms) {
            self.bridge.refresh();
            self.last_refresh = Instant::now();
        }
        ctx.request_repaint_after(Duration::from_millis(100));
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::O)) {
            self.begin_import(false);
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::M)) {
            self.begin_import(true);
        }
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::CTRL, egui::Key::Comma)) {
            self.settings_open = true;
        }
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        for file in dropped {
            if let Some(path) = file.path {
                if path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("torrent"))
                {
                    self.add_open = true;
                    self.add_magnet = false;
                    self.add_input = path.to_string_lossy().into_owned();
                    self.add_destination = self
                        .snapshot
                        .settings
                        .iter()
                        .find(|s| s.key == "storage.download_directory")
                        .map(|s| s.requested_value.clone())
                        .filter(|v| !v.is_empty())
                        .unwrap_or_else(|| self.snapshot.default_download_directory.clone());
                }
            }
        }
        self.prepare_import();
        self.top(ctx);
        self.status(ctx);
        self.navigation(ctx);
        let subscription = if self.map_popup_pos.is_some() {
            "map".to_owned()
        } else {
            match self.view {
                View::Map => "map".to_owned(),
                View::Transfers => format!("torrent/{:?}/{:?}", self.selected, self.tab as u8),
                View::Statistics => "statistics".to_owned(),
                _ => String::new(),
            }
        };
        if subscription != self.last_subscription {
            if !self.last_subscription.is_empty() {
                let _ = self.bridge.send(DesktopAction::SetDetailSubscription {
                    view: self.last_subscription.clone(),
                    open: false,
                });
            }
            if !subscription.is_empty() {
                let _ = self.bridge.send(DesktopAction::SetDetailSubscription {
                    view: subscription.clone(),
                    open: true,
                });
            }
            self.last_subscription = subscription;
        }
        egui::CentralPanel::default().show(ctx, |ui| match self.view {
            View::Transfers => self.transfers(ui),
            View::Map => self.map(ui),
            View::Statistics => self.statistics(ui),
            View::Diagnostics => self.diagnostics(ui),
        });
        self.dialogs(ctx);
        self.persist_layout(ctx);
    }
}

fn configure_style(ctx: &egui::Context) {
    for theme in [egui::Theme::Dark, egui::Theme::Light] {
        let dark = theme == egui::Theme::Dark;
        let mut style = egui::Style {
            visuals: if dark {
                egui::Visuals::dark()
            } else {
                egui::Visuals::light()
            },
            ..Default::default()
        };
        style.spacing.item_spacing = Vec2::new(5.0, 4.0);
        style.spacing.button_padding = Vec2::new(7.0, 3.0);
        style.spacing.interact_size.y = 22.0;
        style.visuals.panel_fill = if dark {
            Color32::from_rgb(17, 22, 32)
        } else {
            Color32::from_rgb(240, 240, 240)
        };
        style.visuals.window_fill = if dark {
            Color32::from_rgb(25, 32, 45)
        } else {
            Color32::WHITE
        };
        style.visuals.faint_bg_color = if dark {
            Color32::from_rgb(24, 31, 44)
        } else {
            Color32::from_rgb(245, 246, 248)
        };
        style.visuals.selection.bg_fill = if dark {
            Color32::from_rgb(26, 74, 83)
        } else {
            Color32::from_rgb(213, 230, 250)
        };
        style.visuals.selection.stroke = Stroke::new(
            1.0_f32,
            if dark {
                Color32::from_rgb(102, 225, 214)
            } else {
                Color32::from_rgb(12, 88, 98)
            },
        );
        style.visuals.widgets.inactive.bg_stroke = Stroke::new(
            1.0_f32,
            if dark {
                Color32::from_rgb(74, 89, 110)
            } else {
                Color32::from_rgb(177, 190, 206)
            },
        );
        style.visuals.widgets.hovered.bg_stroke =
            Stroke::new(1.0_f32, Color32::from_rgb(65, 147, 214));
        style.visuals.widgets.active.bg_stroke =
            Stroke::new(1.5_f32, Color32::from_rgb(46, 143, 220));
        style.visuals.widgets.inactive.corner_radius = egui::CornerRadius::same(4);
        style.visuals.widgets.hovered.corner_radius = egui::CornerRadius::same(4);
        style.visuals.widgets.active.corner_radius = egui::CornerRadius::same(4);
        style.visuals.window_corner_radius = egui::CornerRadius::same(3);
        style
            .text_styles
            .insert(egui::TextStyle::Heading, egui::FontId::proportional(18.0));
        style
            .text_styles
            .insert(egui::TextStyle::Body, egui::FontId::proportional(13.0));
        style
            .text_styles
            .insert(egui::TextStyle::Button, egui::FontId::proportional(13.0));
        style.visuals.text_edit_bg_color = Some(if dark {
            Color32::from_rgb(35, 44, 59)
        } else {
            Color32::WHITE
        });
        style.spacing.text_edit_width = 260.0;
        style.spacing.button_padding = Vec2::new(8.0, 4.0);
        ctx.set_style_of(theme, style);
    }
}

#[cfg(test)]
fn torrent_name_cell(
    ui: &mut egui::Ui,
    name: &str,
    selected: bool,
    color: Color32,
    width: f32,
    height: f32,
) -> egui::Response {
    ui.add_sized(
        [width, height],
        egui::Button::selectable(selected, RichText::new(name).color(color)).truncate(),
    )
    .on_hover_text(name)
}

/// Small original vector icons, independent of OS emoji/fonts.
fn view_icon(ui: &mut egui::Ui, view: View, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
    let p = ui.painter();
    let c = rect.center();
    let stroke = Stroke::new(1.5_f32, color);
    match view {
        View::Transfers => {
            for (dy, sign) in [(-3.0, 1.0), (3.0, -1.0)] {
                let a = c + Vec2::new(-6.0 * sign, dy);
                let b = c + Vec2::new(6.0 * sign, dy);
                p.line_segment([a, b], stroke);
                p.line_segment([b, b + Vec2::new(-3.0 * sign, -2.0)], stroke);
            }
        }
        View::Map => {
            p.circle_stroke(c, 7.0, stroke);
            p.line_segment([c - Vec2::new(0.0, 7.0), c + Vec2::new(0.0, 7.0)], stroke);
            p.line_segment([c - Vec2::new(7.0, 0.0), c + Vec2::new(7.0, 0.0)], stroke);
        }
        View::Statistics => {
            for (dx, h) in [(-5.0, 6.0), (0.0, 11.0), (5.0, 15.0)] {
                p.line_segment(
                    [c + Vec2::new(dx, 7.0), c + Vec2::new(dx, 7.0 - h)],
                    Stroke::new(3.0_f32, color),
                );
            }
        }
        View::Diagnostics => {
            p.circle_stroke(c - Vec2::splat(2.0), 5.0, stroke);
            p.line_segment([c + Vec2::splat(2.0), c + Vec2::splat(7.0)], stroke);
        }
    }
}

#[cfg(test)]
fn import_action(magnet: bool, input: &str, destination: &str) -> Option<DesktopAction> {
    let input = input.trim();
    let destination = destination.trim();
    if input.is_empty() || destination.is_empty() {
        return None;
    }
    let destination = Some(destination.to_owned());
    Some(if magnet {
        DesktopAction::AddMagnet {
            uri: input.to_owned(),
            destination,
        }
    } else {
        DesktopAction::AddTorrentFile {
            path: input.to_owned(),
            destination,
        }
    })
}

#[cfg(test)]
fn torrent_color(torrent: &TorrentRow) -> Color32 {
    let state = torrent.state.to_lowercase();
    if torrent.error.is_some() || state.contains("error") {
        Color32::from_rgb(255, 119, 125)
    } else if state.contains("stopped") || state.contains("paused") {
        Color32::from_rgb(180, 191, 207)
    } else if state.contains("checking") {
        Color32::from_rgb(235, 192, 93)
    } else if state.contains("seeding")
        || (torrent.total_bytes > 0 && torrent.verified_bytes == torrent.total_bytes)
    {
        Color32::from_rgb(100, 223, 157)
    } else if state.contains("downloading") {
        Color32::from_rgb(100, 207, 250)
    } else {
        Color32::from_rgb(191, 163, 247)
    }
}

fn offset(rect: Rect, p: (f64, f64)) -> Pos2 {
    Pos2::new(rect.left() + p.0 as f32, rect.top() + p.1 as f32)
}
fn map_reference(estimate: &GeoEstimate) -> Option<(f64, f64)> {
    match estimate {
        GeoEstimate::Coordinates {
            latitude,
            longitude,
            ..
        } if latitude.is_finite()
            && longitude.is_finite()
            && (-90.0..=90.0).contains(latitude)
            && (-180.0..=180.0).contains(longitude) =>
        {
            Some((*latitude, *longitude))
        }
        GeoEstimate::Country { code, .. } => crate::map_background::country_anchor(code),
        _ => None,
    }
}
fn rate(value: Option<u64>) -> String {
    value
        .map(|n| format!("{}/s", format_bytes(n)))
        .unwrap_or("—".into())
}
fn optional_count(value: Option<u64>) -> String {
    value.map(|n| n.to_string()).unwrap_or("—".into())
}
#[cfg(test)]
mod tests {
    use super::*;
    struct EmptyBackend;
    impl DesktopBackend for EmptyBackend {
        fn snapshot(&mut self) -> Result<DesktopSnapshot, String> {
            Ok(DesktopSnapshot::default())
        }
        fn execute(&mut self, _: DesktopAction) -> Result<String, String> {
            Ok("test only".into())
        }
    }

    #[test]
    fn every_view_renders_headlessly_with_missing_data() {
        let (bridge, join) = worker::spawn(Box::new(EmptyBackend)).unwrap();
        let mut desktop = Desktop::new(bridge);
        let context = egui::Context::default();
        for language in [Language::Italian, Language::English] {
            desktop.language = language;
            for view in [
                View::Transfers,
                View::Map,
                View::Statistics,
                View::Diagnostics,
            ] {
                desktop.view = view;
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 840.0))),
                    ..Default::default()
                };
                let output = context.run(input, |ctx| {
                    desktop.top(ctx);
                    desktop.status(ctx);
                    desktop.navigation(ctx);
                    egui::CentralPanel::default().show(ctx, |ui| match desktop.view {
                        View::Transfers => desktop.transfers(ui),
                        View::Map => desktop.map(ui),
                        View::Statistics => desktop.statistics(ui),
                        View::Diagnostics => desktop.diagnostics(ui),
                    });
                });
                assert!(!output.shapes.is_empty());
            }
            // Exercise detail rows with observed aggregate progress but missing
            // per-file/piece observations, as returned during a real partial transfer.
            desktop.snapshot.torrents = vec![TorrentRow {
                id: 1,
                name: "partial.bin".into(),
                state: "Active / Downloading".into(),
                total_bytes: 131072,
                verified_bytes: 65536,
                download_bps: Some(32768),
                upload_bps: Some(0),
                files: vec![FileRow {
                    path: "partial.bin".into(),
                    size_bytes: 131072,
                    verified_bytes: None,
                    selected: true,
                    ..Default::default()
                }],
                pieces: vec![PieceRow {
                    size_bytes: 65536,
                    verified: None,
                    ..Default::default()
                }],
                ..Default::default()
            }];
            desktop.selected = Some(1);
            for tab in [
                Tab::General,
                Tab::Files,
                Tab::Peers,
                Tab::Pieces,
                Tab::Trackers,
            ] {
                desktop.tab = tab;
                let output = context.run(egui::RawInput::default(), |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| desktop.transfers(ui));
                });
                assert!(!output.shapes.is_empty());
            }
            desktop.snapshot.torrents.clear();
            desktop.selected = None;
        }
        drop(desktop);
        join.join().unwrap();
    }

    #[test]
    fn long_torrent_name_respects_the_resized_column_width() {
        let context = egui::Context::default();
        let long_name = "Very long torrent name including spaces ".repeat(100);
        for width in [60.0, 120.0, 330.0] {
            let _output = context.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    let response =
                        torrent_name_cell(ui, &long_name, false, Color32::WHITE, width, 25.0);
                    assert!(
                        response.rect.width() <= width + 0.1,
                        "{} > {width}",
                        response.rect.width()
                    );
                    assert!(response.rect.height() <= 25.1);
                });
            });
        }
    }

    #[test]
    fn map_reference_preserves_valid_zero_and_never_fakes_missing_coordinates() {
        let country = |code: &str| GeoEstimate::Country {
            code: code.into(),
            name: code.into(),
            source: "test".into(),
            dataset_revision: "test".into(),
        };
        assert_eq!(
            map_reference(&country("IT")),
            crate::map_background::country_anchor("IT")
        );
        assert!(map_reference(&country("ZZ")).is_none());
        assert!(map_reference(&GeoEstimate::Pending).is_none());
        assert!(
            map_reference(&GeoEstimate::Unavailable {
                reason: "not observed".into()
            })
            .is_none()
        );
        let coordinates = |latitude, longitude| GeoEstimate::Coordinates {
            country: "".into(),
            region: None,
            city: None,
            latitude,
            longitude,
            level: "test".into(),
            accuracy_radius_km: None,
            source: "test".into(),
            dataset_revision: "test".into(),
        };
        assert_eq!(map_reference(&coordinates(0.0, 0.0)), Some((0.0, 0.0)));
        assert!(map_reference(&coordinates(f64::NAN, 1.0)).is_none());
        assert!(map_reference(&coordinates(0.0, f64::INFINITY)).is_none());
        assert!(map_reference(&coordinates(91.0, 1.0)).is_none());
        assert!(map_reference(&coordinates(1.0, 181.0)).is_none());
    }

    #[test]
    fn import_requires_source_and_destination_and_preserves_choice() {
        assert!(import_action(false, "", "C:/downloads").is_none());
        assert!(import_action(false, "C:/test.torrent", " ").is_none());
        assert_eq!(
            import_action(false, " C:/test.torrent ", " D:/my files "),
            Some(DesktopAction::AddTorrentFile {
                path: "C:/test.torrent".into(),
                destination: Some("D:/my files".into())
            })
        );
        assert!(matches!(
            import_action(true, "magnet:?xt=urn:btih:example", "D:/files"),
            Some(DesktopAction::AddMagnet {
                destination: Some(_),
                ..
            })
        ));
    }

    #[test]
    fn picker_cancel_does_not_replace_paths_or_submit_an_import() {
        let (bridge, join) = worker::spawn(Box::new(EmptyBackend)).unwrap();
        let mut desktop = Desktop::new(bridge);
        desktop.add_open = true;
        desktop.add_input = "kept.torrent".into();
        desktop.add_destination = "D:/kept".into();
        let (sender, receiver) = std::sync::mpsc::channel();
        desktop.picker = Some((Picker::Torrent, receiver));
        sender.send(Ok(None)).unwrap();
        desktop.receive_picker();
        assert!(desktop.picker.is_none());
        assert_eq!(desktop.add_input, "kept.torrent");
        assert_eq!(desktop.add_destination, "D:/kept");
        assert!(desktop.action_result.is_none());
        drop(desktop);
        join.join().unwrap();
    }

    #[test]
    fn state_colours_distinguish_error_complete_downloading_and_stopped() {
        let rows: Vec<_> = [
            "RecoverableError / Idle",
            "Active / Seeding",
            "Active / Downloading",
            "Stopped / Idle",
        ]
        .iter()
        .map(|state| TorrentRow {
            state: (*state).into(),
            ..Default::default()
        })
        .collect();
        let colours: std::collections::BTreeSet<_> = rows
            .iter()
            .map(|row| torrent_color(row).to_array())
            .collect();
        assert_eq!(colours.len(), 4);
    }

    #[test]
    fn settings_window_and_resized_hidden_columns_render_headlessly() {
        let (bridge, join) = worker::spawn(Box::new(EmptyBackend)).unwrap();
        let mut desktop = Desktop::new(bridge);
        desktop.settings_open = true;
        desktop.setting_filter = "geo".into();
        desktop.snapshot.settings.push(SettingView {
            key: "geo.enabled".into(),
            label: "Mappa".into(),
            requested_value: "true".into(),
            ..Default::default()
        });
        desktop.columns[2] = false;
        desktop.widths[0] = 330.0;
        desktop.snapshot.stats_history = vec![
            StatsSample {
                elapsed_ms: 0,
                download_bps: Some(0),
                upload_bps: Some(0),
            },
            StatsSample {
                elapsed_ms: 1000,
                download_bps: Some(1024),
                upload_bps: Some(512),
            },
        ];
        let context = egui::Context::default();
        for details in [true, false] {
            desktop.details_open = details;
            let output = context.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| desktop.transfers(ui));
                desktop.dialogs(ctx);
            });
            assert!(!output.shapes.is_empty());
        }
        drop(desktop);
        join.join().unwrap();
    }

    #[test]
    fn saved_preferences_apply_once_and_both_themes_render_in_small_windows() {
        let (bridge, join) = worker::spawn(Box::new(EmptyBackend)).unwrap();
        let mut desktop = Desktop::new(bridge);
        let context = egui::Context::default();
        configure_style(&context);
        desktop.snapshot.settings = [
            ("ui.language", "en"),
            ("ui.theme", "light"),
            ("ui.zoom_percent", "125"),
            ("ui.sidebar", "false"),
            ("ui.details", "false"),
        ]
        .into_iter()
        .map(|(key, value)| SettingView {
            key: key.into(),
            requested_value: value.into(),
            ..Default::default()
        })
        .collect();
        desktop.apply_preferences(&context);
        let _ = context.run(egui::RawInput::default(), |_| {});
        assert!(desktop.language == Language::English);
        assert_eq!(context.theme(), egui::Theme::Light);
        assert_eq!(context.zoom_factor(), 1.25);
        assert!(!desktop.sidebar_open);
        assert!(!desktop.details_open);
        desktop.language = Language::Italian;
        desktop.apply_preferences(&context);
        assert!(
            desktop.language == Language::Italian,
            "An unchanged old snapshot must not overwrite an in-flight preference"
        );
        for theme in [egui::Theme::Light, egui::Theme::Dark] {
            context.set_theme(theme);
            let output = context.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(820.0, 560.0))),
                    ..Default::default()
                },
                |ctx| {
                    desktop.top(ctx);
                    egui::CentralPanel::default().show(ctx, |ui| desktop.transfers(ui));
                },
            );
            assert!(!output.shapes.is_empty());
            assert_eq!(
                context.style().visuals.dark_mode,
                theme == egui::Theme::Dark
            );
        }
        drop(desktop);
        join.join().unwrap();
    }
    #[test]
    fn missing_rates_stay_absent() {
        assert_eq!(rate(None), "—");
        assert_eq!(rate(Some(0)), "0 B/s");
    }
}
