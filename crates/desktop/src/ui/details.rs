use super::*;

pub(super) struct FileSelectionChange {
    pub torrent_id: u128,
    pub file_ids: Vec<u64>,
    pub selected: bool,
    pub name: String,
}

#[derive(Default)]
struct Folder {
    folders: BTreeMap<String, Folder>,
    files: Vec<usize>,
}
impl Folder {
    fn add(&mut self, parts: &[&str], index: usize) {
        if parts.len() <= 1 {
            self.files.push(index);
        } else {
            self.folders
                .entry(parts[0].into())
                .or_default()
                .add(&parts[1..], index);
        }
    }
    fn indices(&self, all: &mut Vec<usize>) {
        all.extend(&self.files);
        for folder in self.folders.values() {
            folder.indices(all);
        }
    }
}

impl Desktop {
    pub(super) fn files(&mut self, ui: &mut egui::Ui, torrent: &TorrentRow) {
        if torrent.files.is_empty() {
            ui.label(self.text(
                "Metadati file non disponibili.",
                "File metadata unavailable.",
            ));
            return;
        }
        let mut root = Folder::default();
        for (i, file) in torrent.files.iter().enumerate() {
            root.add(&file.path.split('/').collect::<Vec<_>>(), i);
        }
        ui.horizontal(|ui| {
            ui.strong(self.text("Contenuto", "Content"));
            if ui
                .small_button(self.text("Espandi tutto", "Expand all"))
                .clicked()
            {
                let prefix = format!("{}:", torrent.id);
                self.closed_folders.retain(|p| !p.starts_with(&prefix));
            }
        });
        ui.separator();
        egui::ScrollArea::both()
            .id_salt("content_tree")
            .show(ui, |ui| {
                self.folder_node(ui, torrent, &root, &torrent.name, "");
            });
    }

    fn folder_node(
        &mut self,
        ui: &mut egui::Ui,
        t: &TorrentRow,
        node: &Folder,
        name: &str,
        path: &str,
    ) {
        let key = format!("{}:{path}", t.id);
        let open = !self.closed_folders.contains(&key);
        let mut indices = Vec::new();
        node.indices(&mut indices);
        let mut chosen = indices.iter().all(|i| t.files[*i].selected);
        let mixed = !chosen && indices.iter().any(|i| t.files[*i].selected);
        let mut toggle = false;
        ui.push_id(&key, |ui| {
            ui.horizontal(|ui| {
                let label = if open {
                    self.text("Comprimi cartella", "Collapse folder")
                } else {
                    self.text("Espandi cartella", "Expand folder")
                };
                if disclosure(ui, open, label).clicked() {
                    toggle = true;
                }
                if ui
                    .add(egui::Checkbox::new(&mut chosen, "").indeterminate(mixed))
                    .changed()
                {
                    self.pending_file_selection = Some(FileSelectionChange {
                        torrent_id: t.id,
                        file_ids: indices.iter().map(|i| t.files[*i].id).collect(),
                        selected: chosen,
                        name: name.into(),
                    });
                }
                icon(ui, Icon::Folder, ORANGE);
                ui.strong(name);
                let size = indices
                    .iter()
                    .fold(0_u64, |sum, i| sum.saturating_add(t.files[*i].size_bytes));
                ui.weak(format_bytes(size));
            });
            if toggle {
                if open {
                    self.closed_folders.insert(key.clone());
                } else {
                    self.closed_folders.remove(&key);
                }
            }
            if open != toggle {
                ui.indent("children", |ui| {
                    for (name, folder) in &node.folders {
                        let child = if path.is_empty() {
                            name.clone()
                        } else {
                            format!("{path}/{name}")
                        };
                        self.folder_node(ui, t, folder, name, &child);
                    }
                    for index in &node.files {
                        let file = &t.files[*index];
                        ui.push_id(file.id, |ui| {
                            ui.horizontal(|ui| {
                                ui.add_space(24.0);
                                let mut selected = file.selected;
                                if ui.checkbox(&mut selected, "").changed() {
                                    self.pending_file_selection = Some(FileSelectionChange {
                                        torrent_id: t.id,
                                        file_ids: vec![file.id],
                                        selected,
                                        name: file.path.clone(),
                                    });
                                }
                                icon(ui, Icon::File, BLUE);
                                ui.allocate_ui_with_layout(
                                    Vec2::new(300.0, 22.0),
                                    egui::Layout::left_to_right(Align::Center),
                                    |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                file.path.rsplit('/').next().unwrap_or(&file.path),
                                            )
                                            .truncate(),
                                        )
                                        .on_hover_text(&file.path);
                                    },
                                );
                                ui.add_sized(
                                    [95.0, 22.0],
                                    egui::Label::new(format_bytes(file.size_bytes)),
                                );
                                classic_progress(
                                    ui,
                                    file.verified_bytes
                                        .and_then(|v| progress(v, file.size_bytes)),
                                    110.0,
                                    GREEN,
                                );
                                ui.weak(if selected {
                                    self.text("Normale", "Normal")
                                } else {
                                    self.text("Escluso", "Skipped")
                                });
                            })
                        });
                    }
                });
            }
        });
    }

    pub(super) fn pieces(&mut self, ui: &mut egui::Ui, torrent: &TorrentRow) {
        ui.label(RichText::new(self.text("La priorità dei singoli pezzi non è modificabile nel motore attuale. Seleziona i file dalla scheda Contenuto.","Individual piece priority cannot be changed by this engine. Select files in the Content tab.")).small().weak());
        if torrent.pieces.is_empty() {
            ui.label(self.text(
                "Dettaglio pezzi non disponibile.",
                "Piece detail unavailable.",
            ));
            return;
        }
        egui::Grid::new("piece_headers")
            .num_columns(5)
            .min_col_width(100.0)
            .show(ui, |ui| {
                for title in [
                    self.text("Indice", "Index"),
                    self.text("Dimensione", "Size"),
                    self.text("Integrità", "Integrity"),
                    self.text("Disponibilità", "Availability"),
                    self.text("Priorità", "Priority"),
                ] {
                    ui.strong(title);
                }
                ui.end_row();
            });
        egui::ScrollArea::vertical()
            .id_salt("pieces_scroll")
            .show_rows(ui, 25.0, torrent.pieces.len(), |ui, range| {
                egui::Grid::new("pieces_grid")
                    .num_columns(5)
                    .min_col_width(100.0)
                    .striped(true)
                    .show(ui, |ui| {
                        for i in range {
                            let p = &torrent.pieces[i];
                            ui.label(p.index.to_string());
                            ui.label(format_bytes(p.size_bytes));
                            ui.label(match p.verified {
                                Some(true) => self.text("Verificato", "Verified"),
                                Some(false) => self.text("Non verificato", "Not verified"),
                                None => "—",
                            });
                            ui.label(p.availability.map(|v| v.to_string()).unwrap_or("—".into()));
                            ui.add_enabled(
                                false,
                                egui::Label::new(self.text("Automatica", "Automatic")),
                            );
                            ui.end_row();
                        }
                    });
            });
    }

    pub(super) fn peers(&mut self, ui: &mut egui::Ui, torrent_id: Option<u128>) {
        let mut peers: Vec<_> = self
            .snapshot
            .peers
            .iter()
            .filter(|p| torrent_id.is_none_or(|id| p.torrent_ids.contains(&id)))
            .cloned()
            .collect();
        if let Some((column, asc)) = self.peer_sort {
            peers.sort_by(|a, b| {
                let order = peer_compare(a, b, column);
                if asc { order } else { order.reverse() }
            });
        }
        if peers.is_empty() {
            ui.label(self.text("Nessun peer connesso. I peer compariranno quando il torrent stabilisce le connessioni.","No connected peers. Peers appear when the torrent establishes connections."));
        }
        egui::ScrollArea::both()
            .id_salt("peers_scroll")
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.set_min_width(self.peer_widths.iter().sum());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    for (i, (it, en)) in [
                        ("Bandiera", "Flag"),
                        ("IP / Porta", "IP / Port"),
                        ("Trasporto", "Transport"),
                        ("Client", "Client"),
                        ("Vel. download", "Down Speed"),
                        ("Vel. upload", "Up Speed"),
                        ("Posizione IP", "IP location"),
                    ]
                    .iter()
                    .enumerate()
                    {
                        let sort = self.peer_sort.filter(|(c, _)| *c == i).map(|(_, asc)| asc);
                        if column_header(ui, self.peer_widths[i] - 5.0, self.text(it, en), sort)
                            .clicked()
                        {
                            self.peer_sort =
                                Some((i, !self.peer_sort.is_some_and(|(c, asc)| c == i && asc)));
                        }
                        let (r, response) =
                            ui.allocate_exact_size(Vec2::new(5.0, 24.0), Sense::drag());
                        ui.painter().line_segment(
                            [r.center_top(), r.center_bottom()],
                            Stroke::new(
                                1.0_f32,
                                ui.visuals().widgets.noninteractive.bg_stroke.color,
                            ),
                        );
                        if response.dragged() {
                            self.peer_widths[i] = (self.peer_widths[i]
                                + ui.input(|i| i.pointer.delta().x))
                            .clamp(45.0, 900.0);
                        }
                        response.on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
                    }
                });
                for peer in &peers {
                    let row = ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        for column in 0..7 {
                            ui.allocate_ui_with_layout(
                                Vec2::new(self.peer_widths[column], 23.0),
                                Layout::left_to_right(Align::Center),
                                |ui| {
                                    ui.set_min_size(Vec2::new(self.peer_widths[column], 23.0));
                                    if column == 0 {
                                        flags::flag(
                                            ui,
                                            peer.geography.country(),
                                            &mut self.flag_textures,
                                        );
                                        return;
                                    }
                                    let text = match column {
                                        1 => peer.endpoint.clone(),
                                        2 => peer.transport.clone(),
                                        3 => peer.client.clone(),
                                        4 => rate(peer.download_bps),
                                        5 => rate(peer.upload_bps),
                                        _ => peer.geography.summary(),
                                    };
                                    ui.add(egui::Label::new(&text).truncate())
                                        .on_hover_text(text);
                                },
                            );
                        }
                    });
                    if ui
                        .interact(
                            row.response.rect,
                            ui.id().with(peer.connection_id),
                            Sense::click(),
                        )
                        .clicked()
                    {
                        self.selected_peer = Some(peer.connection_id);
                    }
                }
            });
        if let Some(peer) = self
            .selected_peer
            .and_then(|id| peers.iter().find(|p| p.connection_id == id))
        {
            ui.separator();
            ui.label(format!("{} · {}", peer.endpoint, peer.geography.summary()));
        }
        if let Some(torrent_id) = torrent_id {
            ui.horizontal(|ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.peer_input)
                        .hint_text("IP:port / [IPv6]:port")
                        .margin(Vec2::new(9.0, 6.0)),
                );
                if ui.button(self.text("Aggiungi peer", "Add peer")).clicked() {
                    self.submit(DesktopAction::AddPeer {
                        torrent_id,
                        endpoint: self.peer_input.clone(),
                    });
                }
            });
        }
    }
}

fn peer_compare(a: &PeerRow, b: &PeerRow, column: usize) -> std::cmp::Ordering {
    match column {
        0 => a.geography.country().cmp(&b.geography.country()),
        1 => a
            .endpoint
            .parse::<std::net::SocketAddr>()
            .ok()
            .cmp(&b.endpoint.parse().ok())
            .then(a.endpoint.cmp(&b.endpoint)),
        2 => a.transport.cmp(&b.transport),
        3 => a.client.to_lowercase().cmp(&b.client.to_lowercase()),
        4 => a.download_bps.cmp(&b.download_bps),
        5 => a.upload_bps.cmp(&b.upload_bps),
        _ => a.geography.summary().cmp(&b.geography.summary()),
    }
}

impl Desktop {
    pub(super) fn file_selection_confirmation(&mut self, ctx: &egui::Context) {
        let Some(change) = self.pending_file_selection.as_ref() else {
            return;
        };
        let mut confirm = false;
        let mut cancel = false;
        let response = egui::Modal::new(egui::Id::new("confirm_file_selection")).show(ctx, |ui| {
            ui.set_width(410.0);
            ui.heading(self.text("Conferma selezione contenuto", "Confirm content selection"));
            ui.add_space(8.0);
            ui.label(if change.selected {
                self.text(
                    "Abilitare il download di questo elemento?",
                    "Enable downloading this item?",
                )
            } else {
                self.text(
                    "Disabilitare il download di questo elemento?",
                    "Disable downloading this item?",
                )
            });
            ui.label(RichText::new(&change.name).strong());
            ui.label(format!(
                "{} {}",
                change.file_ids.len(),
                self.text("file interessati", "affected files")
            ));
            ui.label(self.text(
                "I file già scaricati vengono conservati.",
                "Already downloaded files are kept.",
            ));
            ui.separator();
            ui.horizontal(|ui| {
                cancel = ui.button(self.text("Annulla", "Cancel")).clicked();
                confirm = ui.button(self.text("Conferma", "Confirm")).clicked();
            });
        });
        if confirm {
            self.confirm_file_selection();
        } else if cancel || response.should_close() {
            self.pending_file_selection = None;
        }
    }
    pub(super) fn confirm_file_selection(&mut self) {
        if let Some(change) = self.pending_file_selection.take() {
            self.submit(DesktopAction::SetFilesSelected {
                torrent_id: change.torrent_id,
                file_ids: change.file_ids,
                selected: change.selected,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn file_tree_keeps_root_nested_folders_and_leaf_membership() {
        let mut f = Folder::default();
        f.add(&["docs", "sub", "readme.txt"], 0);
        f.add(&["docs", "license.txt"], 1);
        f.add(&["image.bin"], 2);
        assert_eq!(f.files, vec![2]);
        assert_eq!(f.folders["docs"].files, vec![1]);
        let mut all = Vec::new();
        f.indices(&mut all);
        all.sort();
        assert_eq!(all, vec![0, 1, 2]);
    }
    #[test]
    fn peer_sort_uses_numeric_rates_and_ip_addresses() {
        let a = PeerRow {
            endpoint: "10.0.0.9:1".into(),
            download_bps: Some(90),
            ..Default::default()
        };
        let b = PeerRow {
            endpoint: "10.0.0.10:1".into(),
            download_bps: Some(1024),
            ..Default::default()
        };
        assert!(peer_compare(&a, &b, 1).is_lt());
        assert!(peer_compare(&a, &b, 4).is_lt());
    }
}
