use super::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
struct SavedLayout {
    widths: [f32; 12],
    columns: [bool; 12],
    peer_widths: [f32; 7],
    selected_torrent: Option<u128>,
    tab: u8,
    split: f32,
    sidebar_width: f32,
    window_size: Option<[f32; 2]>,
    window_position: Option<[f32; 2]>,
    map_view: [f64; 3],
    map_list_open: bool,
    closed_folders: Vec<String>,
    torrent_sort: Option<(usize, bool)>,
    peer_sort: Option<(usize, bool)>,
}
impl Default for SavedLayout {
    fn default() -> Self {
        Self {
            widths: [
                300.0, 90.0, 110.0, 125.0, 65.0, 65.0, 105.0, 105.0, 75.0, 60.0, 100.0, 100.0,
            ],
            columns: [true; 12],
            peer_widths: [65.0, 190.0, 85.0, 170.0, 105.0, 105.0, 220.0],
            selected_torrent: None,
            tab: 0,
            split: 0.53,
            sidebar_width: 172.0,
            window_size: None,
            window_position: None,
            map_view: [1.0, 0.0, 0.0],
            map_list_open: false,
            closed_folders: Vec::new(),
            torrent_sort: None,
            peer_sort: None,
        }
    }
}

impl Desktop {
    pub(super) fn restore_layout(&mut self, ctx: &egui::Context, value: &str) {
        let data = serde_json::from_str::<SavedLayout>(value).unwrap_or_default();
        self.widths = std::array::from_fn(|i| bounded(data.widths[i], 50.0, 900.0, 150.0));
        self.columns = data.columns;
        self.columns[0] = true;
        self.peer_widths =
            std::array::from_fn(|i| bounded(data.peer_widths[i], 45.0, 900.0, 120.0));
        self.tab = match data.tab {
            1 => Tab::Files,
            2 => Tab::Peers,
            3 => Tab::Pieces,
            4 => Tab::Trackers,
            _ => Tab::General,
        };
        self.table_fraction = bounded(data.split, 0.15, 0.82, 0.53);
        self.sidebar_width = bounded(data.sidebar_width, 140.0, 350.0, 172.0);
        self.map_list_open = data.map_list_open;
        self.closed_folders = data.closed_folders.into_iter().take(2048).collect();
        self.query.sort = data.torrent_sort.filter(|(c, _)| *c < 12);
        self.peer_sort = data.peer_sort.filter(|(c, _)| *c < 7);
        if data.map_view.iter().all(|v| v.is_finite())
            && (1.0..=524288.0).contains(&data.map_view[0])
        {
            self.viewport = MapViewport {
                zoom: data.map_view[0],
                pan_x: data.map_view[1],
                pan_y: data.map_view[2],
            };
        }
        if let Some([w, h]) = data.window_size.filter(|v| v.iter().all(|v| v.is_finite())) {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(
                w.clamp(820.0, 7680.0),
                h.clamp(560.0, 4320.0),
            )));
        }
        if let Some([x, y]) = data
            .window_position
            .filter(|v| v.iter().all(|v| v.is_finite() && v.abs() < 64000.0))
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(Pos2::new(x, y)));
        }
        // Popups, selected peers and main view are deliberately session-only.
        self.selected = data
            .selected_torrent
            .filter(|id| self.snapshot.torrents.iter().any(|t| t.id == *id));
        if let Some(torrent_id) = self.selected {
            let _ = self
                .bridge
                .send(DesktopAction::SelectTorrent { torrent_id });
        }
        self.view = View::Transfers;
        self.layout_loaded = true;
        self.layout_saved = value.into();
    }

    pub(super) fn persist_layout(&mut self, ctx: &egui::Context) {
        if !self.layout_loaded {
            return;
        }
        let (size, pos) = ctx.input(|i| {
            let v = i.viewport();
            (
                v.inner_rect.map(|r| [r.width(), r.height()]),
                v.outer_rect.map(|r| [r.left(), r.top()]),
            )
        });
        let data = SavedLayout {
            widths: self.widths,
            columns: self.columns,
            peer_widths: self.peer_widths,
            selected_torrent: self.selected,
            tab: match self.tab {
                Tab::General => 0,
                Tab::Files => 1,
                Tab::Peers => 2,
                Tab::Pieces => 3,
                Tab::Trackers => 4,
            },
            split: self.table_fraction,
            sidebar_width: self.sidebar_width,
            window_size: size,
            window_position: pos,
            map_view: [self.viewport.zoom, self.viewport.pan_x, self.viewport.pan_y],
            map_list_open: self.map_list_open,
            closed_folders: self.closed_folders.iter().take(2048).cloned().collect(),
            torrent_sort: self.query.sort,
            peer_sort: self.peer_sort,
        };
        let Ok(value) = serde_json::to_string(&data) else {
            return;
        };
        if value != self.layout_candidate {
            self.layout_candidate = value.clone();
            self.layout_changed_at = Instant::now();
        }
        let closing = ctx.input(|i| i.viewport().close_requested());
        if value != self.layout_saved
            && self.layout_waiting.as_ref() != Some(&value)
            && (closing || self.layout_changed_at.elapsed() > Duration::from_millis(450))
            && self
                .bridge
                .send(DesktopAction::SaveLayout {
                    value: value.clone(),
                })
                .is_ok()
        {
            self.layout_waiting = Some(value);
        }
    }
}
fn bounded(v: f32, min: f32, max: f32, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(min, max)
    } else {
        fallback
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn layout_roundtrip_preserves_geometry_and_tabs_but_resets_view_and_popups() {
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
        let mut layout = SavedLayout::default();
        let torrent_id = u128::MAX - 1000;
        layout.selected_torrent = Some(torrent_id);
        d.snapshot.torrents = vec![TorrentRow {
            id: torrent_id,
            ..Default::default()
        }];
        layout.widths[0] = 420.0;
        layout.peer_widths[1] = 270.0;
        layout.tab = 2;
        layout.split = 0.4;
        layout.closed_folders = vec!["42:bundle/docs".into()];
        layout.map_list_open = true;
        d.view = View::Map;
        d.restore_layout(
            &egui::Context::default(),
            &serde_json::to_string(&layout).unwrap(),
        );
        assert_eq!(d.selected, Some(torrent_id));
        assert_eq!(d.widths[0], 420.0);
        assert_eq!(d.peer_widths[1], 270.0);
        assert!(d.tab == Tab::Peers);
        assert!(d.view == View::Transfers);
        assert!(!d.settings_open && !d.add_open);
        assert!(d.closed_folders.contains("42:bundle/docs"));
        d.restore_layout(&egui::Context::default(), "bad data");
        assert_eq!(d.widths[0], 300.0);
        drop(d);
        join.join().unwrap();
    }
}
