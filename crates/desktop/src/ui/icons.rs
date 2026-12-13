use super::*;

#[derive(Clone, Copy)]
pub(super) enum Icon {
    Add,
    Link,
    Start,
    Stop,
    Check,
    Refresh,
    Remove,
    Folder,
    Tag,
    Settings,
    User,
    Server,
    Down,
    Up,
    Info,
    File,
    Eye,
    EyeOff,
}

pub(super) const BLUE: Color32 = Color32::from_rgb(46, 143, 220);
pub(super) const GREEN: Color32 = Color32::from_rgb(43, 168, 70);
pub(super) const ORANGE: Color32 = Color32::from_rgb(232, 150, 35);
pub(super) const RED: Color32 = Color32::from_rgb(221, 65, 65);
pub(super) const PURPLE: Color32 = Color32::from_rgb(146, 104, 210);

pub(super) fn paint_icon(p: &egui::Painter, c: Pos2, icon: Icon, color: Color32, scale: f32) {
    let pnt = |x: f32, y: f32| c + Vec2::new(x, y) * scale;
    let st = Stroke::new(1.7 * scale, color);
    let line = |a: (f32, f32), b: (f32, f32)| {
        p.line_segment([pnt(a.0, a.1), pnt(b.0, b.1)], st);
        p.circle_filled(pnt(a.0, a.1), 0.85 * scale, color);
        p.circle_filled(pnt(b.0, b.1), 0.85 * scale, color);
    };
    match icon {
        Icon::Start => {
            p.add(egui::Shape::convex_polygon(
                vec![pnt(-4.0, -7.0), pnt(7.0, 0.0), pnt(-4.0, 7.0)],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Stop => {
            p.rect_filled(
                Rect::from_min_max(pnt(-6.0, -6.0), pnt(6.0, 6.0)),
                2.5,
                color,
            );
        }
        Icon::Add => {
            p.circle_stroke(c, 7.0 * scale, st);
            line((-4.0, 0.0), (4.0, 0.0));
            line((0.0, -4.0), (0.0, 4.0));
        }
        Icon::Link => {
            for dx in [-3.0, 3.0] {
                p.rect_stroke(
                    Rect::from_center_size(pnt(dx, 0.0), Vec2::new(9.0, 7.0) * scale),
                    3.0,
                    st,
                    egui::StrokeKind::Inside,
                );
            }
        }
        Icon::Check => {
            line((-6.0, 0.0), (-1.0, 5.0));
            line((-1.0, 5.0), (7.0, -5.0));
        }
        Icon::Down | Icon::Up => {
            let d = if matches!(icon, Icon::Down) {
                1.0
            } else {
                -1.0
            };
            line((0.0, -6.0 * d), (0.0, 6.0 * d));
            line((-5.0, 1.0 * d), (0.0, 6.0 * d));
            line((5.0, 1.0 * d), (0.0, 6.0 * d));
        }
        Icon::Remove => {
            p.rect_stroke(
                Rect::from_min_max(pnt(-5.0, -4.0), pnt(5.0, 7.0)),
                1.0,
                st,
                egui::StrokeKind::Inside,
            );
            line((-7.0, -6.0), (7.0, -6.0));
            line((-2.0, -8.0), (2.0, -8.0));
            line((-2.0, -2.0), (-2.0, 4.0));
            line((2.0, -2.0), (2.0, 4.0));
        }
        Icon::Refresh => {
            p.circle_stroke(c, 6.0 * scale, st);
            p.add(egui::Shape::convex_polygon(
                vec![pnt(2.0, -8.0), pnt(8.0, -7.0), pnt(5.0, -2.0)],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Folder => {
            p.rect_filled(
                Rect::from_min_max(pnt(-8.0, -4.0), pnt(8.0, 6.0)),
                2.5,
                color,
            );
            p.rect_filled(
                Rect::from_min_max(pnt(-8.0, -7.0), pnt(-1.0, -3.0)),
                2.5,
                color,
            );
        }
        Icon::Tag => {
            p.add(egui::Shape::convex_polygon(
                vec![
                    pnt(-7.0, -5.0),
                    pnt(1.0, -5.0),
                    pnt(7.0, 1.0),
                    pnt(0.0, 7.0),
                    pnt(-7.0, 0.0),
                ],
                color,
                Stroke::NONE,
            ));
            p.circle_filled(pnt(-3.0, -1.0), 1.5 * scale, Color32::WHITE);
        }
        Icon::User => {
            p.circle_filled(pnt(0.0, -4.0), 3.3 * scale, color);
            p.add(egui::Shape::convex_polygon(
                vec![
                    pnt(-7.0, 7.0),
                    pnt(-6.0, 2.0),
                    pnt(-3.0, 0.0),
                    pnt(3.0, 0.0),
                    pnt(6.0, 2.0),
                    pnt(7.0, 7.0),
                ],
                color,
                Stroke::NONE,
            ));
        }
        Icon::Server => {
            for y in [-5.0, 1.0] {
                p.rect_filled(
                    Rect::from_min_max(pnt(-7.0, y), pnt(7.0, y + 5.0)),
                    1.0,
                    color,
                );
                p.circle_filled(pnt(-4.0, y + 2.5), scale, Color32::WHITE);
                line((1.0, y + 2.5), (5.0, y + 2.5));
            }
        }
        Icon::Settings => {
            p.circle_stroke(c, 5.0 * scale, Stroke::new(2.6 * scale, color));
            for i in 0..8 {
                let a = i as f32 * std::f32::consts::TAU / 8.0;
                let v = Vec2::new(a.cos(), a.sin()) * scale;
                p.line_segment([c + v * 5.0, c + v * 7.0], Stroke::new(2.8 * scale, color));
                p.circle_filled(c + v * 7.0, 1.4 * scale, color);
            }
        }
        Icon::Eye | Icon::EyeOff => {
            let mut outline = Vec::new();
            for i in 0..=16 {
                let x = -8.0 + i as f32;
                outline.push(pnt(
                    x,
                    -5.0 * (std::f32::consts::PI * i as f32 / 16.0).sin(),
                ));
            }
            for i in (0..=16).rev() {
                let x = -8.0 + i as f32;
                outline.push(pnt(x, 5.0 * (std::f32::consts::PI * i as f32 / 16.0).sin()));
            }
            p.add(egui::Shape::closed_line(outline, st));
            p.circle_stroke(c, 2.4 * scale, st);
            if matches!(icon, Icon::EyeOff) {
                line((-7.0, -7.0), (7.0, 7.0));
            }
        }
        Icon::File => {
            p.rect_stroke(
                Rect::from_min_max(pnt(-5.0, -7.0), pnt(5.0, 7.0)),
                2.0,
                st,
                egui::StrokeKind::Inside,
            );
            line((-2.0, -2.0), (2.0, -2.0));
            line((-2.0, 2.0), (2.0, 2.0));
        }
        Icon::Info => {
            p.circle_filled(c, 7.0 * scale, color);
            p.text(
                c,
                egui::Align2::CENTER_CENTER,
                "i",
                egui::FontId::proportional(12.0 * scale),
                Color32::WHITE,
            );
        }
    }
}

pub(super) fn icon(ui: &mut egui::Ui, kind: Icon, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
    paint_icon(ui.painter(), rect.center(), kind, color, 0.9);
}

pub(super) fn disclosure(ui: &mut egui::Ui, open: bool, label: &str) -> egui::Response {
    let (r, response) = ui.allocate_exact_size(Vec2::new(20.0, 22.0), Sense::click());
    let c = r.center();
    let color = ui.visuals().text_color();
    let points = if open {
        vec![
            c + Vec2::new(-4.0, -2.0),
            c + Vec2::new(0.0, 2.0),
            c + Vec2::new(4.0, -2.0),
        ]
    } else {
        vec![
            c + Vec2::new(-2.0, -4.0),
            c + Vec2::new(2.0, 0.0),
            c + Vec2::new(-2.0, 4.0),
        ]
    };
    if response.hovered() {
        ui.painter()
            .rect_filled(r, 4.0, ui.visuals().widgets.hovered.bg_fill);
    }
    ui.painter()
        .add(egui::Shape::line(points, Stroke::new(1.6_f32, color)));
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), label)
    });
    response
}

pub(super) fn column_header(
    ui: &mut egui::Ui,
    width: f32,
    text: &str,
    sort: Option<bool>,
) -> egui::Response {
    let response = ui.add_sized(
        [width, 24.0],
        egui::Button::new(text).truncate().corner_radius(0.0),
    );
    if let Some(ascending) = sort {
        let c = Pos2::new(response.rect.right() - 8.0, response.rect.center().y);
        let direction = if ascending { -1.0 } else { 1.0 };
        ui.painter().add(egui::Shape::convex_polygon(
            vec![
                c + Vec2::new(-3.0, -2.0 * direction),
                c + Vec2::new(3.0, -2.0 * direction),
                c + Vec2::new(0.0, 3.0 * direction),
            ],
            ui.visuals().text_color(),
            Stroke::NONE,
        ));
    }
    response
}

pub(super) fn icon_button(
    ui: &mut egui::Ui,
    kind: Icon,
    color: Color32,
    tip: &str,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(29.0), Sense::click());
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), tip));
    if response.hovered() {
        ui.painter()
            .rect_filled(rect.shrink(1.0), 2.0, ui.visuals().widgets.hovered.bg_fill);
    }
    paint_icon(
        ui.painter(),
        rect.center(),
        kind,
        if ui.is_enabled() {
            color
        } else {
            ui.visuals().weak_text_color()
        },
        1.0,
    );
    response.on_hover_text(tip)
}

pub(super) fn menu_action(ui: &mut egui::Ui, kind: Icon, color: Color32, text: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(250.0, 26.0), Sense::click());
    if response.hovered() {
        ui.painter()
            .rect_filled(rect, 4.0, ui.visuals().widgets.hovered.bg_fill);
    }
    paint_icon(
        ui.painter(),
        Pos2::new(rect.left() + 14.0, rect.center().y),
        kind,
        color,
        0.9,
    );
    ui.painter().text(
        Pos2::new(rect.left() + 33.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        text,
        egui::FontId::proportional(13.0),
        ui.visuals().text_color(),
    );
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), text));
    response.clicked()
}

pub(super) fn classic_progress(
    ui: &mut egui::Ui,
    fraction: Option<f32>,
    width: f32,
    color: Color32,
) {
    let (r, _) = ui.allocate_exact_size(Vec2::new(width.max(20.0), 18.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(
        r,
        0.0,
        if ui.visuals().dark_mode {
            Color32::from_rgb(44, 49, 58)
        } else {
            Color32::from_rgb(230, 232, 235)
        },
    );
    if let Some(value) = fraction {
        let filled = Rect::from_min_max(
            r.min,
            Pos2::new(r.left() + r.width() * value.clamp(0.0, 1.0), r.bottom()),
        );
        p.rect_filled(filled, 0.0, color);
        p.rect_filled(
            Rect::from_min_max(filled.min, Pos2::new(filled.right(), filled.center().y)),
            0.0,
            Color32::from_white_alpha(25),
        );
    }
    p.rect_stroke(
        r,
        0.0,
        Stroke::new(1.0_f32, ui.visuals().widgets.noninteractive.bg_stroke.color),
        egui::StrokeKind::Inside,
    );
    let text = fraction
        .map(|v| format!("{:.1}%", v * 100.0))
        .unwrap_or_else(|| "—".into());
    let text_rect = |clip: Rect, color: Color32| {
        p.with_clip_rect(clip.intersect(p.clip_rect())).text(
            r.center(),
            egui::Align2::CENTER_CENTER,
            &text,
            egui::FontId::proportional(12.0),
            color,
        );
    };
    text_rect(r, ui.visuals().text_color());
    if let Some(value) = fraction {
        text_rect(
            Rect::from_min_max(
                r.min,
                Pos2::new(r.left() + r.width() * value.clamp(0.0, 1.0), r.bottom()),
            ),
            Color32::WHITE,
        );
    }
}

/// Icon and text share one hit target and one vertical center, with a 5pt gap.
pub(super) fn icon_selectable(
    ui: &mut egui::Ui,
    selected: bool,
    kind: Icon,
    color: Color32,
    text: &str,
) -> egui::Response {
    let font = egui::FontId::proportional(13.0);
    let galley = ui
        .painter()
        .layout_no_wrap(text.into(), font, ui.visuals().text_color());
    let (r, response) =
        ui.allocate_exact_size(Vec2::new(30.0 + galley.size().x, 28.0), Sense::click());
    if selected || response.hovered() {
        ui.painter().rect_filled(
            r,
            3.0,
            if selected {
                ui.visuals().selection.bg_fill
            } else {
                ui.visuals().widgets.hovered.bg_fill
            },
        );
    }
    paint_icon(
        ui.painter(),
        Pos2::new(r.left() + 11.0, r.center().y),
        kind,
        color,
        0.85,
    );
    ui.painter().galley(
        Pos2::new(r.left() + 25.0, r.center().y - galley.size().y * 0.5),
        galley,
        ui.visuals().text_color(),
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::WidgetType::SelectableLabel, ui.is_enabled(), text)
    });
    response
}

pub(super) fn ip_visibility(
    ui: &mut egui::Ui,
    address: &str,
    hidden: bool,
    tip: &str,
) -> egui::Response {
    let value = format!(
        "IP: {}",
        if hidden {
            "•••••••••••••••"
        } else {
            address
        }
    );
    let font = egui::FontId::monospace(13.0);
    let galley = ui
        .painter()
        .layout_no_wrap(value, font, ui.visuals().text_color());
    let (r, _) = ui.allocate_exact_size(Vec2::new(galley.size().x + 36.0, 29.0), Sense::hover());
    ui.painter().galley(
        Pos2::new(r.left(), r.center().y - galley.size().y * 0.5),
        galley,
        ui.visuals().text_color(),
    );
    let eye = Rect::from_min_max(Pos2::new(r.right() - 29.0, r.top()), r.max);
    let response = ui.interact(eye, ui.id().with("ip_eye"), Sense::click());
    paint_icon(
        ui.painter(),
        eye.center(),
        if hidden { Icon::EyeOff } else { Icon::Eye },
        BLUE,
        1.0,
    );
    response
        .widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), tip));
    response.on_hover_text(tip)
}
