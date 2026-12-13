use super::*;

impl Desktop {
    pub(super) fn prepare_import(&mut self) {
        if !self.add_open || self.import_submitting {
            return;
        }
        let source = self.add_input.trim().to_owned();
        if self.preview_source != source {
            self.preview_source = source.clone();
            self.import_preview = None;
            self.preview_pending = false;
            self.preview_changed = Instant::now();
        }
        if !source.is_empty()
            && source != self.preview_requested
            && self.preview_changed.elapsed() > Duration::from_millis(450)
        {
            match self.bridge.preview(source.clone()) {
                Ok(()) => {
                    self.preview_requested = source;
                    self.preview_pending = true;
                }
                Err(error) => {
                    self.import_preview = Some(Err(error));
                }
            }
        }
    }

    pub(super) fn dialogs(&mut self, ctx: &egui::Context) {
        if self.settings_open {
            let mut open = true;
            egui::Window::new(self.text("Impostazioni — flowpeer", "Settings — flowpeer"))
                .id(egui::Id::new("settings_window"))
                .open(&mut open)
                .collapsible(false)
                .default_size([900.0, 650.0])
                .min_size([640.0, 400.0])
                .show(ctx, |ui| self.settings(ui));
            self.settings_open = open;
        }
        if self.add_open {
            let open = self.floating_window(
                ctx,
                "add_torrent_native",
                self.text("Aggiungi torrent — flowpeer", "Add torrent — flowpeer"),
                ([760.0, 570.0], [520.0, 380.0]),
                None,
                Self::import_form,
            );
            self.add_open &= open;
        }
        if self.map_popup_pos.is_some() {
            let open = self.floating_window(
                ctx,
                "peer_details_native",
                if self.map_client_selected {
                    self.text("Il tuo client — flowpeer", "Your client — flowpeer")
                } else {
                    self.text("Dettagli peer — flowpeer", "Peer details — flowpeer")
                },
                (
                    if self.map_client_selected {
                        [280.0, 180.0]
                    } else {
                        [300.0, 280.0]
                    },
                    [240.0, 150.0],
                ),
                self.popup_screen_position,
                Self::peer_window_contents,
            );
            if !open {
                self.map_popup_pos = None;
            }
        }
        self.file_selection_confirmation(ctx);
        if let Some(id) = self.edit_labels {
            let mut open = true;
            egui::Window::new(self.text("Categoria e tag", "Category and tags"))
                .id(egui::Id::new("edit_labels"))
                .open(&mut open)
                .collapsible(false)
                .default_width(430.0)
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        icon(ui, Icon::Folder, ORANGE);
                        ui.strong(self.text("Categoria", "Category"));
                    });
                    let mut categories: Vec<_> = self
                        .snapshot
                        .torrents
                        .iter()
                        .map(|t| t.category.clone())
                        .collect();
                    categories.sort();
                    categories.dedup();
                    egui::ComboBox::from_id_salt("torrent_category")
                        .selected_text(if self.category_draft.is_empty() {
                            self.text("Senza categoria", "Uncategorized")
                        } else {
                            &self.category_draft
                        })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(
                                &mut self.category_draft,
                                String::new(),
                                if self.language == Language::Italian {
                                    "Senza categoria"
                                } else {
                                    "Uncategorized"
                                },
                            );
                            for category in categories.iter().filter(|v| !v.is_empty()) {
                                ui.selectable_value(
                                    &mut self.category_draft,
                                    category.clone(),
                                    category,
                                );
                            }
                        });
                    ui.add(
                        egui::TextEdit::singleline(&mut self.category_draft)
                            .margin(Vec2::new(9.0, 6.0))
                            .hint_text(if self.language == Language::Italian {
                                "Oppure crea una categoria"
                            } else {
                                "Or create a category"
                            })
                            .desired_width(f32::INFINITY),
                    );
                    ui.separator();
                    ui.horizontal(|ui| {
                        icon(ui, Icon::Tag, PURPLE);
                        ui.strong("Tag");
                    });
                    let mut tags: Vec<_> = self
                        .snapshot
                        .torrents
                        .iter()
                        .flat_map(|t| t.tags.clone())
                        .collect();
                    tags.sort();
                    tags.dedup();
                    let mut chosen: Vec<String> = self
                        .tags_draft
                        .split(',')
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .collect();
                    ui.horizontal_wrapped(|ui| {
                        for tag in tags {
                            let mut checked = chosen.contains(&tag);
                            if ui.checkbox(&mut checked, &tag).changed() {
                                if checked {
                                    chosen.push(tag);
                                } else {
                                    chosen.retain(|v| v != &tag);
                                }
                                self.tags_draft = chosen.join(", ");
                            }
                        }
                    });
                    ui.add(
                        egui::TextEdit::singleline(&mut self.tags_draft)
                            .margin(Vec2::new(9.0, 6.0))
                            .hint_text(if self.language == Language::Italian {
                                "Nuovi tag, separati da virgola"
                            } else {
                                "New tags, separated by commas"
                            })
                            .desired_width(f32::INFINITY),
                    );
                    ui.separator();
                    if ui.button(self.text("Salva", "Save")).clicked() {
                        let mut tags: Vec<String> = self
                            .tags_draft
                            .split(',')
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_owned)
                            .collect();
                        tags.sort();
                        tags.dedup();
                        self.submit(DesktopAction::SetLabels {
                            torrent_id: id,
                            category: self.category_draft.trim().into(),
                            tags,
                        });
                        self.edit_labels = None;
                    }
                });
            if !open {
                self.edit_labels = None;
            }
        }
        if let Some(id) = self.remove_torrent {
            let mut open = true;
            egui::Window::new(self.text("Rimuovi torrent","Remove torrent")).id(egui::Id::new("remove_torrent")).open(&mut open).collapsible(false).default_width(420.0).show(ctx,|ui|{
                if let Some(t)=self.snapshot.torrents.iter().find(|t|t.id==id){ui.strong(&t.name);}
                ui.label(self.text("Il torrent verrà rimosso dalla lista. I file scaricati verranno conservati.","Remove this torrent from the list and keep downloaded files."));
                ui.separator();ui.horizontal(|ui|{
                    if ui.button(RichText::new(self.text("Rimuovi","Remove")).color(RED)).clicked(){self.submit(DesktopAction::Remove{torrent_id:id,delete_data:false});self.remove_torrent=None;}
                    if ui.button(self.text("Annulla","Cancel")).clicked(){self.remove_torrent=None;}
                });
            });
            if !open {
                self.remove_torrent = None;
            }
        }
    }
}

impl Desktop {
    fn floating_window(
        &mut self,
        ctx: &egui::Context,
        id: &str,
        title: &str,
        dimensions: ([f32; 2], [f32; 2]),
        position: Option<Pos2>,
        body: fn(&mut Self, &mut egui::Ui),
    ) -> bool {
        let (size, minimum) = dimensions;
        let mut open = true;
        let mut builder = egui::ViewportBuilder::default()
            .with_title(title)
            .with_icon(application_icon())
            .with_inner_size(size)
            .with_min_inner_size(minimum)
            .with_resizable(true);
        if let Some(position) = position {
            builder = builder.with_position(position);
        }
        let reposition = id == "peer_details_native" && self.popup_reposition;
        ctx.show_viewport_immediate(egui::ViewportId::from_hash_of(id), builder, |ctx, class| {
            if class == egui::ViewportClass::Embedded {
                let mut window = egui::Window::new(title);
                if reposition {
                    if let Some(anchor) = self.map_popup_pos {
                        window = window.current_pos(anchor + Vec2::new(16.0, -14.0));
                    }
                }
                window
                    .id(egui::Id::new(id))
                    .open(&mut open)
                    .collapsible(false)
                    .default_size(size)
                    .min_size(minimum)
                    .show(ctx, |ui| {
                        ui.set_max_width(size[0]);
                        egui::ScrollArea::vertical()
                            .max_height(size[1] - 45.0)
                            .show(ui, |ui| body(self, ui));
                    });
            } else {
                if reposition {
                    if let Some(position) = position {
                        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(position));
                    }
                }
                if ctx.input(|i| i.viewport().close_requested()) {
                    open = false;
                }
                egui::CentralPanel::default()
                    .frame(egui::Frame::central_panel(&ctx.style()).inner_margin(
                        if id == "peer_details_native" {
                            10.0
                        } else {
                            18.0
                        },
                    ))
                    .show(ctx, |ui| {
                        egui::ScrollArea::vertical()
                            .id_salt(id)
                            .auto_shrink([false, false])
                            .show(ui, |ui| body(self, ui));
                    });
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        });
        if reposition {
            self.popup_reposition = false;
        }
        open
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reviewed_file_dialog_and_map_boxes_render_in_both_themes_at_minimum_size() {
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
        let mut d = Desktop::new(bridge);
        d.add_open = true;
        d.add_input = "synthetic.torrent".into();
        d.preview_source = d.add_input.clone();
        d.add_destination = "C:/test-downloads".into();
        d.import_preview = Some(Ok(ImportPreview {
            name: "Fixture bundle".into(),
            files: vec![
                FileRow {
                    id: 0,
                    path: "folder/a.bin".into(),
                    size_bytes: 4096,
                    selected: true,
                    ..Default::default()
                },
                FileRow {
                    id: 1,
                    path: "folder/b.bin".into(),
                    size_bytes: 1024,
                    selected: false,
                    ..Default::default()
                },
            ],
        }));
        let ctx = egui::Context::default();
        configure_style(&ctx);
        for theme in [egui::Theme::Light, egui::Theme::Dark] {
            ctx.set_theme(theme);
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(820.0, 560.0))),
                    ..Default::default()
                },
                |ctx| d.dialogs(ctx),
            );
            assert!(!output.shapes.is_empty());
        }
        d.add_open = false;
        d.map_popup_pos = Some(Pos2::new(100.0, 100.0));
        d.map_client_selected = true;
        let output = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| d.map(ui));
        });
        assert!(!output.shapes.is_empty());
        d.map_client_selected = false;
        d.selected_peer = Some(5);
        d.map_cluster = vec![5];
        d.snapshot.peers = vec![PeerRow {
            connection_id: 5,
            endpoint: "192.0.2.1:5000".into(),
            torrent_ids: vec![42],
            fields: vec![DetailField {
                name: "Payload downloaded".into(),
                value: Some("512".into()),
                ..Default::default()
            }],
            ..Default::default()
        }];
        d.snapshot.torrents = vec![TorrentRow {
            id: 42,
            name: "Fixture".into(),
            selected_bytes: 1024,
            ..Default::default()
        }];
        let output = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| d.map(ui));
        });
        assert!(!output.shapes.is_empty());
        drop(d);
        join.join().unwrap();
    }
}
