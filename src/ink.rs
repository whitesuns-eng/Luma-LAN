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
    if aero(ui){
        if k==0 || on || res.hovered(){
            let col=if k==0 && on {C::from_rgb(28,154,65)}else{C::from_rgb(0,116,178)};
            p.rect_filled(r,14.,col);
            p.rect_filled(r.shrink(2.).with_max_y(c.y),12.,C::from_white_alpha(86));
        }
    }else{p.rect_filled(r, 0., bg);}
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
    let (r, _) = ui.allocate_exact_size(vec2(if ui.available_width()<300.{131.}else{151.}, 43.), egui::Sense::hover());
    let p = ui.painter();
    let o = r.left_top();
    p.text(
        o - vec2(0., 4.),
        Align2::LEFT_TOP,
        "Pepsa",
        FontId::proportional(27.),
        INK,
    );
    p.text(
        o + vec2(86., 1.),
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
        if powered {if aero(ui){C::from_rgb(0,99,105)}else{RED}} else { DIM },
    );
}

pub fn aero(ui:&egui::Ui)->bool{ui.visuals().panel_fill==C::from_rgb(207,239,255)}
pub fn sky(ui:&mut egui::Ui){
    let v=ui.visuals_mut();
    v.panel_fill=C::from_rgb(207,239,255);
    v.override_text_color=Some(C::from_rgb(5,55,85));
    v.selection.bg_fill=C::from_rgb(125,215,244);
    v.window_fill=C::from_rgb(240,252,255);
    for w in [&mut v.widgets.inactive,&mut v.widgets.hovered,&mut v.widgets.active]{
        w.corner_radius=egui::CornerRadius::same(8);
        w.bg_stroke=Stroke::new(1.,C::from_rgb(77,161,201));
        w.weak_bg_fill=C::from_white_alpha(185);
    }
    v.widgets.hovered.weak_bg_fill=C::from_rgb(165,237,255);
    let r=ui.max_rect().expand(12.);
    let p=ui.painter();
    let mut m=egui::Mesh::default();
    for (y,c) in [(0.,C::from_rgb(109,202,248)),(0.19,C::from_rgb(233,252,255)),(0.72,C::from_rgb(122,217,244)),(1.,C::from_rgb(68,176,208))]{
        for x in [r.left(),r.right()]{m.colored_vertex(egui::pos2(x,r.top()+y*r.height()),c);}
    }
    for i in [0,2,4]{m.add_triangle(i,i+1,i+2);m.add_triangle(i+1,i+3,i+2);}
    p.add(egui::Shape::mesh(m));
    for (x,y,rad,c) in [(0.96,2.77,2.,C::from_rgb(180,225,66)),(0.12,2.9,2.1,C::from_rgb(99,191,54)),(0.9,3.04,2.16,C::from_rgb(69,168,67))]{
        let center=r.left_top()+vec2(x*r.width(),y*r.height());
        p.circle_filled(center,rad*r.height(),c);
        p.circle_stroke(center,rad*r.height(),Stroke::new(2.,C::from_white_alpha(145)));
    }
    for (x,y,s) in [(0.13,0.65,14.),(0.19,0.59,6.),(0.81,0.71,24.),(0.89,0.62,9.),(0.7,0.8,5.)]{
        let o=r.left_top()+vec2(x*r.width(),y*r.height());
        p.circle_filled(o,s,C::from_white_alpha(30));
        p.circle_stroke(o,s,Stroke::new(1.,C::from_white_alpha(190)));
        p.circle_filled(o-vec2(s*0.36,s*0.52),s*0.17,C::from_white_alpha(210));
    }
    p.rect_filled(egui::Rect::from_min_size(r.min+vec2(5.,5.),vec2(r.width()-10.,55.)),12.,C::from_white_alpha(150));
}
