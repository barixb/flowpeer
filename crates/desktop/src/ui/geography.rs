use super::*;

impl Desktop {
    pub(super) fn map(&mut self, ui: &mut egui::Ui) {
        let mut zoom_factor = None;
        let mut center_client = false;
        ui.horizontal_wrapped(|ui| {
            let selected = self
                .peer_filter
                .torrent_id
                .and_then(|id| self.snapshot.torrents.iter().find(|t| t.id == id))
                .map(|t| t.name.as_str())
                .unwrap_or(self.text("Tutti i torrent", "All torrents"));
            egui::ComboBox::from_id_salt("map_torrent")
                .width(220.0)
                .selected_text(selected)
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut self.peer_filter.torrent_id,
                        None,
                        if self.language == Language::Italian {
                            "Tutti i torrent"
                        } else {
                            "All torrents"
                        },
                    );
                    for t in &self.snapshot.torrents {
                        ui.selectable_value(&mut self.peer_filter.torrent_id, Some(t.id), &t.name);
                    }
                });
            egui::ComboBox::from_id_salt("map_traffic")
                .selected_text(match self.peer_filter.traffic {
                    TrafficFilter::All => self.text("Tutto il traffico", "All traffic"),
                    TrafficFilter::Downloading => "Download",
                    TrafficFilter::Uploading => "Upload",
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut self.peer_filter.traffic,
                        TrafficFilter::All,
                        if self.language == Language::Italian {
                            "Tutto il traffico"
                        } else {
                            "All traffic"
                        },
                    );
                    ui.selectable_value(
                        &mut self.peer_filter.traffic,
                        TrafficFilter::Downloading,
                        "Download",
                    );
                    ui.selectable_value(
                        &mut self.peer_filter.traffic,
                        TrafficFilter::Uploading,
                        "Upload",
                    );
                });
            if ui.button("−").clicked() {
                zoom_factor = Some(0.5);
            }
            if ui.button("+").clicked() {
                zoom_factor = Some(2.0);
            }
            if ui.button(self.text("Mondo", "World")).clicked() {
                self.viewport = MapViewport::default();
            }
            if ui
                .button(self.text("Centra su di me", "Center on me"))
                .clicked()
            {
                center_client = true;
            }
        });
        ui.horizontal(|ui| {
            icon(ui, Icon::User, ORANGE);
            ui.label(self.text("Tu", "You"));
            icon(ui, Icon::Server, BLUE);
            ui.label("Peer");
            ui.separator();
            ui.label(
                RichText::new(self.text(
                    "Posizioni IP approssimate · rotella per zoomare, trascina per spostarti",
                    "Approximate IP locations · scroll to zoom, drag to pan",
                ))
                .small()
                .weak(),
            );
        });
        let online = self
            .snapshot
            .settings
            .iter()
            .find(|s| s.key == "geo.map_style")
            .is_none_or(|s| s.requested_value != "offline");
        let list_height = if self.map_list_open {
            (ui.available_height() * 0.30).clamp(90.0, 170.0)
        } else {
            0.0
        };
        let size = Vec2::new(
            ui.available_width(),
            (ui.available_height() - 68.0 - list_height).max(120.0),
        );
        let (response, painter) = ui.allocate_painter(size, Sense::click_and_drag());
        let rect = response.rect;
        let painter = painter.with_clip_rect(rect);
        if let Some(factor) = zoom_factor {
            self.viewport.zoom_at(
                factor,
                rect.width() as f64 / 2.0,
                rect.height() as f64 / 2.0,
                rect.width() as f64,
                rect.height() as f64,
            );
        }
        if center_client {
            if let Some((lat, lon)) = map_reference(&self.snapshot.client_geography) {
                self.viewport.zoom = self.viewport.zoom.max(4.0);
                self.viewport.pan_x = -lon / 360.0 * self.viewport.zoom;
                self.viewport.pan_y = mercator_y(lat) * self.viewport.zoom * rect.width() as f64
                    / rect.height() as f64;
            }
        }
        if response.dragged() {
            let delta = ui.input(|i| i.pointer.delta());
            self.viewport.pan_x += delta.x as f64 / rect.width() as f64;
            self.viewport.pan_y += delta.y as f64 / rect.height() as f64;
        }
        if response.hovered() {
            let scroll = ui.input(|i| i.smooth_scroll_delta.y);
            if scroll != 0.0 {
                let pos = ui.input(|i| i.pointer.hover_pos()).unwrap_or(rect.center());
                self.viewport.zoom_at(
                    (scroll as f64 * 0.004).exp(),
                    (pos.x - rect.left()) as f64,
                    (pos.y - rect.top()) as f64,
                    rect.width() as f64,
                    rect.height() as f64,
                );
            }
        }
        let limit_x = (self.viewport.zoom - 1.0) * 0.5;
        let limit_y = ((rect.width() as f64 * self.viewport.zoom / rect.height() as f64 - 1.0)
            * 0.5)
            .max(0.0);
        self.viewport.pan_x = self.viewport.pan_x.clamp(-limit_x, limit_x);
        self.viewport.pan_y = self.viewport.pan_y.clamp(-limit_y, limit_y);
        painter.rect_filled(
            rect,
            0.0,
            if ui.visuals().dark_mode {
                Color32::from_rgb(28, 48, 65)
            } else {
                Color32::from_rgb(173, 209, 221)
            },
        );
        crate::map_background::paint(&painter, rect, self.viewport);
        if online {
            self.map_tiles.paint(ui, rect, self.viewport);
        }
        let mut marker_peers = self.snapshot.peers.clone();
        for peer in &mut marker_peers {
            if let GeoEstimate::Country {
                code,
                source,
                dataset_revision,
                ..
            } = &peer.geography
            {
                if let Some((latitude, longitude)) = crate::map_background::country_anchor(code) {
                    peer.geography = GeoEstimate::Coordinates {
                        country: code.clone(),
                        region: None,
                        city: None,
                        latitude,
                        longitude,
                        level: "country label anchor".into(),
                        accuracy_radius_km: None,
                        source: source.clone(),
                        dataset_revision: dataset_revision.clone(),
                    };
                }
            }
        }
        let markers = build_map(
            &marker_peers,
            &self.peer_filter,
            self.viewport,
            rect.width() as f64,
            rect.height() as f64,
            22.0,
        );
        let map = build_map(
            &self.snapshot.peers,
            &self.peer_filter,
            self.viewport,
            rect.width() as f64,
            rect.height() as f64,
            22.0,
        );
        let client = map_reference(&self.snapshot.client_geography)
            .and_then(|(lat, lon)| {
                self.viewport
                    .project(lat, lon, rect.width() as f64, rect.height() as f64)
            })
            .map(|p| offset(rect, p));
        for cluster in &markers.clusters {
            let mut pos = offset(rect, (cluster.x, cluster.y));
            if client.is_some_and(|c| c.distance(pos) < 20.0) {
                pos += Vec2::new(19.0, 0.0);
            }
            if let Some(c) = client {
                let delta = pos - c;
                if delta.length() > 26.0 {
                    let direction = delta.normalized();
                    let width = (0.55 + self.viewport.zoom.log2() as f32 * 0.035).clamp(0.55, 1.05);
                    painter.line_segment(
                        [c + direction * 12.0, pos - direction * 12.0],
                        Stroke::new(width, Color32::from_rgba_unmultiplied(40, 115, 180, 90)),
                    );
                }
            }
            painter.circle_filled(pos, 11.0, Color32::from_white_alpha(230));
            paint_icon(&painter, pos, Icon::Server, BLUE, 0.9);
            if cluster.connection_ids.len() > 1 {
                painter.text(
                    pos + Vec2::new(9.0, -11.0),
                    egui::Align2::LEFT_CENTER,
                    cluster.connection_ids.len().to_string(),
                    egui::FontId::proportional(11.0),
                    if ui.visuals().dark_mode {
                        Color32::WHITE
                    } else {
                        Color32::BLACK
                    },
                );
            }
            if response.clicked()
                && response
                    .interact_pointer_pos()
                    .is_some_and(|p| p.distance(pos) < 14.0)
            {
                self.selected_peer = cluster.connection_ids.first().copied();
                self.map_cluster = cluster.connection_ids.clone();
                self.map_client_selected = false;
                self.open_map_info(ui.ctx(), pos);
            }
        }
        if let Some(pos) = client.filter(|p| rect.contains(*p)) {
            painter.circle_filled(pos, 11.0, Color32::from_white_alpha(235));
            paint_icon(&painter, pos, Icon::User, ORANGE, 1.05);
            if response.clicked()
                && response
                    .interact_pointer_pos()
                    .is_some_and(|p| p.distance(pos) < 14.0)
            {
                self.map_client_selected = true;
                self.selected_peer = None;
                self.open_map_info(ui.ctx(), pos);
            }
        }
        // Attribution remains on the map independently of popup position/theme.
        let credit = if online {
            "© OpenStreetMap contributors"
        } else {
            "Natural Earth · public domain"
        };
        let credit_rect = Rect::from_min_size(
            rect.left_bottom() + Vec2::new(0.0, -21.0),
            Vec2::new(212.0, 21.0),
        );
        painter.rect_filled(credit_rect, 0.0, Color32::from_white_alpha(235));
        painter.text(
            credit_rect.left_center() + Vec2::new(5.0, 0.0),
            egui::Align2::LEFT_CENTER,
            credit,
            egui::FontId::proportional(11.0),
            Color32::from_rgb(35, 65, 90),
        );
        if ui
            .interact(credit_rect, ui.id().with("map_credit"), Sense::click())
            .on_hover_text("https://www.openstreetmap.org/copyright")
            .clicked()
            && online
        {
            ui.ctx().open_url(egui::OpenUrl::new_tab(
                "https://www.openstreetmap.org/copyright",
            ));
        }

        ui.horizontal(|ui| {
            ui.label(format!(
                "{} peer · {} {} · {} {}",
                map.filtered_connections,
                map.country_only_connections,
                self.text("solo paese", "country only"),
                map.unavailable_connections + map.pending_connections,
                self.text("senza posizione", "unlocated")
            ));
            if online {
                if let Some(error) = &self.map_tiles.error {
                    ui.label(RichText::new(error).small().color(ORANGE));
                }
            }
        });
        ui.horizontal(|ui| {
            let label = if self.map_list_open {
                self.text("Comprimi elenco peer", "Collapse peer list")
            } else {
                self.text("Espandi elenco peer", "Expand peer list")
            };
            if disclosure(ui, self.map_list_open, label).clicked() {
                self.map_list_open = !self.map_list_open;
            }
            if ui
                .selectable_label(
                    self.map_list_open,
                    self.text("Elenco peer e posizioni", "Peer list and locations"),
                )
                .clicked()
            {
                self.map_list_open = !self.map_list_open;
            }
        });
        if self.map_list_open {
            let filtered: Vec<_> = self
                .snapshot
                .peers
                .iter()
                .filter(|p| self.peer_filter.matches(p))
                .cloned()
                .collect();
            egui::ScrollArea::vertical().id_salt("map_peer_list").max_height(list_height).auto_shrink([false,false]).show(ui,|ui|{
                if filtered.is_empty(){ui.label(self.text("Nessun peer corrisponde ai filtri correnti. Avvia un torrent o seleziona Tutti i torrent.","No peers match the current filters. Start a torrent or select All torrents."));}
                for peer in filtered {
                    ui.horizontal(|ui|{
                        flags::flag(ui,peer.geography.country(),&mut self.flag_textures);
                        if ui.selectable_label(self.selected_peer==Some(peer.connection_id),&peer.endpoint).clicked(){
                            self.selected_peer=Some(peer.connection_id);self.map_cluster=vec![peer.connection_id];self.map_client_selected=false;self.open_map_info(ui.ctx(),rect.center());
                        }
                        ui.label(peer.geography.summary());
                        ui.label(format!("↓ {} ↑ {}",rate(peer.download_bps),rate(peer.upload_bps)));
                    });
                }
            });
        }
    }
}

pub(super) fn peer_host(endpoint: &str) -> String {
    endpoint
        .parse::<std::net::SocketAddr>()
        .map(|p| p.ip().to_canonical().to_string())
        .unwrap_or_else(|_| endpoint.into())
}
pub(super) fn peer_received(peer: &PeerRow) -> Option<u64> {
    peer.fields
        .iter()
        .find(|f| f.name == "Payload downloaded")
        .and_then(|f| f.value.as_ref())
        .and_then(|s| s.parse().ok())
}

impl Desktop {
    pub(super) fn open_map_info(&mut self, ctx: &egui::Context, anchor: Pos2) {
        self.map_popup_pos = Some(anchor);
        let origin = ctx
            .input(|i| i.viewport().inner_rect.map(|r| r.min))
            .unwrap_or(Pos2::ZERO);
        let point = origin + anchor.to_vec2();
        let size = if self.map_client_selected {
            Vec2::new(294.0, 218.0)
        } else {
            Vec2::new(314.0, 318.0)
        };
        let work = native_dialog::monitor_work_area(point.x, point.y, ctx.pixels_per_point())
            .map(|r| Rect::from_min_max(Pos2::new(r[0], r[1]), Pos2::new(r[2], r[3])))
            .or_else(|| {
                ctx.input(|i| {
                    i.viewport()
                        .monitor_size
                        .map(|size| Rect::from_min_size(Pos2::ZERO, size))
                })
            })
            .unwrap_or(Rect::from_min_size(origin, ctx.content_rect().size()));
        self.popup_screen_position = Some(adjacent_popup_position(point, size, work));
        self.popup_reposition = true;
    }
}
pub(super) fn adjacent_popup_position(anchor: Pos2, size: Vec2, work: Rect) -> Pos2 {
    let margin = 6.0;
    let gap = 16.0;
    let right = anchor.x + gap;
    let x = if right + size.x <= work.right() - margin {
        right
    } else {
        anchor.x - gap - size.x
    };
    Pos2::new(
        x.clamp(
            work.left() + margin,
            (work.right() - size.x - margin).max(work.left() + margin),
        ),
        (anchor.y - 14.0).clamp(
            work.top() + margin,
            (work.bottom() - size.y - margin).max(work.top() + margin),
        ),
    )
}
