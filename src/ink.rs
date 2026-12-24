use super::*;
use egui::{Align2, FontId, Stroke, vec2};
pub const PAPER: C = C::from_rgb(241, 240, 233);
pub const INK: C = C::from_rgb(22, 23, 23);
pub const RED: C = C::from_rgb(194, 43, 29);
pub fn tool(ui: &mut egui::Ui, k: u8, on: bool, hint: &str) -> bool {
    let size = if k == 0 { 42. } else { 29. };
    let (r, res) = ui.allocate_exact_size(vec2(size, size), egui::Sense::click());
    let p = ui.painter();
    let c = r.center();
    let (bg, fg) = if k == 0 {
        (if on { RED } else { INK }, PAPER)
    } else if on || res.hovered() {
        (INK, PAPER)
    } else {
        (PAPER, INK)
    };
    p.rect_filled(r, 0., bg);
    let l = |x, y, u, v| {
        p.line_segment([c + vec2(x, y), c + vec2(u, v)], Stroke::new(1.7_f32, fg));
    };
    match k {
        0 => {
            let points = (0..35)
                .map(|i| {
                    let a = 0.48 + i as f32 * 5.32 / 34.;
                    c + vec2(a.sin() * 10., -a.cos() * 10. + 1.)
                })
                .collect();
            p.add(egui::Shape::line(points, Stroke::new(2.2_f32, fg)));
            l(0., -12., 0., 0.);
        }
        1 => {
            l(-7., 0., 7., 0.);
            l(0., -7., 0., 7.);
        }
        2 => {
            p.circle_stroke(c - vec2(2., 2.), 5.5, Stroke::new(1.6_f32, fg));
            l(2., 2., 8., 8.);
        }
        3 => {
            for (i, x) in [-3., 4., -1.].iter().enumerate() {
                let y = i as f32 * 6. - 6.;
                l(-8., y, 8., y);
                p.circle_filled(c + vec2(*x, y), 2.6, fg);
                p.circle_filled(c + vec2(*x, y), 1., bg);
            }
        }
        _ => {
            l(-6., -6., 6., 6.);
            l(-6., 6., 6., -6.);
        }
    }
    res.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(hint)
        .clicked()
}
pub fn title(ui: &mut egui::Ui, powered: bool, count: usize) {
    let (r, _) = ui.allocate_exact_size(vec2(151., 43.), egui::Sense::hover());
    let p = ui.painter();
    let o = r.left_top();
    p.text(
        o - vec2(0., 4.),
        Align2::LEFT_TOP,
        "LUMA",
        FontId::proportional(27.),
        INK,
    );
    p.text(
        o + vec2(82., 1.),
        Align2::LEFT_TOP,
        "// LAN",
        FontId::monospace(17.),
        INK,
    );
    let caption = if powered {
        format!("СЕТЕЙ ОНЛАЙН   {count:02}")
    } else {
        "ОТКЛЮЧЕНО".into()
    };
    p.text(
        o + vec2(1., 29.),
        Align2::LEFT_TOP,
        caption,
        FontId::monospace(11.),
        if powered { RED } else { DIM },
    );
}
