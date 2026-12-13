use super::*;

const DOWN: Color32 = Color32::from_rgb(6, 191, 218);
const UP: Color32 = Color32::from_rgb(248, 182, 43);
const WINDOW_MS: u64 = 60_000;

pub(super) fn axis_step(maximum: f64) -> f64 {
    let target = maximum.max(0.001) / 4.0;
    let power = 10_f64.powf(target.log10().floor());
    [1.0, 2.0, 5.0, 10.0]
        .into_iter()
        .map(|n| n * power)
        .find(|n| *n >= target)
        .unwrap_or(power * 10.0)
}
pub(super) fn sample_x(plot: Rect, time: u64, end: u64) -> f32 {
    plot.right() - plot.width() * (end.saturating_sub(time) as f32 / WINDOW_MS as f32)
}

impl Desktop {
    pub(super) fn statistics(&mut self, ui: &mut egui::Ui) {
        let dark = ui.visuals().dark_mode;
        let text = if dark {
            Color32::from_gray(232)
        } else {
            Color32::from_rgb(39, 53, 68)
        };
        let muted = if dark {
            Color32::from_gray(174)
        } else {
            Color32::from_gray(95)
        };
        let grid = if dark {
            Color32::from_rgb(42, 65, 84)
        } else {
            Color32::from_rgb(208, 220, 231)
        };
        let width = ui.available_width().max(250.0);
        let height = (width * 0.27).clamp(265.0, 390.0);
        let (response, p) = ui.allocate_painter(Vec2::new(width, height), Sense::hover());
        let card = response.rect.shrink(1.0);
        p.rect_filled(
            card,
            4.0,
            if dark {
                Color32::from_rgb(12, 25, 36)
            } else {
                Color32::from_rgb(250, 252, 255)
            },
        );
        let small = width < 780.0;
        let header_h = if small { 65.0 } else { 44.0 };
        let header = Rect::from_min_size(card.min, Vec2::new(card.width(), header_h));
        vertical_gradient(
            &p,
            header,
            if dark {
                Color32::from_rgb(25, 41, 57)
            } else {
                Color32::from_rgb(232, 241, 248)
            },
            if dark {
                Color32::from_rgb(18, 31, 45)
            } else {
                Color32::from_rgb(240, 246, 251)
            },
        );
        p.text(
            card.min + Vec2::new(18.0, 22.0),
            egui::Align2::LEFT_CENTER,
            self.text("Statistiche della sessione", "Session statistics"),
            egui::FontId::proportional(18.0),
            text,
        );
        let end = self
            .snapshot
            .stats_history
            .iter()
            .map(|s| s.elapsed_ms)
            .max()
            .unwrap_or(0);
        let mut samples: Vec<_> = self
            .snapshot
            .stats_history
            .iter()
            .filter(|s| end.saturating_sub(s.elapsed_ms) <= WINDOW_MS)
            .collect();
        samples.sort_by_key(|s| s.elapsed_ms);
        let current = samples.last().copied();
        let values = [
            ("Download", DOWN, current.and_then(|s| s.download_bps)),
            ("Upload", UP, current.and_then(|s| s.upload_bps)),
        ];
        let legend_widths: Vec<_> = values
            .iter()
            .map(|(label, _, value)| {
                p.layout_no_wrap(
                    format!("{label}: {}", legend_rate(*value)),
                    egui::FontId::proportional(13.0),
                    text,
                )
                .size()
                .x + 25.0
            })
            .collect();
        let legend_width = legend_widths.iter().sum::<f32>() + 22.0;
        let mut x = if small {
            card.left() + 18.0
        } else {
            card.right() - legend_width - 18.0
        };
        let y = if small {
            card.top() + 49.0
        } else {
            card.top() + 22.0
        };
        for ((label, color, value), w) in values.into_iter().zip(legend_widths) {
            p.rect_filled(
                Rect::from_center_size(Pos2::new(x + 7.0, y), Vec2::splat(14.0)),
                2.0,
                color,
            );
            p.text(
                Pos2::new(x + 22.0, y),
                egui::Align2::LEFT_CENTER,
                format!("{label}: {}", legend_rate(value)),
                egui::FontId::proportional(13.0),
                text,
            );
            x += w + 22.0;
        }
        let plot = Rect::from_min_max(
            card.min + Vec2::new(82.0, header_h + 21.0),
            card.max - Vec2::new(19.0, 53.0),
        );
        let maximum = samples
            .iter()
            .flat_map(|s| [s.download_bps, s.upload_bps])
            .flatten()
            .max()
            .unwrap_or(0) as f64
            / 1048576.0;
        let maximum = if maximum == 0.0 { 1.0 } else { maximum };
        let step = axis_step(maximum);
        let top = (maximum.max(step) / step).ceil() * step;
        let decimals = if top < 0.005 {
            4
        } else if top < 0.05 {
            3
        } else if top < 1.0 {
            2
        } else {
            1
        };
        let ticks = (top / step).round() as usize;
        for i in 0..=ticks {
            let value = i as f64 * step;
            let y = plot.bottom() - plot.height() * (value / top) as f32;
            p.line_segment(
                [Pos2::new(plot.left(), y), Pos2::new(plot.right(), y)],
                Stroke::new(1.0_f32, grid),
            );
            p.line_segment(
                [Pos2::new(plot.left() - 4.0, y), Pos2::new(plot.left(), y)],
                Stroke::new(1.0_f32, muted),
            );
            p.text(
                Pos2::new(plot.left() - 10.0, y),
                egui::Align2::RIGHT_CENTER,
                format!("{value:.decimals$}"),
                egui::FontId::proportional(12.0),
                text,
            );
        }
        for age in (0..=60).step_by(if plot.width() < 650.0 { 10 } else { 5 }) {
            let x = plot.right() - plot.width() * age as f32 / 60.0;
            p.line_segment(
                [
                    Pos2::new(x, plot.bottom()),
                    Pos2::new(x, plot.bottom() + 4.0),
                ],
                Stroke::new(1.0_f32, muted),
            );
            p.text(
                Pos2::new(x, plot.bottom() + 15.0),
                egui::Align2::CENTER_CENTER,
                if age == 0 {
                    self.text("Adesso", "Now").into()
                } else {
                    format!("-{age}s")
                },
                egui::FontId::proportional(12.0),
                text,
            );
        }
        p.line_segment(
            [plot.left_top(), plot.left_bottom()],
            Stroke::new(1.0_f32, muted),
        );
        p.line_segment(
            [plot.left_bottom(), plot.right_bottom()],
            Stroke::new(1.0_f32, muted),
        );
        p.text(
            Pos2::new(plot.center().x, card.bottom() - 14.0),
            egui::Align2::CENTER_CENTER,
            self.text("Tempo trascorso", "Elapsed time"),
            egui::FontId::proportional(13.0),
            muted,
        );
        let galley = p.layout_no_wrap(
            self.text("Velocità (MiB/s)", "Speed (MiB/s)").into(),
            egui::FontId::proportional(12.0),
            muted,
        );
        let center = Pos2::new(card.left() + 18.0, plot.center().y);
        let mut label = egui::epaint::TextShape::new(
            Pos2::new(
                center.x - galley.size().y * 0.5,
                center.y + galley.size().x * 0.5,
            ),
            galley,
            muted,
        );
        label.angle = -std::f32::consts::FRAC_PI_2;
        p.add(label);
        let trace = p.with_clip_rect(plot);
        for (down, color) in [(true, DOWN), (false, UP)] {
            let mut last = None;
            for sample in &samples {
                let value = if down {
                    sample.download_bps
                } else {
                    sample.upload_bps
                };
                let Some(value) = value else {
                    last = None;
                    continue;
                };
                let point = Pos2::new(
                    sample_x(plot, sample.elapsed_ms, end),
                    plot.bottom() - plot.height() * (value as f64 / 1048576.0 / top) as f32,
                );
                if let Some(previous) = last {
                    trace.line_segment([previous, point], Stroke::new(1.7_f32, color));
                } else {
                    trace.circle_filled(point, 1.8, color);
                }
                last = Some(point);
            }
        }
        if samples.is_empty() {
            p.text(
                plot.center(),
                egui::Align2::CENTER_CENTER,
                self.text(
                    "In attesa di campioni misurati…",
                    "Waiting for measured samples…",
                ),
                egui::FontId::proportional(13.0),
                muted,
            );
        }
        if let Some(pointer) = response.hover_pos().filter(|p| plot.contains(*p)) {
            let age = ((plot.right() - pointer.x) / plot.width() * WINDOW_MS as f32).round() as u64;
            if let Some(sample) = samples
                .iter()
                .min_by_key(|s| end.saturating_sub(s.elapsed_ms).abs_diff(age))
            {
                let sample_age = end.saturating_sub(sample.elapsed_ms);
                // Do not assign the oldest available value to the empty part of the 60-second window.
                if age
                    <= samples
                        .first()
                        .map(|s| end.saturating_sub(s.elapsed_ms))
                        .unwrap_or(0)
                        .saturating_add(250)
                {
                    let x = sample_x(plot, sample.elapsed_ms, end);
                    p.line_segment(
                        [Pos2::new(x, plot.top()), Pos2::new(x, plot.bottom())],
                        Stroke::new(
                            1.0_f32,
                            if dark {
                                Color32::from_white_alpha(150)
                            } else {
                                Color32::from_black_alpha(120)
                            },
                        ),
                    );
                    let w = 260.0_f32.min(plot.width() - 8.0);
                    let r = Rect::from_min_size(
                        Pos2::new(
                            (x + 10.0).clamp(
                                plot.left() + 4.0,
                                (plot.right() - w - 4.0).max(plot.left() + 4.0),
                            ),
                            plot.top() + 8.0,
                        ),
                        Vec2::new(w, 49.0),
                    );
                    p.rect_filled(
                        r,
                        4.0,
                        if dark {
                            Color32::from_rgb(26, 41, 57)
                        } else {
                            Color32::WHITE
                        },
                    );
                    for (dy, name, color, value) in [
                        (13.0, "Download", DOWN, sample.download_bps),
                        (35.0, "Upload", UP, sample.upload_bps),
                    ] {
                        p.rect_filled(
                            Rect::from_center_size(
                                Pos2::new(r.left() + 11.0, r.top() + dy),
                                Vec2::splat(8.0),
                            ),
                            1.0,
                            color,
                        );
                        p.text(
                            Pos2::new(r.left() + 22.0, r.top() + dy),
                            egui::Align2::LEFT_CENTER,
                            format!("{name}: {}", rate(value)),
                            egui::FontId::proportional(12.0),
                            text,
                        );
                    }
                    response.on_hover_ui(|ui| {
                        ui.strong(format!("-{:.1} s", sample_age as f64 / 1000.0));
                        ui.label(format!("Download: {}", rate(sample.download_bps)));
                        ui.label(format!("Upload: {}", rate(sample.upload_bps)));
                    });
                }
            }
        }
        p.rect_stroke(
            card,
            4.0,
            Stroke::new(1.0_f32, grid),
            egui::StrokeKind::Inside,
        );
    }
}
fn legend_rate(value: Option<u64>) -> String {
    value
        .map(|v| format!("{:.2} MiB/s", v as f64 / 1048576.0))
        .unwrap_or("—".into())
}
fn vertical_gradient(p: &egui::Painter, r: Rect, top: Color32, bottom: Color32) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(r.left_top(), top);
    mesh.colored_vertex(r.right_top(), top);
    mesh.colored_vertex(r.right_bottom(), bottom);
    mesh.colored_vertex(r.left_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    p.add(egui::Shape::mesh(mesh));
}
