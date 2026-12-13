use super::*;
use geography::{peer_host, peer_received};
impl Desktop {
    pub(super) fn peer_window_contents(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            icon(
                ui,
                if self.map_client_selected {
                    Icon::User
                } else {
                    Icon::Server
                },
                BLUE,
            );
            ui.strong(if self.map_client_selected {
                self.text("Il tuo client", "Your client")
            } else {
                self.text("Dettagli peer", "Peer details")
            });
        });
        ui.separator();
        if self.map_client_selected {
            ui.label(
                RichText::new(format!(
                    "IP: {}",
                    if self.hide_ip {
                        "•••••••••••••••"
                    } else {
                        self.snapshot.client_ip.as_deref().unwrap_or("—")
                    }
                ))
                .strong(),
            );
            let last = self.snapshot.stats_history.last();
            compact_rates(
                ui,
                last.and_then(|s| s.download_bps),
                last.and_then(|s| s.upload_bps),
            );
            ui.add(
                egui::Label::new(
                    RichText::new(self.snapshot.client_geography.summary())
                        .small()
                        .weak(),
                )
                .truncate(),
            )
            .on_hover_text(self.snapshot.client_geography.summary());
            return;
        }
        if let Some(peer) = self
            .selected_peer
            .and_then(|id| self.snapshot.peers.iter().find(|p| p.connection_id == id))
        {
            self.popup_peer_host = Some(peer_host(&peer.endpoint));
        }
        let host = self.popup_peer_host.clone().unwrap_or_default();
        let hosts: std::collections::BTreeMap<_, _> = self
            .snapshot
            .peers
            .iter()
            .filter(|p| self.map_cluster.contains(&p.connection_id))
            .map(|p| (peer_host(&p.endpoint), p.connection_id))
            .collect();
        if hosts.len() > 1 {
            egui::ComboBox::from_id_salt("cluster_peer")
                .selected_text(&host)
                .show_ui(ui, |ui| {
                    for (name, id) in hosts {
                        ui.selectable_value(&mut self.selected_peer, Some(id), name);
                    }
                });
        }
        let peers: Vec<_> = self
            .snapshot
            .peers
            .iter()
            .filter(|p| peer_host(&p.endpoint) == host)
            .cloned()
            .collect();
        let connected = !peers.is_empty();
        ui.horizontal(|ui| {
            flags::flag(
                ui,
                peers.first().and_then(|p| p.geography.country()),
                &mut self.flag_textures,
            );
            ui.add(egui::Label::new(RichText::new(&host).strong()).truncate())
                .on_hover_text(&host);
        });
        ui.label(
            RichText::new(if connected {
                self.text("Connesso", "Connected")
            } else {
                self.text("Disconnesso", "Disconnected")
            })
            .small()
            .color(if connected { GREEN } else { ORANGE }),
        );
        let down = if connected {
            peers.iter().try_fold(0_u64, |sum, p| {
                p.download_bps.map(|v| sum.saturating_add(v))
            })
        } else {
            None
        };
        let up = if connected {
            peers
                .iter()
                .try_fold(0_u64, |sum, p| p.upload_bps.map(|v| sum.saturating_add(v)))
        } else {
            None
        };
        compact_rates(ui, down, up);
        let ids: std::collections::BTreeSet<_> = peers
            .iter()
            .flat_map(|p| p.torrent_ids.iter().copied())
            .collect();
        let total = self
            .snapshot
            .torrents
            .iter()
            .filter(|t| ids.contains(&t.id))
            .fold(0_u64, |s, t| s.saturating_add(t.selected_bytes));
        let received = if connected {
            peers.iter().try_fold(0_u64, |sum, p| {
                peer_received(p).map(|v| sum.saturating_add(v))
            })
        } else {
            None
        };
        ui.add_space(3.0);
        ui.horizontal(|ui| {
            ui.strong(self.text("Dati serviti", "Data served"));
            icon(ui, Icon::Info, BLUE);
            ui.response().on_hover_text(self.text(
                "Quota delle connessioni attive; i singoli file non sono attribuibili al peer.",
                "Active connection share; individual files cannot be attributed to the peer.",
            ));
        });
        let width = ui.available_width();
        classic_progress(ui, received.and_then(|v| progress(v, total)), width, GREEN);
        ui.label(
            RichText::new(format!(
                "{} / {}",
                received.map(format_bytes).unwrap_or("—".into()),
                if total > 0 {
                    format_bytes(total)
                } else {
                    "—".into()
                }
            ))
            .small()
            .weak(),
        );
        for torrent in self
            .snapshot
            .torrents
            .iter()
            .filter(|t| ids.contains(&t.id))
        {
            ui.horizontal(|ui| {
                icon(ui, Icon::Folder, ORANGE);
                ui.add(
                    egui::Label::new(
                        RichText::new(&torrent.name)
                            .strong()
                            .color(ui.visuals().selection.stroke.color),
                    )
                    .truncate(),
                )
                .on_hover_text(&torrent.name);
            });
            let files: Vec<_> = torrent.files.iter().filter(|f| f.selected).collect();
            egui::CollapsingHeader::new(format!(
                "{} ({})",
                self.text("File selezionati", "Selected files"),
                files.len()
            ))
            .id_salt(("peer_files", torrent.id))
            .default_open(false)
            .show(ui, |ui| {
                for file in files.iter().take(100) {
                    ui.horizontal(|ui| {
                        icon(ui, Icon::File, ui.visuals().text_color());
                        ui.add(egui::Label::new(&file.path).truncate())
                            .on_hover_text(&file.path);
                    });
                }
                if files.len() > 100 {
                    ui.weak(self.text(
                        "Altri file nella scheda Contenuto.",
                        "More files in the Content tab.",
                    ));
                }
            });
        }
        if self
            .last_snapshot
            .is_some_and(|at| at.elapsed() > Duration::from_secs(2))
        {
            ui.label(
                RichText::new(self.text("Aggiornamento in attesa…", "Waiting for update…"))
                    .small()
                    .color(ORANGE),
            );
        }
    }
}
fn compact_rates(ui: &mut egui::Ui, down: Option<u64>, up: Option<u64>) {
    egui::Frame::group(ui.style())
        .corner_radius(4.0)
        .inner_margin(5.0)
        .show(ui, |ui| {
            ui.set_min_width((ui.available_width() - 1.0).max(100.0));
            for (kind, color, label, value) in [
                (Icon::Down, GREEN, "Download", down),
                (Icon::Up, PURPLE, "Upload", up),
            ] {
                ui.horizontal(|ui| {
                    icon(ui, kind, color);
                    ui.label(label);
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.strong(rate(value));
                    });
                });
            }
        });
}
