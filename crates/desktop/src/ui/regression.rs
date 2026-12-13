use super::*;
struct Empty;
impl DesktopBackend for Empty {
    fn snapshot(&mut self) -> Result<DesktopSnapshot, String> {
        Ok(Default::default())
    }
    fn execute(&mut self, _: DesktopAction) -> Result<String, String> {
        Ok(String::new())
    }
}
fn text_pos(output: &egui::FullOutput, needle: &str) -> Option<Pos2> {
    output.shapes.iter().find_map(|s| match &s.shape {
        egui::Shape::Text(t) if t.galley.job.text == needle => Some(t.pos),
        _ => None,
    })
}
fn input() -> egui::RawInput {
    egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(820.0, 560.0))),
        ..Default::default()
    }
}

#[test]
fn adding_a_torrent_waits_for_browse_before_opening_the_native_picker() {
    let (bridge, join) = worker::spawn(Box::new(Empty)).unwrap();
    let mut d = Desktop::new(bridge);
    d.begin_import(false);
    assert!(d.add_open);
    assert!(d.picker.is_none());
    assert!(d.add_input.is_empty());
    drop(d);
    join.join().unwrap();
}

#[test]
fn map_peer_list_is_inside_the_window_and_empty_state_is_explicit() {
    let (bridge, join) = worker::spawn(Box::new(Empty)).unwrap();
    let mut d = Desktop::new(bridge);
    d.map_list_open = true;
    d.snapshot.peers = vec![PeerRow {
        connection_id: 1,
        endpoint: "192.0.2.10:5000".into(),
        geography: GeoEstimate::Country {
            code: "IT".into(),
            name: "Italy".into(),
            source: "fixture".into(),
            dataset_revision: "1".into(),
        },
        ..Default::default()
    }];
    let ctx = egui::Context::default();
    configure_style(&ctx);
    let mut output = ctx.run(input(), |ctx| {
        d.top(ctx);
        d.status(ctx);
        d.navigation(ctx);
        egui::CentralPanel::default().show(ctx, |ui| d.map(ui));
    });
    for _ in 0..2 {
        output = ctx.run(input(), |ctx| {
            d.top(ctx);
            d.status(ctx);
            d.navigation(ctx);
            egui::CentralPanel::default().show(ctx, |ui| d.map(ui));
        });
    }
    let pos = text_pos(&output, "192.0.2.10:5000").expect("Endpoint must be painted in the list");
    assert!(pos.y < 535.0, "{pos:?}");
    d.snapshot.peers.clear();
    let output = ctx.run(input(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| d.map(ui));
    });
    assert!(text_pos(&output,"Nessun peer corrisponde ai filtri correnti. Avvia un torrent o seleziona Tutti i torrent.").is_some());
    drop(d);
    join.join().unwrap();
}

#[test]
fn content_folders_collapse_with_root_visible_and_piece_priority_is_not_editable() {
    let (bridge, join) = worker::spawn(Box::new(Empty)).unwrap();
    let mut d = Desktop::new(bridge);
    let t = TorrentRow {
        id: 42,
        name: "bundle".into(),
        files: vec![FileRow {
            id: 0,
            path: "docs/readme.txt".into(),
            size_bytes: 10,
            selected: true,
            ..Default::default()
        }],
        pieces: vec![PieceRow {
            index: 0,
            ..Default::default()
        }],
        ..Default::default()
    };
    let ctx = egui::Context::default();
    let output = ctx.run(input(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| d.files(ui, &t));
    });
    assert!(text_pos(&output, "bundle").is_some());
    assert!(text_pos(&output, "readme.txt").is_some());
    d.closed_folders.insert("42:docs".into());
    let output = ctx.run(input(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| d.files(ui, &t));
    });
    assert!(text_pos(&output, "docs").is_some());
    assert!(text_pos(&output, "readme.txt").is_none());
    let output = ctx.run(input(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| d.pieces(ui, &t));
    });
    assert!(text_pos(&output, "Automatica").is_some());
    drop(d);
    join.join().unwrap();
}

#[test]
fn speed_graph_prints_both_rates_at_the_hover_reference() {
    let (bridge, join) = worker::spawn(Box::new(Empty)).unwrap();
    let mut d = Desktop::new(bridge);
    d.snapshot.stats_history = vec![
        StatsSample {
            elapsed_ms: 0,
            download_bps: Some(1024),
            upload_bps: Some(512),
        },
        StatsSample {
            elapsed_ms: 1000,
            download_bps: Some(2048),
            upload_bps: Some(1024),
        },
    ];
    let ctx = egui::Context::default();
    for _ in 0..2 {
        let _ = ctx.run(input(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| d.statistics(ui));
        });
    }
    let mut hover = input();
    hover
        .events
        .push(egui::Event::PointerMoved(Pos2::new(780.0, 120.0)));
    let output = ctx.run(hover, |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| d.statistics(ui));
    });
    assert!(text_pos(&output, "Download: 1.00 KiB/s").is_some());
    assert!(text_pos(&output, "Upload: 512 B/s").is_some());
    drop(d);
    join.join().unwrap();
}

#[test]
fn ip_eye_and_tab_labels_share_their_visual_center() {
    let ctx = egui::Context::default();
    let mut eye = Rect::NOTHING;
    let mut tab = Rect::NOTHING;
    let output = ctx.run(input(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            eye = ip_visibility(ui, "203.0.113.5", false, "Hide IP").rect;
            tab = icon_selectable(ui, true, Icon::Info, BLUE, "General").rect;
        });
    });
    for (needle, rect) in [("IP: 203.0.113.5", eye), ("General", tab)] {
        let text = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.job.text == needle => Some(t),
                _ => None,
            })
            .unwrap();
        assert!((text.pos.y + text.galley.size().y * 0.5 - rect.center().y).abs() < 0.1);
        if needle == "General" {
            assert!((text.pos.x - tab.left() - 25.0).abs() < 0.1);
        }
    }
}

#[test]
fn content_confirmation_cancels_without_action_and_sends_only_after_confirm() {
    use std::sync::{Arc, Mutex};
    struct Recorder(Arc<Mutex<Vec<DesktopAction>>>);
    impl DesktopBackend for Recorder {
        fn snapshot(&mut self) -> Result<DesktopSnapshot, String> {
            Ok(Default::default())
        }
        fn execute(&mut self, action: DesktopAction) -> Result<String, String> {
            self.0.lock().unwrap().push(action);
            Ok("applied".into())
        }
    }
    let actions = Arc::new(Mutex::new(Vec::new()));
    let (bridge, join) = worker::spawn(Box::new(Recorder(actions.clone()))).unwrap();
    let mut d = Desktop::new(bridge);
    let ctx = egui::Context::default();
    for (selected, ids, confirm) in [
        (false, vec![0, 1], false),
        (false, vec![0, 1], true),
        (true, vec![1], true),
    ] {
        d.pending_file_selection = Some(details::FileSelectionChange {
            torrent_id: 42,
            file_ids: ids.clone(),
            selected,
            name: "docs".into(),
        });
        let mut output = ctx.run(input(), |ctx| d.file_selection_confirmation(ctx));
        for _ in 0..2 {
            output = ctx.run(input(), |ctx| d.file_selection_confirmation(ctx));
        }
        let target = text_pos(&output, if confirm { "Conferma" } else { "Annulla" }).unwrap()
            + Vec2::new(12.0, 7.0);
        let before = actions.lock().unwrap().len();
        let mut press = input();
        press.events = vec![
            egui::Event::PointerMoved(target),
            egui::Event::PointerButton {
                pos: target,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: Default::default(),
            },
        ];
        let _ = ctx.run(press, |ctx| d.file_selection_confirmation(ctx));
        let mut release = input();
        release.events = vec![egui::Event::PointerButton {
            pos: target,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: Default::default(),
        }];
        let _ = ctx.run(release, |ctx| d.file_selection_confirmation(ctx));
        assert!(d.pending_file_selection.is_none());
        if confirm {
            let deadline = Instant::now() + Duration::from_secs(1);
            while actions.lock().unwrap().len() == before && Instant::now() < deadline {
                std::thread::yield_now();
            }
            assert_eq!(
                actions.lock().unwrap().last(),
                Some(&DesktopAction::SetFilesSelected {
                    torrent_id: 42,
                    file_ids: ids,
                    selected
                })
            );
        } else {
            assert_eq!(actions.lock().unwrap().len(), before);
        }
    }
    drop(d);
    join.join().unwrap();
}

#[test]
fn peer_details_show_actual_metrics_files_and_disconnect_without_fabricated_rates() {
    let (bridge, join) = worker::spawn(Box::new(Empty)).unwrap();
    let mut d = Desktop::new(bridge);
    d.language = Language::English;
    d.selected_peer = Some(5);
    d.snapshot.peers = vec![PeerRow {
        connection_id: 5,
        endpoint: "192.0.2.5:5000".into(),
        torrent_ids: vec![42],
        download_bps: Some(1024),
        upload_bps: Some(0),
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
        files: vec![FileRow {
            path: "docs/readme.txt".into(),
            selected: true,
            ..Default::default()
        }],
        ..Default::default()
    }];
    let ctx = egui::Context::default();
    let output = ctx.run(input(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| d.peer_window_contents(ui));
    });
    for needle in ["192.0.2.5", "Connected", "1.00 KiB/s", "50.0%"] {
        assert!(text_pos(&output, needle).is_some(), "missing {needle}");
    }
    let output = ctx.run(input(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| d.peer_window_contents(ui));
    });
    assert!(text_pos(&output, "docs/readme.txt").is_none());
    let target = text_pos(&output, "Selected files (1)").unwrap() + Vec2::new(8.0, 7.0);
    for pressed in [true, false] {
        let mut click = input();
        click.events = vec![
            egui::Event::PointerMoved(target),
            egui::Event::PointerButton {
                pos: target,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            },
        ];
        let _ = ctx.run(click, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| d.peer_window_contents(ui));
        });
    }
    let mut expanded = ctx.run(input(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| d.peer_window_contents(ui));
    });
    for _ in 0..12 {
        expanded = ctx.run(input(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| d.peer_window_contents(ui));
        });
    }
    assert!(text_pos(&expanded, "docs/readme.txt").is_some());
    d.snapshot.peers.clear();
    d.selected_peer = None;
    let output = ctx.run(input(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| d.peer_window_contents(ui));
    });
    assert!(text_pos(&output, "Disconnected").is_some());
    assert!(text_pos(&output, "192.0.2.5").is_some());
    assert!(text_pos(&output, "1.00 KiB/s").is_none());
    drop(d);
    join.join().unwrap();
}

#[test]
fn configured_colors_reach_torrent_rows_and_progress() {
    let (bridge, join) = worker::spawn(Box::new(Empty)).unwrap();
    let mut d = Desktop::new(bridge);
    d.snapshot.settings = vec![SettingView {
        key: "colors.stopped".into(),
        requested_value: "#123456".into(),
        ..Default::default()
    }];
    let ctx = egui::Context::default();
    let mut color = Color32::WHITE;
    let _ = ctx.run(input(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            color = d.torrent_display_color(
                ui,
                &TorrentRow {
                    state: "Stopped".into(),
                    ..Default::default()
                },
            );
        });
    });
    assert_eq!(color, Color32::from_rgb(0x12, 0x34, 0x56));
    drop(d);
    join.join().unwrap();
}

#[test]
fn peer_details_keep_metrics_inside_the_compact_popup_in_both_themes() {
    let (bridge, join) = worker::spawn(Box::new(Empty)).unwrap();
    let mut d = Desktop::new(bridge);
    d.selected_peer = Some(5);
    d.snapshot.peers = vec![PeerRow {
        connection_id: 5,
        endpoint: "192.0.2.5:5000".into(),
        torrent_ids: vec![42],
        download_bps: Some(1024),
        upload_bps: Some(0),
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
        files: vec![FileRow {
            path: "docs/a-very-long-directory-name/readme.txt".into(),
            selected: true,
            ..Default::default()
        }],
        ..Default::default()
    }];
    let ctx = egui::Context::default();
    configure_style(&ctx);
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        ctx.set_theme(theme);
        let mut right = 0.0;
        let output = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(360.0, 420.0))),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::central_panel(&ctx.style()).inner_margin(16.0))
                    .show(ctx, |ui| {
                        egui::ScrollArea::vertical()
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                d.peer_window_contents(ui);
                                right = ui.min_rect().right();
                            });
                    });
            },
        );
        assert!(right <= 345.0, "Popup expanded horizontally: {right}");
        assert!(text_pos(&output, "50.0%").is_some_and(|p| p.y < 400.0));
    }
    let icon = application_icon();
    assert_eq!((icon.width, icon.height), (256, 256));
    assert!(icon.rgba.chunks_exact(4).any(|p| p[3] == 0));
    assert!(
        icon.rgba
            .chunks_exact(4)
            .any(|p| p[1] > 200 && p[2] > 200 && p[3] > 200)
    );
    drop(d);
    join.join().unwrap();
}

#[test]
fn popup_positions_are_adjacent_and_flip_at_monitor_edges_including_negative_origins() {
    for (work, anchor) in [
        (
            Rect::from_min_size(Pos2::ZERO, Vec2::new(1920.0, 1040.0)),
            Pos2::new(400.0, 300.0),
        ),
        (
            Rect::from_min_size(Pos2::ZERO, Vec2::new(1920.0, 1040.0)),
            Pos2::new(1850.0, 990.0),
        ),
        (
            Rect::from_min_size(Pos2::new(-1920.0, -200.0), Vec2::new(1920.0, 1040.0)),
            Pos2::new(-30.0, 800.0),
        ),
    ] {
        let size = Vec2::new(314.0, 318.0);
        let pos = geography::adjacent_popup_position(anchor, size, work);
        assert!(work.contains_rect(Rect::from_min_size(pos, size)));
        assert!(
            (pos.x - anchor.x - 16.0).abs() < 0.1 || (pos.x + size.x - anchor.x + 16.0).abs() < 0.1
        );
    }
}

#[test]
fn styled_import_has_a_framed_empty_state_and_stays_within_existing_window_sizes() {
    let (bridge, join) = worker::spawn(Box::new(Empty)).unwrap();
    let mut d = Desktop::new(bridge);
    d.language = Language::English;
    d.add_open = true;
    d.add_magnet = true;
    d.add_destination = "C:/downloads".into();
    let ctx = egui::Context::default();
    configure_style(&ctx);
    for (w, h) in [(760.0, 570.0), (520.0, 380.0)] {
        let mut right = 0.0;
        let mut output = ctx.run(
            egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(w, h))),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::central_panel(&ctx.style()).inner_margin(18.0))
                    .show(ctx, |ui| {
                        d.import_form(ui);
                        right = ui.min_rect().right();
                    });
            },
        );
        for _ in 0..2 {
            output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(w, h))),
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default()
                        .frame(egui::Frame::central_panel(&ctx.style()).inner_margin(18.0))
                        .show(ctx, |ui| {
                            d.import_form(ui);
                            right = ui.min_rect().right();
                        });
                },
            );
        }
        assert!(right <= w - 10.0, "form expanded: {right} > {w}");
        assert!(text_pos(&output, "Browse…").is_some());
        assert!(
            text_pos(
                &output,
                "Choose a torrent or paste a magnet link to preview its files."
            )
            .is_some()
        );
        if w == 760.0 {
            let bottom = output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.job.text == "Add and start" => {
                        Some(t.pos.y + t.galley.size().y)
                    }
                    _ => None,
                })
                .unwrap();
            assert!(
                bottom <= h - 18.0,
                "Default dialog footer was clipped at {bottom}"
            );
        }
        assert!(d.picker.is_none());
    }
    drop(d);
    join.join().unwrap();
}

#[test]
fn speed_chart_uses_mib_axes_a_sixty_second_window_and_breaks_missing_samples() {
    let (bridge, join) = worker::spawn(Box::new(Empty)).unwrap();
    let mut d = Desktop::new(bridge);
    d.language = Language::English;
    d.snapshot.stats_history = vec![
        StatsSample {
            elapsed_ms: 0,
            download_bps: Some(4 * 1048576),
            upload_bps: Some(0),
        },
        StatsSample {
            elapsed_ms: 30_000,
            download_bps: None,
            upload_bps: Some(0),
        },
        StatsSample {
            elapsed_ms: 60_000,
            download_bps: Some(8 * 1048576),
            upload_bps: Some(0),
        },
    ];
    let ctx = egui::Context::default();
    let output = ctx.run(input(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| d.statistics(ui));
    });
    for needle in [
        "Speed (MiB/s)",
        "Elapsed time",
        "-60s",
        "Now",
        "Download: 8.00 MiB/s",
    ] {
        assert!(text_pos(&output, needle).is_some(), "missing {needle}");
    }
    let cyan = Color32::from_rgb(6, 191, 218);
    assert!(
        !output
            .shapes
            .iter()
            .any(|s| matches!(&s.shape,egui::Shape::LineSegment{stroke,..} if stroke.color==cyan)),
        "missing samples must break the line"
    );
    let plot = Rect::from_min_max(Pos2::new(50.0, 50.0), Pos2::new(650.0, 250.0));
    assert_eq!(chart::sample_x(plot, 0, 60_000), plot.left());
    assert_eq!(chart::sample_x(plot, 60_000, 60_000), plot.right());
    drop(d);
    join.join().unwrap();
}

#[test]
fn clicking_real_map_markers_sets_the_opening_anchor_for_peer_and_client() {
    let (bridge, join) = worker::spawn(Box::new(Empty)).unwrap();
    let mut d = Desktop::new(bridge);
    let location = GeoEstimate::Country {
        code: "IT".into(),
        name: "Italy".into(),
        source: "fixture".into(),
        dataset_revision: "1".into(),
    };
    d.snapshot.client_geography = location.clone();
    d.snapshot.peers = vec![PeerRow {
        connection_id: 5,
        endpoint: "192.0.2.5:5000".into(),
        geography: location,
        ..Default::default()
    }];
    d.snapshot.settings.push(SettingView {
        key: "geo.map_style".into(),
        requested_value: "offline".into(),
        ..Default::default()
    });
    let ctx = egui::Context::default();
    for (alpha, client) in [(230, false), (235, true)] {
        let mut out = ctx.run(input(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| d.map(ui));
        });
        for _ in 0..2 {
            out = ctx.run(input(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| d.map(ui));
            });
        }
        let marker = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Circle(c) if c.radius == 11.0 && c.fill.a() == alpha => Some(c.center),
                _ => None,
            })
            .expect("painted map marker");
        for pressed in [true, false] {
            let mut raw = input();
            raw.events = vec![
                egui::Event::PointerMoved(marker),
                egui::Event::PointerButton {
                    pos: marker,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ];
            let _ = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| d.map(ui));
            });
        }
        assert_eq!(d.map_popup_pos, Some(marker));
        assert_eq!(d.map_client_selected, client);
        assert!(d.popup_reposition);
        assert!(d.popup_screen_position.is_some());
    }
    drop(d);
    join.join().unwrap();
}

#[test]
fn graph_hover_handles_sparse_samples_without_extending_history_before_the_first_sample() {
    let (bridge, join) = worker::spawn(Box::new(Empty)).unwrap();
    let mut d = Desktop::new(bridge);
    d.snapshot.stats_history = vec![
        StatsSample {
            elapsed_ms: 0,
            download_bps: Some(1048576),
            upload_bps: Some(0),
        },
        StatsSample {
            elapsed_ms: 20_000,
            download_bps: Some(2 * 1048576),
            upload_bps: Some(0),
        },
    ];
    let ctx = egui::Context::default();
    for _ in 0..2 {
        let _ = ctx.run(input(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| d.statistics(ui));
        });
    }
    let mut hover = input();
    hover
        .events
        .push(egui::Event::PointerMoved(Pos2::new(650.0, 120.0)));
    let output = ctx.run(hover, |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| d.statistics(ui));
    });
    assert!(text_pos(&output, "Download: 1.00 MiB/s").is_some());
    let mut before = input();
    before
        .events
        .push(egui::Event::PointerMoved(Pos2::new(300.0, 120.0)));
    let output = ctx.run(before, |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| d.statistics(ui));
    });
    assert!(text_pos(&output, "Download: 1.00 MiB/s").is_none());
    drop(d);
    join.join().unwrap();
}
