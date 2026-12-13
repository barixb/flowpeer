use super::*;

#[derive(Default)]
pub(super) struct TorrentQuery {
    pub status: String,
    pub category: Option<String>,
    pub tag: Option<String>,
    pub sort: Option<(usize, bool)>,
}

impl TorrentQuery {
    pub fn matches(&self, t: &TorrentRow, text: &str) -> bool {
        (text.is_empty()
            || format!("{} {} {} {}", t.name, t.state, t.category, t.tags.join(" "))
                .to_lowercase()
                .contains(&text.to_lowercase()))
            && status_matches(t, &self.status)
            && self.category.as_ref().is_none_or(|v| t.category == *v)
            && self.tag.as_ref().is_none_or(|v| {
                if v.is_empty() {
                    t.tags.is_empty()
                } else {
                    t.tags.contains(v)
                }
            })
    }
    pub fn toggle_sort(&mut self, column: usize) {
        self.sort = Some((
            column,
            self.sort.is_some_and(|(c, asc)| c == column && asc).not(),
        ));
    }
    pub fn compare(&self, a: &TorrentRow, b: &TorrentRow) -> std::cmp::Ordering {
        let Some((column, ascending)) = self.sort else {
            return std::cmp::Ordering::Equal;
        };
        let order = match column {
            0 => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
            1 => a.total_bytes.cmp(&b.total_bytes),
            2 => progress(a.selected_verified_bytes, a.selected_bytes)
                .partial_cmp(&progress(b.selected_verified_bytes, b.selected_bytes))
                .unwrap_or(std::cmp::Ordering::Equal),
            3 => a.state.cmp(&b.state),
            4 => a.seeds.cmp(&b.seeds),
            5 => a.peers.cmp(&b.peers),
            6 => a.download_bps.cmp(&b.download_bps),
            7 => a.upload_bps.cmp(&b.upload_bps),
            8 => a.eta_secs.cmp(&b.eta_secs),
            9 => a
                .ratio
                .partial_cmp(&b.ratio)
                .unwrap_or(std::cmp::Ordering::Equal),
            10 => a.category.to_lowercase().cmp(&b.category.to_lowercase()),
            _ => a.tags.cmp(&b.tags),
        };
        if ascending { order } else { order.reverse() }
    }
}
use std::ops::Not;

fn status_matches(t: &TorrentRow, status: &str) -> bool {
    let s = t.state.to_lowercase();
    let stopped = s.contains("stopped") || s.contains("paused");
    let complete = t.selected_bytes > 0 && t.selected_verified_bytes >= t.selected_bytes;
    let active = t.download_bps.unwrap_or(0) > 0 || t.upload_bps.unwrap_or(0) > 0;
    match status {
        "downloading" => s.contains("downloading"),
        "seeding" => s.contains("seeding"),
        "completed" => complete,
        "running" => !stopped && t.error.is_none(),
        "stopped" => stopped,
        "active" => active,
        "inactive" => !active,
        "stalled" => {
            !stopped && !active && !complete && !s.contains("checking") && t.error.is_none()
        }
        "checking" => s.contains("checking"),
        "error" => t.error.is_some() || s.contains("error"),
        _ => true,
    }
}

impl Desktop {
    pub(super) fn top(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
            egui::MenuBar::new().ui(ui, |ui| {
                ui.menu_button("File", |ui| {
                    if menu_action(
                        ui,
                        Icon::Add,
                        BLUE,
                        self.text("Aggiungi torrent…  Ctrl+O", "Add torrent…  Ctrl+O"),
                    ) {
                        self.begin_import(false);
                        ui.close();
                    }
                    if menu_action(
                        ui,
                        Icon::Link,
                        BLUE,
                        self.text("Aggiungi magnet…  Ctrl+M", "Add magnet…  Ctrl+M"),
                    ) {
                        self.begin_import(true);
                        ui.close();
                    }
                });
                ui.menu_button(self.text("Visualizza", "View"), |ui| {
                    for (v, it, en) in [
                        (View::Transfers, "Trasferimenti", "Transfers"),
                        (View::Map, "Mappa peer", "Peer map"),
                        (View::Statistics, "Statistiche", "Statistics"),
                    ] {
                        if ui
                            .selectable_value(
                                &mut self.view,
                                v,
                                if self.language == Language::Italian {
                                    it
                                } else {
                                    en
                                },
                            )
                            .clicked()
                        {
                            ui.close();
                        }
                    }
                    ui.separator();
                    if ui
                        .checkbox(&mut self.sidebar_open, "Barra laterale / Sidebar")
                        .changed()
                    {
                        self.save_ui("ui.sidebar", self.sidebar_open);
                    }
                    if ui
                        .checkbox(&mut self.details_open, "Dettagli / Details")
                        .changed()
                    {
                        self.save_ui("ui.details", self.details_open);
                    }
                    ui.menu_button("Colonne / Columns", |ui| {
                        for (i, (it, en)) in column_labels().iter().enumerate() {
                            let label = if self.language == Language::Italian {
                                *it
                            } else {
                                *en
                            };
                            ui.add_enabled_ui(i > 0, |ui| {
                                ui.checkbox(&mut self.columns[i], label);
                            });
                        }
                    });
                });
                ui.menu_button(self.text("Strumenti", "Tools"), |ui| {
                    if menu_action(
                        ui,
                        Icon::Settings,
                        BLUE,
                        self.text("Impostazioni…", "Settings…"),
                    ) {
                        self.settings_open = true;
                        ui.close();
                    }
                    if menu_action(
                        ui,
                        Icon::Info,
                        ORANGE,
                        self.text("Diagnostica", "Diagnostics"),
                    ) {
                        self.view = View::Diagnostics;
                        ui.close();
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(RichText::new("flowpeer").strong().color(BLUE));
                    brand_logo(ui);
                });
            });
            ui.separator();
            ui.horizontal(|ui| {
                if icon_button(
                    ui,
                    Icon::Link,
                    BLUE,
                    self.text("Aggiungi magnet", "Add magnet"),
                )
                .clicked()
                {
                    self.begin_import(true);
                }
                if icon_button(
                    ui,
                    Icon::Add,
                    BLUE,
                    self.text("Aggiungi file .torrent", "Add torrent file"),
                )
                .clicked()
                {
                    self.begin_import(false);
                }
                ui.separator();
                ui.add_enabled_ui(self.selected.is_some(), |ui| {
                    if let Some(id) = self.selected {
                        if icon_button(
                            ui,
                            Icon::Remove,
                            RED,
                            self.text("Rimuovi torrent", "Remove torrent"),
                        )
                        .clicked()
                        {
                            self.remove_torrent = Some(id);
                        }
                        ui.separator();
                        if icon_button(ui, Icon::Start, GREEN, self.text("Avvia", "Start"))
                            .clicked()
                        {
                            self.submit(DesktopAction::Start { torrent_id: id });
                        }
                        if icon_button(ui, Icon::Stop, ORANGE, self.text("Ferma", "Stop")).clicked()
                        {
                            self.submit(DesktopAction::Stop { torrent_id: id });
                        }
                    } else {
                        icon_button(ui, Icon::Remove, RED, "Rimuovi");
                        icon_button(ui, Icon::Start, GREEN, "Avvia");
                        icon_button(ui, Icon::Stop, ORANGE, "Ferma");
                    }
                });
                ui.separator();
                if icon_button(
                    ui,
                    Icon::Settings,
                    BLUE,
                    self.text("Impostazioni", "Settings"),
                )
                .clicked()
                {
                    self.settings_open = true;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let changed = ui
                        .add(
                            egui::TextEdit::singleline(&mut self.text_filter)
                                .margin(Vec2::new(9.0, 6.0))
                                .hint_text(if self.language == Language::Italian {
                                    "Filtra torrent…"
                                } else {
                                    "Filter torrents…"
                                })
                                .desired_width(210.0),
                        )
                        .changed();
                    if changed {
                        self.view = View::Transfers;
                    }
                    if ui
                        .small_button(self.text("Azzera filtri", "Reset filters"))
                        .on_hover_text(self.text(
                            "Rimuovi ricerca, stato, categoria, tag e ordinamento",
                            "Clear search, status, category, tag and sorting",
                        ))
                        .clicked()
                    {
                        self.query = TorrentQuery::default();
                        self.peer_sort = None;
                        self.text_filter.clear();
                    }
                });
            });
        });
    }

    pub(super) fn navigation(&mut self, ctx: &egui::Context) {
        if !self.sidebar_open {
            return;
        }
        let panel = egui::SidePanel::left(if self.layout_loaded {
            "navigation-restored"
        } else {
            "navigation"
        })
        .default_width(self.sidebar_width)
        .width_range(140.0..=350.0)
        .show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                for (v, it, en, c) in [
                    (View::Transfers, "Trasferimenti", "Transfers", BLUE),
                    (View::Map, "Mappa peer", "Peer map", GREEN),
                    (View::Statistics, "Velocità", "Speed", PURPLE),
                ] {
                    ui.horizontal(|ui| {
                        view_icon(ui, v, c);
                        ui.selectable_value(
                            &mut self.view,
                            v,
                            if self.language == Language::Italian {
                                it
                            } else {
                                en
                            },
                        );
                    });
                }
                ui.separator();
                ui.strong(self.text("STATO", "STATUS"));
                for (key, it, en, kind, color) in [
                    ("", "Tutti", "All", Icon::Refresh, ORANGE),
                    (
                        "downloading",
                        "In download",
                        "Downloading",
                        Icon::Down,
                        GREEN,
                    ),
                    ("seeding", "In condivisione", "Seeding", Icon::Up, PURPLE),
                    ("completed", "Completati", "Completed", Icon::Check, BLUE),
                    ("running", "Avviati", "Running", Icon::Start, GREEN),
                    ("stopped", "Fermati", "Stopped", Icon::Stop, ORANGE),
                    ("active", "Attivi", "Active", Icon::Down, GREEN),
                    (
                        "inactive",
                        "Inattivi",
                        "Inactive",
                        Icon::Stop,
                        Color32::GRAY,
                    ),
                    ("stalled", "In stallo", "Stalled", Icon::Stop, BLUE),
                    ("checking", "In verifica", "Checking", Icon::Check, ORANGE),
                    ("error", "Errore", "Errored", Icon::Info, RED),
                ] {
                    let color = self.configured_state_color(key).unwrap_or(color);
                    let count = self
                        .snapshot
                        .torrents
                        .iter()
                        .filter(|t| status_matches(t, key))
                        .count();
                    let label = format!("{} ({count})", self.text(it, en));
                    ui.horizontal(|ui| {
                        icon(ui, kind, color);
                        if ui
                            .selectable_label(self.query.status == key, label)
                            .clicked()
                        {
                            self.query.status = key.into();
                            self.view = View::Transfers;
                        }
                    });
                }
                ui.separator();
                ui.strong(self.text("CATEGORIE", "CATEGORIES"));
                let mut categories: Vec<_> = self
                    .snapshot
                    .torrents
                    .iter()
                    .map(|t| t.category.clone())
                    .collect();
                categories.sort();
                categories.dedup();
                self.filter_item(ui, Icon::Folder, BLUE, None, true);
                for c in categories {
                    self.filter_item(ui, Icon::Folder, ORANGE, Some(c), true);
                }
                ui.separator();
                ui.strong("TAG");
                self.filter_item(ui, Icon::Tag, PURPLE, None, false);
                self.filter_item(ui, Icon::Tag, BLUE, Some(String::new()), false);
                let mut tags: Vec<_> = self
                    .snapshot
                    .torrents
                    .iter()
                    .flat_map(|t| t.tags.clone())
                    .collect();
                tags.sort();
                tags.dedup();
                for tag in tags {
                    self.filter_item(ui, Icon::Tag, BLUE, Some(tag), false);
                }
            });
        });
        self.sidebar_width = panel.response.rect.width();
    }

    fn filter_item(
        &mut self,
        ui: &mut egui::Ui,
        kind: Icon,
        color: Color32,
        value: Option<String>,
        category: bool,
    ) {
        let label = match &value {
            None => self.text("Tutti", "All"),
            Some(v) if v.is_empty() => {
                if category {
                    self.text("Senza categoria", "Uncategorized")
                } else {
                    self.text("Senza tag", "Untagged")
                }
            }
            Some(v) => v,
        };
        let count = self
            .snapshot
            .torrents
            .iter()
            .filter(|t| {
                value.as_ref().is_none_or(|v| {
                    if category {
                        t.category == *v
                    } else if v.is_empty() {
                        t.tags.is_empty()
                    } else {
                        t.tags.contains(v)
                    }
                })
            })
            .count();
        let label = format!("{label} ({count})");
        let selected = if category {
            self.query.category == value
        } else {
            self.query.tag == value
        };
        ui.horizontal(|ui| {
            icon(ui, kind, color);
            if ui.selectable_label(selected, label).clicked() {
                if category {
                    self.query.category = value;
                } else {
                    self.query.tag = value;
                }
                self.view = View::Transfers;
            }
        });
    }

    pub(super) fn status(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.add_space(10.0);
                if ip_visibility(
                    ui,
                    self.snapshot.client_ip.as_deref().unwrap_or("—"),
                    self.hide_ip,
                    self.text("Mostra/nascondi IP", "Show/hide IP"),
                )
                .clicked()
                {
                    self.hide_ip = !self.hide_ip;
                    self.save_ui("ui.hide_ip", self.hide_ip);
                }
                ui.add_space(16.0);
                ui.separator();
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let last = self.snapshot.stats_history.last();
                    ui.label(rate(last.and_then(|s| s.upload_bps)));
                    icon(ui, Icon::Up, PURPLE);
                    ui.separator();
                    ui.label(rate(last.and_then(|s| s.download_bps)));
                    icon(ui, Icon::Down, GREEN);
                    ui.separator();
                    ui.label(format!("{} peer", self.snapshot.peers.len()));
                });
            });
        });
        if let Some(Err(error)) = &self.action_result {
            let error = error.clone();
            egui::TopBottomPanel::bottom("action_error").show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    icon(ui, Icon::Info, RED);
                    ui.colored_label(RED, error);
                    if ui.small_button("×").clicked() {
                        self.action_result = None;
                    }
                });
            });
        }
    }

    pub(super) fn transfers(&mut self, ui: &mut egui::Ui) {
        let mut visible: Vec<_> = self
            .snapshot
            .torrents
            .iter()
            .filter(|t| self.query.matches(t, &self.text_filter))
            .cloned()
            .collect();
        visible.sort_by(|a, b| self.query.compare(a, b));
        let row_height = 23.0;
        let table_height = if self.details_open {
            (ui.available_height() * self.table_fraction).max(95.0)
        } else {
            ui.available_height()
        };
        let table_width: f32 = self
            .widths
            .iter()
            .zip(self.columns)
            .filter(|(_, v)| *v)
            .map(|(w, _)| *w)
            .sum();
        let labels = column_labels();
        egui::Frame::new()
            .fill(ui.visuals().extreme_bg_color)
            .stroke(ui.visuals().widgets.noninteractive.bg_stroke)
            .show(ui, |ui| {
                egui::ScrollArea::both()
                    .id_salt("torrent_table")
                    .max_height(table_height)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.set_min_width(table_width);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 0.0;
                            for (i, (it, en)) in labels.iter().enumerate() {
                                if !self.columns[i] {
                                    continue;
                                }
                                let label = if self.language == Language::Italian {
                                    *it
                                } else {
                                    *en
                                };
                                let sort =
                                    self.query.sort.filter(|(c, _)| *c == i).map(|(_, asc)| asc);
                                if column_header(ui, self.widths[i] - 4.0, label, sort).clicked() {
                                    self.query.toggle_sort(i);
                                }
                                let (r, response) =
                                    ui.allocate_exact_size(Vec2::new(4.0, 24.0), Sense::drag());
                                ui.painter().line_segment(
                                    [r.center_top(), r.center_bottom()],
                                    Stroke::new(
                                        1.0_f32,
                                        ui.visuals().widgets.noninteractive.bg_stroke.color,
                                    ),
                                );
                                if response.dragged() {
                                    self.widths[i] = (self.widths[i]
                                        + ui.input(|i| i.pointer.delta().x))
                                    .clamp(50.0, 900.0);
                                }
                                response.on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
                            }
                        });
                        egui::ScrollArea::vertical()
                            .id_salt("torrent_rows")
                            .max_height((table_height - 28.0).max(55.0))
                            .auto_shrink([false, false])
                            .show_rows(ui, row_height, visible.len(), |ui, range| {
                                for index in range {
                                    let t = &visible[index];
                                    let selected = self.selected == Some(t.id);
                                    let color = self.torrent_display_color(ui, t);
                                    let bg = if selected {
                                        ui.visuals().selection.bg_fill
                                    } else if index % 2 == 0 {
                                        ui.visuals().extreme_bg_color
                                    } else {
                                        ui.visuals().faint_bg_color
                                    };
                                    let row = egui::Frame::new().fill(bg).show(ui, |ui| {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 0.0;
                                            for column in 0..12 {
                                                if !self.columns[column] {
                                                    continue;
                                                }
                                                ui.allocate_ui_with_layout(
                                                    Vec2::new(
                                                        self.widths[column],
                                                        row_height - 4.0,
                                                    ),
                                                    Layout::left_to_right(Align::Center),
                                                    |ui| {
                                                        ui.set_min_size(Vec2::new(
                                                            self.widths[column],
                                                            row_height - 4.0,
                                                        ));
                                                        if column == 0 {
                                                            icon(ui, state_icon(t), color);
                                                        }
                                                        let value = match column {
                                                            0 => t.name.clone(),
                                                            1 => format_bytes(t.total_bytes),
                                                            2 => {
                                                                classic_progress(
                                                                    ui,
                                                                    progress(
                                                                        t.selected_verified_bytes,
                                                                        t.selected_bytes,
                                                                    ),
                                                                    self.widths[column] - 6.0,
                                                                    color,
                                                                );
                                                                return;
                                                            }
                                                            3 => status_label(t, self.language)
                                                                .into(),
                                                            4 => optional_count(t.seeds),
                                                            5 => optional_count(t.peers),
                                                            6 => rate(t.download_bps),
                                                            7 => rate(t.upload_bps),
                                                            8 => eta(t.eta_secs),
                                                            9 => t
                                                                .ratio
                                                                .map(|r| format!("{r:.2}"))
                                                                .unwrap_or("—".into()),
                                                            10 => t.category.clone(),
                                                            _ => t.tags.join(", "),
                                                        };
                                                        ui.add(
                                                            egui::Label::new(
                                                                RichText::new(&value).color(color),
                                                            )
                                                            .truncate(),
                                                        )
                                                        .on_hover_text(value);
                                                    },
                                                );
                                            }
                                        });
                                    });
                                    let response = ui.interact(
                                        row.response.rect,
                                        ui.id().with(("torrent", t.id)),
                                        Sense::click(),
                                    );
                                    if response.clicked() || response.secondary_clicked() {
                                        self.select_torrent(t.id);
                                    }
                                    if response.double_clicked() {
                                        self.submit(DesktopAction::OpenDestination {
                                            torrent_id: t.id,
                                        });
                                    }
                                    if response.secondary_clicked() {
                                        self.details_open = true;
                                    }
                                    response.context_menu(|ui| self.torrent_menu(ui, t));
                                }
                            });
                        if visible.is_empty() {
                            ui.add_space(18.0);
                            ui.label(self.text(
                                "Nessun torrent. Aggiungi un file o modifica i filtri.",
                                "No torrents. Add a file or change the filters.",
                            ));
                        }
                    });
            });
        if !self.details_open {
            return;
        }
        let (r, response) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 6.0), Sense::drag());
        ui.painter().line_segment(
            [r.left_center(), r.right_center()],
            Stroke::new(1.0_f32, ui.visuals().widgets.noninteractive.bg_stroke.color),
        );
        if response.dragged() {
            self.table_fraction = (self.table_fraction
                + ui.input(|i| i.pointer.delta().y) / ui.ctx().content_rect().height())
            .clamp(0.15, 0.82);
        }
        response.on_hover_cursor(egui::CursorIcon::ResizeVertical);
        let torrent = self
            .selected
            .and_then(|id| self.snapshot.torrents.iter().find(|t| t.id == id))
            .cloned();
        ui.horizontal(|ui| {
            for (tab, it, en, kind, c) in [
                (Tab::General, "Generale", "General", Icon::Info, BLUE),
                (Tab::Trackers, "Tracker", "Trackers", Icon::Link, BLUE),
                (Tab::Peers, "Peer", "Peers", Icon::Server, BLUE),
                (Tab::Files, "Contenuto", "Content", Icon::Folder, ORANGE),
                (Tab::Pieces, "Pezzi", "Pieces", Icon::Check, GREEN),
            ] {
                if icon_selectable(ui, self.tab == tab, kind, c, self.text(it, en)).clicked() {
                    self.tab = tab;
                }
            }
        });
        ui.separator();
        if let Some(t) = torrent {
            egui::ScrollArea::both()
                .id_salt("details_panel")
                .auto_shrink([false, false])
                .show(ui, |ui| match self.tab {
                    Tab::General => self.general_details(ui, &t),
                    Tab::Files => self.files(ui, &t),
                    Tab::Peers => self.peers(ui, Some(t.id)),
                    Tab::Pieces => self.pieces(ui, &t),
                    Tab::Trackers => {
                        egui::Grid::new("trackers").striped(true).show(ui, |ui| {
                            for h in [
                                "URL",
                                "Tier",
                                self.text("Stato", "Status"),
                                self.text("Prossimo annuncio", "Next announce"),
                                "Seeds",
                                "Peers",
                            ] {
                                ui.strong(h);
                            }
                            ui.end_row();
                            for tracker in &t.trackers {
                                ui.label(&tracker.url_redacted);
                                ui.label(tracker.tier.to_string());
                                ui.label(&tracker.status);
                                ui.label(tracker.next_announce.as_deref().unwrap_or("—"));
                                ui.label(optional_count(tracker.seeds_reported));
                                ui.label(optional_count(tracker.leechers_reported));
                                ui.end_row();
                            }
                        });
                    }
                });
        } else {
            ui.label(self.text(
                "Seleziona un torrent per visualizzarne le informazioni.",
                "Select a torrent to view its information.",
            ));
        }
    }

    fn select_torrent(&mut self, id: u128) {
        if self.selected != Some(id) {
            self.selected = Some(id);
            self.submit(DesktopAction::SelectTorrent { torrent_id: id });
        }
    }

    fn torrent_menu(&mut self, ui: &mut egui::Ui, t: &TorrentRow) {
        ui.set_min_width(245.0);
        ui.add(egui::Label::new(RichText::new(&t.name).strong()).truncate());
        ui.separator();
        for (kind, c, it, en, action) in [
            (
                Icon::Start,
                GREEN,
                "Avvia",
                "Start",
                DesktopAction::Start { torrent_id: t.id },
            ),
            (
                Icon::Stop,
                ORANGE,
                "Ferma",
                "Stop",
                DesktopAction::Stop { torrent_id: t.id },
            ),
            (
                Icon::Check,
                BLUE,
                "Forza ricontrollo",
                "Force recheck",
                DesktopAction::Recheck { torrent_id: t.id },
            ),
            (
                Icon::Refresh,
                BLUE,
                "Forza riannuncio",
                "Force reannounce",
                DesktopAction::Reannounce { torrent_id: t.id },
            ),
            (
                Icon::Refresh,
                GREEN,
                "Riparti / riavvia",
                "Restart",
                DesktopAction::Restart { torrent_id: t.id },
            ),
        ] {
            if menu_action(ui, kind, c, self.text(it, en)) {
                self.submit(action);
                ui.close();
            }
        }
        ui.separator();
        if menu_action(
            ui,
            Icon::Tag,
            PURPLE,
            self.text("Modifica categoria e tag…", "Edit category and tags…"),
        ) {
            self.edit_labels = Some(t.id);
            self.category_draft = t.category.clone();
            self.tags_draft = t.tags.join(", ");
            ui.close();
        }
        if menu_action(
            ui,
            Icon::Info,
            BLUE,
            self.text("Informazioni torrent", "Torrent information"),
        ) {
            self.tab = Tab::General;
            self.details_open = true;
            ui.close();
        }
        if menu_action(ui, Icon::Remove, RED, self.text("Elimina…", "Remove…")) {
            self.remove_torrent = Some(t.id);
            ui.close();
        }
        ui.separator();
        ui.label(format!(
            "{} · {}",
            format_bytes(t.total_bytes),
            status_label(t, self.language)
        ));
        ui.label(format!(
            "↓ {}    ↑ {}",
            rate(t.download_bps),
            rate(t.upload_bps)
        ));
        for name in ["v1 info hash", "Download directory"] {
            if let Some(value) = t
                .fields
                .iter()
                .find(|f| f.name == name)
                .and_then(|f| f.value.as_ref())
            {
                ui.add(egui::Label::new(RichText::new(value).small()).truncate());
            }
        }
    }

    fn general_details(&self, ui: &mut egui::Ui, t: &TorrentRow) {
        ui.horizontal(|ui| {
            ui.label(self.text("Avanzamento:", "Progress:"));
            classic_progress(
                ui,
                progress(t.selected_verified_bytes, t.selected_bytes),
                (ui.available_width() - 60.0).max(40.0),
                self.torrent_display_color(ui, t),
            );
        });
        let value = |name: &str| {
            t.fields
                .iter()
                .find(|f| f.name == name)
                .and_then(|f| f.value.clone())
                .unwrap_or("—".into())
        };
        let mut groups = [
            (
                self.text("Download", "Download"),
                vec![
                    (
                        self.text("Scaricato", "Downloaded").to_owned(),
                        format!(
                            "{} / {}",
                            format_bytes(t.selected_verified_bytes),
                            format_bytes(t.selected_bytes)
                        ),
                    ),
                    (self.text("Velocità", "Speed").into(), rate(t.download_bps)),
                    (
                        self.text("Limite", "Limit").into(),
                        self.speed_limit("download"),
                    ),
                    ("ETA".into(), eta(t.eta_secs)),
                ],
            ),
            (
                self.text("Upload e connessioni", "Upload and connections"),
                vec![
                    (
                        self.text("Velocità upload", "Upload speed").into(),
                        rate(t.upload_bps),
                    ),
                    (
                        self.text("Limite upload", "Upload limit").into(),
                        self.speed_limit("upload"),
                    ),
                    (
                        "Ratio".into(),
                        t.ratio.map(|r| format!("{r:.2}")).unwrap_or("—".into()),
                    ),
                    (
                        "Seed / Peer".into(),
                        format!("{} / {}", optional_count(t.seeds), optional_count(t.peers)),
                    ),
                ],
            ),
            (
                self.text("Contenuto", "Content"),
                vec![
                    (
                        self.text("Dimensione totale", "Total size").into(),
                        format_bytes(t.total_bytes),
                    ),
                    (self.text("Pezzi", "Pieces").into(), value("Pieces")),
                    (
                        self.text("Categoria", "Category").into(),
                        if t.category.is_empty() {
                            "—".into()
                        } else {
                            t.category.clone()
                        },
                    ),
                    ("Tag".into(), t.tags.join(", ")),
                ],
            ),
        ];
        let count = if ui.available_width() > 780.0 {
            3
        } else if ui.available_width() > 500.0 {
            2
        } else {
            1
        };
        for chunk in groups.chunks_mut(count) {
            ui.columns(count, |cols| {
                for (i, (title, rows)) in chunk.iter().enumerate() {
                    detail_box(&mut cols[i], title, rows);
                }
            });
        }
        let rows: Vec<_> = t
            .fields
            .iter()
            .filter(|f| {
                !f.name.contains("rate")
                    && !matches!(
                        f.name.as_str(),
                        "Torrent ID" | "Payload verified" | "Pieces"
                    )
            })
            .map(|f| {
                let label = match f.name.as_str() {
                    "Download directory" => self.text("Percorso salvataggio", "Save path"),
                    "Payload received this session" => {
                        self.text("Ricevuto nella sessione", "Received this session")
                    }
                    "Payload uploaded this session" => {
                        self.text("Inviato nella sessione", "Uploaded this session")
                    }
                    "Created by" => self.text("Creato da", "Created by"),
                    "Created on" => self.text("Data creazione", "Created on"),
                    "Comment" => self.text("Commento", "Comment"),
                    "Private" => self.text("Privato", "Private"),
                    other => other,
                };
                let v = if f.unit == "byte" {
                    f.value
                        .as_ref()
                        .and_then(|v| v.parse().ok())
                        .map(format_bytes)
                } else {
                    f.value.clone()
                };
                (label.to_owned(), v.unwrap_or("—".into()))
            })
            .collect();
        ui.add_space(6.0);
        ui.columns(2, |cols| {
            let mid = rows.len().div_ceil(2);
            detail_box(
                &mut cols[0],
                self.text("Informazioni", "Information"),
                &rows[..mid],
            );
            detail_box(
                &mut cols[1],
                self.text("Metadati", "Metadata"),
                &rows[mid..],
            );
        });
        if let Some(error) = &t.error {
            ui.colored_label(RED, error);
        }
    }

    fn speed_limit(&self, direction: &str) -> String {
        if self.snapshot.settings.iter().any(|s| {
            s.key == format!("transfer.{direction}_mode") && s.requested_value == "limited"
        }) {
            self.snapshot
                .settings
                .iter()
                .find(|s| s.key == format!("transfer.{direction}_bps"))
                .and_then(|s| s.effective_value.as_ref())
                .and_then(|v| v.parse().ok())
                .map(|v| rate(Some(v)))
                .unwrap_or("—".into())
        } else {
            "∞".into()
        }
    }
}

fn column_labels() -> [(&'static str, &'static str); 12] {
    [
        ("Nome", "Name"),
        ("Dimensione", "Size"),
        ("Avanzamento", "Progress"),
        ("Stato", "Status"),
        ("Seed", "Seeds"),
        ("Peer", "Peers"),
        ("Vel. download", "Down Speed"),
        ("Vel. upload", "Up Speed"),
        ("Tempo rimanente", "ETA"),
        ("Ratio", "Ratio"),
        ("Categoria", "Category"),
        ("Tag", "Tags"),
    ]
}
fn eta(value: Option<u64>) -> String {
    match value {
        None => "∞".into(),
        Some(v) if v < 60 => format!("{v}s"),
        Some(v) if v < 3600 => format!("{}m {}s", v / 60, v % 60),
        Some(v) if v < 86400 => format!("{}h {}m", v / 3600, v % 3600 / 60),
        Some(v) => format!("{}d {}h", v / 86400, v % 86400 / 3600),
    }
}
fn state_icon(t: &TorrentRow) -> Icon {
    let s = t.state.to_lowercase();
    if t.error.is_some() || s.contains("error") {
        Icon::Info
    } else if s.contains("stopped") {
        Icon::Stop
    } else if s.contains("checking") {
        Icon::Check
    } else if s.contains("seeding") {
        Icon::Up
    } else {
        Icon::Down
    }
}
fn status_label(t: &TorrentRow, l: Language) -> &'static str {
    let s = t.state.to_lowercase();
    let it = l == Language::Italian;
    if t.error.is_some() || s.contains("error") {
        if it { "Errore" } else { "Errored" }
    } else if s.contains("checking") {
        if it { "In verifica" } else { "Checking" }
    } else if s.contains("stopped") || s.contains("paused") {
        if it { "Fermato" } else { "Stopped" }
    } else if s.contains("seeding") {
        if it { "In condivisione" } else { "Seeding" }
    } else if s.contains("downloading") {
        if it { "In download" } else { "Downloading" }
    } else if s.contains("metadata") {
        if it { "Recupero metadati" } else { "Metadata" }
    } else {
        if it { "In attesa" } else { "Waiting" }
    }
}

fn detail_box(ui: &mut egui::Ui, title: &str, rows: &[(String, String)]) {
    egui::Frame::group(ui.style())
        .corner_radius(6.0)
        .inner_margin(9.0)
        .show(ui, |ui| {
            ui.set_min_width((ui.available_width() - 18.0).max(100.0));
            ui.strong(title);
            ui.separator();
            for (label, value) in rows {
                ui.label(RichText::new(label).small().weak());
                ui.add(egui::Label::new(value).wrap().selectable(true));
                ui.add_space(3.0);
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn painted_text(output: &egui::FullOutput, needle: &str) -> Option<Pos2> {
        output.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(text) if text.galley.job.text == needle => Some(text.pos),
            _ => None,
        })
    }

    #[test]
    fn real_table_preserves_cell_alignment_and_right_click_opens_torrent_actions() {
        struct Backend;
        impl DesktopBackend for Backend {
            fn snapshot(&mut self) -> Result<DesktopSnapshot, String> {
                Ok(Default::default())
            }
            fn execute(&mut self, _: DesktopAction) -> Result<String, String> {
                Ok(String::new())
            }
        }
        let (bridge, join) = worker::spawn(Box::new(Backend)).unwrap();
        let mut desktop = Desktop::new(bridge);
        desktop.snapshot.torrents = vec![TorrentRow {
            id: 42,
            name: "fixture-a".into(),
            total_bytes: 1048576,
            selected_bytes: 1048576,
            selected_verified_bytes: 524288,
            state: "Active / Downloading".into(),
            ..Default::default()
        }];
        let ctx = egui::Context::default();
        configure_style(&ctx);
        let input = || egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1400.0, 800.0))),
            ..Default::default()
        };
        let mut output = ctx.run(input(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| desktop.transfers(ui));
        });
        for _ in 0..2 {
            output = ctx.run(input(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| desktop.transfers(ui));
            });
        }
        let name = painted_text(&output, "fixture-a").unwrap();
        let size = painted_text(&output, "1.00 MiB").unwrap();
        assert!(
            size.x - name.x > 260.0,
            "Cells must retain their header widths: {name:?} {size:?}"
        );
        let pos = name + Vec2::new(15.0, 6.0);
        let mut click = input();
        click.events = vec![
            egui::Event::PointerMoved(pos),
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Secondary,
                pressed: true,
                modifiers: Default::default(),
            },
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Secondary,
                pressed: false,
                modifiers: Default::default(),
            },
        ];
        let _ = ctx.run(click, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| desktop.transfers(ui));
        });
        let output = ctx.run(input(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| desktop.transfers(ui));
        });
        assert_eq!(desktop.selected, Some(42));
        assert!(desktop.details_open);
        assert!(painted_text(&output, "Forza riannuncio").is_some());
        assert!(painted_text(&output, "Modifica categoria e tag…").is_some());
        drop(desktop);
        join.join().unwrap();
    }
    #[test]
    fn numeric_sort_toggles_and_reset_restores_insertion_order() {
        let a = TorrentRow {
            id: 1,
            download_bps: Some(1024),
            ..Default::default()
        };
        let b = TorrentRow {
            id: 2,
            download_bps: Some(90),
            ..Default::default()
        };
        let mut q = TorrentQuery::default();
        q.toggle_sort(6);
        assert!(q.compare(&b, &a).is_lt());
        q.toggle_sort(6);
        assert!(q.compare(&b, &a).is_gt());
        q.toggle_sort(1);
        assert_eq!(q.sort, Some((1, true)));
        q = TorrentQuery::default();
        assert_eq!(q.compare(&a, &b), std::cmp::Ordering::Equal);
    }
    #[test]
    fn filters_compose_with_search_categories_and_multiple_tags() {
        let t = TorrentRow {
            name: "Linux ISO".into(),
            state: "Active / Downloading".into(),
            category: "OS".into(),
            tags: vec!["Work".into(), "Linux".into()],
            ..Default::default()
        };
        let mut q = TorrentQuery {
            status: "downloading".into(),
            category: Some("OS".into()),
            tag: Some("Work".into()),
            sort: None,
        };
        assert!(q.matches(&t, "iso"));
        q.tag = Some("Missing".into());
        assert!(!q.matches(&t, "iso"));
        q = Default::default();
        assert!(q.matches(&t, "linux"));
    }
}
