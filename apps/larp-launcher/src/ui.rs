//! Look and feel: an 80s neon dusk. Palette, fonts, egui style, the sunset-and-palms hero
//! (all drawn here in code), and the launcher's own widgets (switch, segmented control,
//! gradient Play button, chips, glowing cards).

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Mesh, Pos2, Rect, Response,
    Sense, Shadow, Stroke, StrokeKind, TextStyle, Ui, Vec2, pos2, vec2,
};

// Night sky and plum surfaces.
pub const BG: Color32 = Color32::from_rgb(0x12, 0x0A, 0x1F);
pub const BG_LOW: Color32 = Color32::from_rgb(0x0C, 0x07, 0x16);
pub const SIDEBAR: Color32 = Color32::from_rgb(0x16, 0x0B, 0x25);
pub const SURFACE: Color32 = Color32::from_rgba_premultiplied(0x26, 0x11, 0x3A, 0xE0);
pub const SURFACE_HI: Color32 = Color32::from_rgb(0x2E, 0x15, 0x46);
pub const CONTROL: Color32 = Color32::from_rgb(0x2B, 0x16, 0x42);
pub const CONTROL_HI: Color32 = Color32::from_rgb(0x3A, 0x1E, 0x58);
pub const BORDER: Color32 = Color32::from_rgb(0x44, 0x24, 0x63);
// Text.
pub const TEXT: Color32 = Color32::from_rgb(0xF7, 0xEC, 0xF8);
pub const DIM: Color32 = Color32::from_rgb(0xBC, 0xA2, 0xCC);
pub const FAINT: Color32 = Color32::from_rgb(0x82, 0x68, 0x97);
// Neon.
pub const ACCENT: Color32 = Color32::from_rgb(0xFF, 0x3D, 0x9A); // hot pink
pub const ACCENT_2: Color32 = Color32::from_rgb(0xFF, 0x9A, 0x55); // sunset orange
pub const CYAN: Color32 = Color32::from_rgb(0x2E, 0xE6, 0xF0); // "on"
pub const CYAN_2: Color32 = Color32::from_rgb(0x4D, 0x8D, 0xFF);
pub const OK: Color32 = Color32::from_rgb(0x4B, 0xF0, 0xC0);
pub const WARN: Color32 = Color32::from_rgb(0xFF, 0xC8, 0x5A);
pub const ERR: Color32 = Color32::from_rgb(0xFF, 0x6B, 0x7F);
// The sky.
pub const SKY_TOP: Color32 = Color32::from_rgb(0x3B, 0x1D, 0x6E);
pub const SKY_MID: Color32 = Color32::from_rgb(0xD9, 0x4F, 0x9B);
pub const SKY_LOW: Color32 = Color32::from_rgb(0xF6, 0xA2, 0x6B);

pub const R_CARD: u8 = 16;
pub const R_CTRL: u8 = 10;

pub fn display() -> FontFamily {
    FontFamily::Name("display".into())
}
pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}
pub fn semibold() -> FontFamily {
    FontFamily::Name("semibold".into())
}

/// Fonts (all embedded):
/// - Inter 4.1 (rsms/inter, SIL OFL 1.1, `assets/fonts/Inter-LICENSE.txt`; no Reserved Font
///   Name). Body text. Subset with fontTools to drop its private-use glyphs (U+E000-U+F8FF),
///   which would otherwise shadow the icon font's codepoints.
/// - Righteous (Astigmatic, SIL OFL 1.1, `assets/fonts/Righteous-OFL.txt`). Display headings.
/// - Phosphor icons via `egui-phosphor` (MIT).
pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let ins = |fonts: &mut FontDefinitions, name: &str, bytes: &'static [u8]| {
        fonts.font_data.insert(name.into(), FontData::from_static(bytes).into());
    };
    ins(&mut fonts, "inter", include_bytes!("../assets/fonts/Inter-Regular.ttf"));
    ins(&mut fonts, "inter-semibold", include_bytes!("../assets/fonts/Inter-SemiBold.ttf"));
    ins(&mut fonts, "inter-bold", include_bytes!("../assets/fonts/Inter-Bold.ttf"));
    ins(&mut fonts, "righteous", include_bytes!("../assets/fonts/Righteous-Regular.ttf"));
    fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "inter".into());
    // Icons resolve from the proportional family too, so labels can mix them in.
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    let fallback: Vec<String> = fonts.families[&FontFamily::Proportional].iter().skip(1).cloned().collect();
    for (family, first) in [(bold(), "inter-bold"), (semibold(), "inter-semibold"), (display(), "righteous")] {
        let mut list = vec![first.to_string()];
        if family == display() {
            list.push("inter-bold".into());
        }
        list.extend(fallback.iter().cloned());
        fonts.families.insert(family, list);
    }
    ctx.set_fonts(fonts);

    ctx.all_styles_mut(|style| {
        use TextStyle::*;
        style.text_styles = [
            (Small, FontId::new(11.5, FontFamily::Proportional)),
            (Body, FontId::new(13.5, FontFamily::Proportional)),
            (Button, FontId::new(13.5, FontFamily::Proportional)),
            (Heading, FontId::new(24.0, display())),
            (Monospace, FontId::new(12.5, FontFamily::Monospace)),
        ]
        .into();
        let s = &mut style.spacing;
        s.item_spacing = vec2(10.0, 8.0);
        s.button_padding = vec2(12.0, 6.0);
        s.interact_size = vec2(40.0, 30.0);
        s.slider_width = 200.0;
        s.slider_rail_height = 6.0;
        s.combo_width = 190.0;
        s.tooltip_width = 380.0;
        s.combo_height = 320.0;

        let v = &mut style.visuals;
        v.dark_mode = true;
        v.override_text_color = None;
        v.panel_fill = BG;
        v.window_fill = SURFACE_HI;
        v.window_stroke = Stroke::new(1.0, lerp_color(BORDER, ACCENT, 0.35));
        v.window_corner_radius = CornerRadius::same(12);
        v.menu_corner_radius = CornerRadius::same(12);
        v.window_shadow = Shadow { offset: [0, 10], blur: 30, spread: 0, color: Color32::from_rgba_unmultiplied(0xFF, 0x3D, 0x9A, 40) };
        v.popup_shadow = Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_rgba_unmultiplied(0, 0, 0, 150) };
        v.extreme_bg_color = Color32::from_rgb(0x10, 0x08, 0x1C);
        v.faint_bg_color = SURFACE_HI;
        v.hyperlink_color = CYAN;
        v.selection.bg_fill = ACCENT;
        v.selection.stroke = Stroke::new(1.5, Color32::WHITE);
        v.slider_trailing_fill = true;
        v.handle_shape = egui::style::HandleShape::Circle;
        v.warn_fg_color = WARN;
        v.error_fg_color = ERR;
        let w = &mut v.widgets;
        for (wv, fill, stroke, fg) in [
            (&mut w.noninteractive, SURFACE_HI, BORDER, DIM),
            (&mut w.inactive, CONTROL, BORDER, TEXT),
            (&mut w.hovered, CONTROL_HI, lerp_color(BORDER, ACCENT, 0.5), TEXT),
            (&mut w.active, CONTROL_HI, ACCENT, Color32::WHITE),
            (&mut w.open, CONTROL_HI, ACCENT, TEXT),
        ] {
            wv.bg_fill = fill;
            wv.weak_bg_fill = fill;
            wv.bg_stroke = Stroke::new(1.0, stroke);
            wv.fg_stroke = Stroke::new(1.5, fg);
            wv.corner_radius = CornerRadius::same(R_CTRL);
            wv.expansion = 0.0;
        }
    });
}

pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgba_premultiplied(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()), l(a.a(), b.a()))
}

/// The colour at `t` of a gradient given as (position, colour) stops.
pub fn stops(list: &[(f32, Color32)], t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    for w in list.windows(2) {
        let ((a, ca), (b, cb)) = (w[0], w[1]);
        if t <= b {
            return lerp_color(ca, cb, (t - a) / (b - a).max(1e-6));
        }
    }
    list.last().map(|s| s.1).unwrap_or(Color32::TRANSPARENT)
}

fn rounded_outline(rect: Rect, r: f32) -> Vec<Pos2> {
    let r = r.min(rect.width() / 2.0).min(rect.height() / 2.0);
    let mut pts = Vec::with_capacity(4 * 9);
    let corners = [
        (pos2(rect.right() - r, rect.top() + r), -90.0f32),
        (pos2(rect.right() - r, rect.bottom() - r), 0.0),
        (pos2(rect.left() + r, rect.bottom() - r), 90.0),
        (pos2(rect.left() + r, rect.top() + r), 180.0),
    ];
    for (c, start) in corners {
        for i in 0..=8 {
            let a = (start + 90.0 * i as f32 / 8.0).to_radians();
            pts.push(c + vec2(a.cos(), a.sin()) * r);
        }
    }
    pts
}

fn fill_rounded(painter: &egui::Painter, rect: Rect, r: f32, color: impl Fn(Pos2) -> Color32) {
    let pts = rounded_outline(rect, r);
    let mut mesh = Mesh::default();
    mesh.colored_vertex(rect.center(), color(rect.center()));
    for &p in &pts {
        mesh.colored_vertex(p, color(p));
    }
    let n = pts.len() as u32;
    for i in 0..n {
        mesh.add_triangle(0, 1 + i, 1 + (i + 1) % n);
    }
    painter.add(mesh);
    let mut edge = pts.clone();
    edge.push(pts[0]);
    painter.add(egui::Shape::line(edge, Stroke::new(1.0, color(rect.center()).gamma_multiply(0.5))));
}

/// A rounded rectangle filled with a left-to-right gradient.
pub fn gradient_rect(painter: &egui::Painter, rect: Rect, r: f32, from: Color32, to: Color32) {
    fill_rounded(painter, rect, r, |p| lerp_color(from, to, (p.x - rect.left()) / rect.width().max(1.0)));
}

/// A rounded rectangle filled with a top-to-bottom gradient of several stops.
pub fn gradient_rect_v(painter: &egui::Painter, rect: Rect, r: f32, list: &[(f32, Color32)]) {
    fill_rounded(painter, rect, r, |p| stops(list, (p.y - rect.top()) / rect.height().max(1.0)));
}

/// A soft glow: stacked translucent circles.
pub fn glow(painter: &egui::Painter, center: Pos2, radius: f32, color: Color32, strength: f32) {
    let steps = 18;
    for i in 0..steps {
        let t = i as f32 / steps as f32;
        let r = radius * (1.0 - t * 0.92);
        painter.circle_filled(center, r, color.gamma_multiply(strength * 0.05));
    }
}

/// The page behind the cards: night sky that deepens downwards.
pub fn page_background(painter: &egui::Painter, rect: Rect) {
    let mut mesh = Mesh::default();
    mesh.colored_vertex(rect.left_top(), BG);
    mesh.colored_vertex(rect.right_top(), BG);
    mesh.colored_vertex(rect.right_bottom(), BG_LOW);
    mesh.colored_vertex(rect.left_bottom(), BG_LOW);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(0, 2, 3);
    painter.add(mesh);
}

// ----------------------------------------------------------------------------- palms

fn bezier(p0: Pos2, p1: Pos2, p2: Pos2, t: f32) -> Pos2 {
    let u = 1.0 - t;
    pos2(u * u * p0.x + 2.0 * u * t * p1.x + t * t * p2.x, u * u * p0.y + 2.0 * u * t * p1.y + t * t * p2.y)
}

/// A filled strip along a quadratic curve, `width(t)` wide at each point.
fn strip(painter: &egui::Painter, p0: Pos2, p1: Pos2, p2: Pos2, color: Color32, steps: usize, width: impl Fn(f32) -> f32) {
    let mut mesh = Mesh::default();
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let p = bezier(p0, p1, p2, t);
        let q = bezier(p0, p1, p2, (t + 0.01).min(1.0));
        let q0 = bezier(p0, p1, p2, (t - 0.01).max(0.0));
        let dir = (q - q0).normalized();
        let n = vec2(-dir.y, dir.x) * (width(t) / 2.0);
        mesh.colored_vertex(p + n, color);
        mesh.colored_vertex(p - n, color);
        if i > 0 {
            let k = (i as u32) * 2;
            mesh.add_triangle(k - 2, k - 1, k);
            mesh.add_triangle(k - 1, k + 1, k);
        }
    }
    painter.add(mesh);
}

/// A palm-tree silhouette: a curved tapered trunk with rings, a crown of drooping
/// tapered fronds with notched leaflets, and a few coconuts. `h` is the trunk height,
/// `lean` how far the crown sits sideways (signed), `sway` a small wind offset.
pub fn palm(painter: &egui::Painter, base: Pos2, h: f32, lean: f32, sway: f32, color: Color32) {
    let top = base + vec2(lean, -h);
    let ctrl = base + vec2(lean * 0.15, -h * 0.55);
    let w0 = h * 0.075;
    strip(painter, base, ctrl, top, color, 24, |t| w0 * (1.0 - 0.55 * t));
    // Trunk rings: thin bands a shade darker.
    let ring = lerp_color(color, Color32::BLACK, 0.25);
    for i in 1..14 {
        let t = i as f32 / 14.0;
        let p = bezier(base, ctrl, top, t);
        let q = bezier(base, ctrl, top, t + 0.01);
        let dir = (q - p).normalized();
        let n = vec2(-dir.y, dir.x) * (w0 * (1.0 - 0.55 * t) / 2.0);
        painter.line_segment([p + n + dir * 1.5, p - n - dir * 1.5], Stroke::new(1.2, ring));
    }
    // Fronds: (angle in degrees from straight up, length, droop).
    let fronds: [(f32, f32, f32); 9] = [
        (-100.0, 1.00, 0.55),
        (-70.0, 0.95, 0.45),
        (-40.0, 0.80, 0.30),
        (-12.0, 0.62, 0.18),
        (14.0, 0.66, 0.20),
        (42.0, 0.82, 0.32),
        (72.0, 0.96, 0.46),
        (102.0, 1.00, 0.56),
        (180.0, 0.40, 0.10),
    ];
    let len0 = h * 0.62;
    for (k, (deg, len, droop)) in fronds.iter().enumerate() {
        let wobble = sway * (1.0 + 0.3 * (k as f32 * 1.7).sin());
        let a = (deg + wobble).to_radians();
        let dir = vec2(a.sin(), -a.cos());
        let l = len0 * len;
        let tip = top + dir * l + vec2(0.0, l * droop);
        let mid = top + dir * (l * 0.55) - vec2(0.0, l * 0.12);
        let wmax = h * 0.085 * len;
        // Leaf blade: widest at a third, tapering to a point.
        strip(painter, top, mid, tip, color, 22, |t| wmax * (t * 3.0).min(1.0) * (1.0 - t).powf(0.8));
        // Notched leaflets along the blade.
        for j in 2..10 {
            let t = j as f32 / 10.0;
            let p = bezier(top, mid, tip, t);
            let q = bezier(top, mid, tip, t + 0.02);
            let d = (q - p).normalized();
            let n = vec2(-d.y, d.x);
            let w = wmax * (t * 3.0).min(1.0) * (1.0 - t).powf(0.8) * 0.5;
            let ll = wmax * 0.9 * (1.0 - t * 0.6);
            for side in [-1.0f32, 1.0] {
                let start = p + n * side * w;
                let end = start + (n * side * 0.8 + d * 0.9 + vec2(0.0, 0.5)).normalized() * ll;
                painter.line_segment([start, end], Stroke::new(1.6, color));
            }
        }
    }
    for (dx, dy) in [(-4.0, 6.0), (4.0, 7.0), (0.0, 10.0)] {
        painter.circle_filled(top + vec2(dx, dy) * (h / 160.0), h * 0.028, color);
    }
}

/// The hero: a dusk sky from violet through magenta to peach, a striped sun sinking at
/// the horizon, a neon grid on the plum ground, and palm silhouettes at both sides.
/// Everything is drawn here; no images.
pub fn hero_background(painter: &egui::Painter, rect: Rect, t: f64) {
    let horizon = rect.top() + rect.height() * 0.80;
    let sky = Rect::from_min_max(rect.min, pos2(rect.right(), horizon));
    let sky_stops = [(0.0, SKY_TOP), (0.55, SKY_MID), (1.0, SKY_LOW)];
    let mut mesh = Mesh::default();
    let rows = 8;
    for i in 0..=rows {
        let f = i as f32 / rows as f32;
        let y = egui::lerp(sky.top()..=sky.bottom(), f);
        let c = stops(&sky_stops, f);
        mesh.colored_vertex(pos2(sky.left(), y), c);
        mesh.colored_vertex(pos2(sky.right(), y), c);
        if i > 0 {
            let k = i as u32 * 2;
            mesh.add_triangle(k - 2, k - 1, k);
            mesh.add_triangle(k - 1, k + 1, k);
        }
    }
    painter.add(mesh);

    // A few stars high up.
    for i in 0..40 {
        let fx = ((i as f32 * 0.6180339).fract() * 997.0).fract();
        let fy = ((i as f32 * 0.4142135).fract() * 613.0).fract() * 0.35;
        let tw = 0.5 + 0.5 * ((t as f32 * 1.3 + i as f32).sin());
        painter.circle_filled(pos2(rect.left() + fx * rect.width(), rect.top() + fy * rect.height()), 0.9, Color32::from_white_alpha((40.0 + 60.0 * tw) as u8));
    }

    // The sun: a disc with a vertical gradient and widening gaps towards the horizon.
    let sun_c = pos2(rect.left() + rect.width() * 0.60, horizon - 6.0);
    let sun_r = (rect.height() * 0.62).min(150.0);
    glow(painter, sun_c, sun_r * 2.0, Color32::from_rgb(0xFF, 0x7A, 0x9C), 0.55);
    let sun_top = Color32::from_rgb(0xFF, 0xE0, 0x7A);
    let sun_low = Color32::from_rgb(0xFF, 0x4F, 0x8B);
    let bands = 40;
    let mut sun = Mesh::default();
    for i in 0..bands {
        let f0 = i as f32 / bands as f32;
        let f1 = (i + 1) as f32 / bands as f32;
        let y0 = sun_c.y - sun_r + 2.0 * sun_r * f0 * 0.5;
        let y1 = sun_c.y - sun_r + 2.0 * sun_r * f1 * 0.5;
        // Stripes cut out of the lower half.
        let lower = (y0 - (sun_c.y - sun_r * 0.45)) / (sun_r * 0.45);
        if lower > 0.0 {
            let period = 1.0 / 7.0;
            let phase = (lower / period).fract();
            if phase < 0.18 + 0.42 * lower {
                continue;
            }
        }
        let half = |y: f32| (sun_r * sun_r - (y - sun_c.y).powi(2)).max(0.0).sqrt();
        let (h0, h1) = (half(y0), half(y1));
        let (c0, c1) = (lerp_color(sun_top, sun_low, f0), lerp_color(sun_top, sun_low, f1));
        let base = sun.vertices.len() as u32;
        sun.colored_vertex(pos2(sun_c.x - h0, y0), c0);
        sun.colored_vertex(pos2(sun_c.x + h0, y0), c0);
        sun.colored_vertex(pos2(sun_c.x + h1, y1), c1);
        sun.colored_vertex(pos2(sun_c.x - h1, y1), c1);
        sun.add_triangle(base, base + 1, base + 2);
        sun.add_triangle(base, base + 2, base + 3);
    }
    painter.add(sun);

    // Ground: plum, with a neon perspective grid.
    let ground = Rect::from_min_max(pos2(rect.left(), horizon), rect.max);
    let mut g = Mesh::default();
    let g_top = Color32::from_rgb(0x2A, 0x0E, 0x3C);
    g.colored_vertex(ground.left_top(), g_top);
    g.colored_vertex(ground.right_top(), g_top);
    g.colored_vertex(ground.right_bottom(), BG);
    g.colored_vertex(ground.left_bottom(), BG);
    g.add_triangle(0, 1, 2);
    g.add_triangle(0, 2, 3);
    painter.add(g);
    let neon = Color32::from_rgba_unmultiplied(0xFF, 0x4F, 0xB0, 90);
    painter.line_segment([pos2(rect.left(), horizon), pos2(rect.right(), horizon)], Stroke::new(1.5, Color32::from_rgba_unmultiplied(0xFF, 0xB0, 0x80, 200)));
    let vanish = pos2(sun_c.x, horizon);
    for i in -24..=24 {
        let x = vanish.x + i as f32 * 70.0;
        painter.line_segment([vanish + vec2(i as f32 * 6.0, 0.0), pos2(x, rect.bottom())], Stroke::new(1.0, neon));
    }
    let scroll = ((t * 0.35).fract()) as f32;
    for i in 0..6 {
        let f = ((i as f32 + scroll) / 6.0).powf(2.0);
        let y = horizon + f * (rect.bottom() - horizon);
        painter.line_segment([pos2(rect.left(), y), pos2(rect.right(), y)], Stroke::new(1.0, neon.gamma_multiply(0.4 + f)));
    }

    // Palms: far ones paler and thinner, near ones dark plum.
    let sway = ((t * 0.8).sin() as f32) * 2.5;
    let far = Color32::from_rgba_unmultiplied(0x6E, 0x2A, 0x72, 150);
    let mid = Color32::from_rgba_unmultiplied(0x45, 0x17, 0x52, 205);
    let near = Color32::from_rgba_unmultiplied(0x22, 0x0A, 0x2E, 235);
    let (l, r) = (rect.left(), rect.right());
    palm(painter, pos2(r - 250.0, horizon + 4.0), rect.height() * 0.46, -14.0, sway * 0.6, far);
    palm(painter, pos2(l + rect.width() * 0.42, horizon + 4.0), rect.height() * 0.38, 10.0, sway * 0.5, far);
    palm(painter, pos2(r - 120.0, rect.bottom() + 6.0), rect.height() * 0.80, -36.0, sway * 0.8, mid);
    palm(painter, pos2(l + rect.width() * 0.52, rect.bottom() + 10.0), rect.height() * 0.70, 24.0, sway * 0.8, mid);
    palm(painter, pos2(r - 30.0, rect.bottom() + 20.0), rect.height() * 1.05, -60.0, sway, near);

    // Fade into the page.
    let mut fade = Mesh::default();
    let fr = Rect::from_min_max(pos2(rect.left(), rect.bottom() - 30.0), rect.right_bottom());
    fade.colored_vertex(fr.left_top(), Color32::TRANSPARENT);
    fade.colored_vertex(fr.right_top(), Color32::TRANSPARENT);
    fade.colored_vertex(fr.right_bottom(), BG);
    fade.colored_vertex(fr.left_bottom(), BG);
    fade.add_triangle(0, 1, 2);
    fade.add_triangle(0, 2, 3);
    painter.add(fade);
}

/// Text with a soft dark halo so it reads over the sky.
pub fn shadowed_text(painter: &egui::Painter, pos: Pos2, anchor: Align2, text: &str, font: FontId, color: Color32) -> Rect {
    for (dx, dy, a) in [(0.0, 2.0, 120u8), (0.0, 1.0, 90), (1.0, 1.0, 60), (-1.0, 1.0, 60)] {
        painter.text(pos + vec2(dx, dy), anchor, text, font.clone(), Color32::from_rgba_unmultiplied(0x1A, 0x06, 0x24, a));
    }
    painter.text(pos, anchor, text, font, color)
}

/// The launcher's mark: a small sunset tile with a play glyph.
pub fn brand_mark(painter: &egui::Painter, rect: Rect) {
    gradient_rect_v(painter, rect, rect.height() * 0.28, &[(0.0, SKY_TOP), (0.55, SKY_MID), (1.0, SKY_LOW)]);
    let c = rect.center();
    let s = rect.height() * 0.22;
    painter.add(egui::Shape::convex_polygon(
        vec![pos2(c.x - s * 0.7, c.y - s), pos2(c.x + s, c.y), pos2(c.x - s * 0.7, c.y + s)],
        Color32::WHITE,
        Stroke::NONE,
    ));
}

/// The window icon. Builds with `LAUNCHER_ICON=<.ico>` (see build.rs) use that file's largest image;
/// otherwise (and if it cannot be decoded) the neutral sunset tile below.
pub fn window_icon() -> egui::IconData {
    #[cfg(launcher_icon)]
    if let Some(icon) = icon_from_ico(include_bytes!(env!("LAUNCHER_ICON_PATH"))) {
        return icon;
    }
    tile_icon()
}

/// The largest image of an .ico (PNG or 32-bit BMP entries) as window icon data.
#[cfg(any(test, launcher_icon))]
pub fn icon_from_ico(ico: &[u8]) -> Option<egui::IconData> {
    let u16le = |o: usize| Some(u16::from_le_bytes(ico.get(o..o + 2)?.try_into().ok()?) as usize);
    let u32le = |o: usize| Some(u32::from_le_bytes(ico.get(o..o + 4)?.try_into().ok()?) as usize);
    if u16le(0)? != 0 || u16le(2)? != 1 {
        return None;
    }
    let mut entries: Vec<(usize, usize, usize)> = Vec::new(); // (pixels, offset, size)
    for i in 0..u16le(4)? {
        let e = 6 + i * 16;
        let dim = |b: u8| if b == 0 { 256 } else { b as usize };
        let (w, h) = (dim(*ico.get(e)?), dim(*ico.get(e + 1)?));
        entries.push((w * h, u32le(e + 12)?, u32le(e + 8)?));
    }
    entries.sort_by_key(|a| std::cmp::Reverse(a.0));
    for (_, off, size) in entries {
        let data = ico.get(off..off.checked_add(size)?)?;
        if data.starts_with(b"\x89PNG") {
            let mut reader = png::Decoder::new(std::io::Cursor::new(data)).read_info().ok()?;
            let mut buf = vec![0; reader.output_buffer_size()?];
            let info = reader.next_frame(&mut buf).ok()?;
            if info.bit_depth != png::BitDepth::Eight {
                continue;
            }
            let rgba = match info.color_type {
                png::ColorType::Rgba => buf[..info.buffer_size()].to_vec(),
                png::ColorType::Rgb => buf[..info.buffer_size()]
                    .chunks(3)
                    .flat_map(|p| [p[0], p[1], p[2], 255])
                    .collect(),
                _ => continue,
            };
            return Some(egui::IconData { rgba, width: info.width, height: info.height });
        }
        // BMP entry: BITMAPINFOHEADER, height doubled (XOR + AND masks), bottom-up BGRA.
        let rd = |o: usize| Some(u32::from_le_bytes(data.get(o..o + 4)?.try_into().ok()?) as usize);
        let (hdr, w, h2) = (rd(0)?, rd(4)?, rd(8)?);
        let bpp = u16::from_le_bytes(data.get(14..16)?.try_into().ok()?);
        if hdr < 40 || bpp != 32 || w == 0 || h2 < 2 {
            continue;
        }
        let h = h2 / 2;
        let px = data.get(hdr..hdr + w * h * 4)?;
        let mut rgba = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let s = ((h - 1 - y) * w + x) * 4;
                let d = (y * w + x) * 4;
                rgba[d..d + 4].copy_from_slice(&[px[s + 2], px[s + 1], px[s], px[s + 3]]);
            }
        }
        return Some(egui::IconData { rgba, width: w as u32, height: h as u32 });
    }
    None
}

/// The neutral window icon, drawn in code: the same sunset tile.
fn tile_icon() -> egui::IconData {
    let n = 64u32;
    let mut rgba = vec![0u8; (n * n * 4) as usize];
    let r = 16.0f32;
    let sky = [(0.0, SKY_TOP), (0.55, SKY_MID), (1.0, SKY_LOW)];
    for y in 0..n {
        for x in 0..n {
            let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
            let dx = (fx - fx.clamp(r, n as f32 - r)).abs();
            let dy = (fy - fy.clamp(r, n as f32 - r)).abs();
            let d = (dx * dx + dy * dy).sqrt() - r;
            let cover = (0.5 - d).clamp(0.0, 1.0);
            let c = stops(&sky, fy / n as f32);
            let (cx, cy) = (fx - 32.0, fy - 32.0);
            let tri = cx > -9.0 && cx < 14.0 && cy.abs() < (14.0 - cx) * 0.62;
            let i = ((y * n + x) * 4) as usize;
            let px = if tri { Color32::WHITE } else { c };
            rgba[i] = px.r();
            rgba[i + 1] = px.g();
            rgba[i + 2] = px.b();
            rgba[i + 3] = (cover * 255.0) as u8;
        }
    }
    egui::IconData { rgba, width: n, height: n }
}

/// An animated on/off switch; neon cyan when on.
pub fn switch(ui: &mut Ui, on: &mut bool) -> Response {
    let size = vec2(46.0, 24.0);
    let (rect, mut resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    if ui.is_rect_visible(rect) {
        let t = ui.ctx().animate_bool_responsive(resp.id, *on);
        let p = ui.painter();
        let off_fill = if resp.hovered() { CONTROL_HI } else { CONTROL };
        let r = rect.height() / 2.0;
        if t > 0.0 {
            glow(p, rect.center(), rect.width() * 0.8, CYAN, 0.35 * t);
        }
        p.rect(rect, r, off_fill, Stroke::new(1.0, BORDER), StrokeKind::Inside);
        if t > 0.0 {
            let mut on_rect = rect;
            on_rect.set_width(rect.height() + (rect.width() - rect.height()) * t);
            gradient_rect(p, on_rect, r, CYAN_2.gamma_multiply(t), CYAN.gamma_multiply(t));
        }
        let x = egui::lerp((rect.left() + r)..=(rect.right() - r), t);
        let knob = pos2(x, rect.center().y);
        p.circle_filled(knob + vec2(0.0, 1.0), r - 3.0, Color32::from_black_alpha(80));
        p.circle_filled(knob, r - 3.5, if ui.is_enabled() { Color32::WHITE } else { DIM });
        if resp.has_focus() {
            focus_ring(ui, rect, r);
        }
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A row of joined buttons; returns the index clicked.
pub fn segmented(ui: &mut Ui, labels: &[&str], selected: Option<usize>) -> Option<usize> {
    let font = FontId::new(12.5, semibold());
    let pad = 12.0;
    let widths: Vec<f32> = labels
        .iter()
        .map(|l| ui.painter().layout_no_wrap(l.to_string(), font.clone(), TEXT).size().x + pad * 2.0)
        .collect();
    let total = widths.iter().sum::<f32>() + 6.0;
    let (rect, _) = ui.allocate_exact_size(vec2(total, 30.0), Sense::hover());
    let p = ui.painter().clone();
    p.rect(rect, R_CTRL, CONTROL, Stroke::new(1.0, BORDER), StrokeKind::Inside);
    let mut x = rect.left() + 3.0;
    let mut clicked = None;
    for (i, (label, w)) in labels.iter().zip(&widths).enumerate() {
        let r = Rect::from_min_size(pos2(x, rect.top() + 3.0), vec2(*w, rect.height() - 6.0));
        let id = ui.scope_id().with(("seg", i, *label));
        let resp = ui.interact(r, id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        let sel = selected == Some(i);
        let t = ui.ctx().animate_bool_responsive(id, sel);
        if t > 0.01 {
            gradient_rect(&p, r, (R_CTRL - 2) as f32, ACCENT.gamma_multiply(t), lerp_color(ACCENT, ACCENT_2, 0.55).gamma_multiply(t));
        } else if resp.hovered() {
            p.rect_filled(r, R_CTRL - 2, CONTROL_HI);
        }
        let color = if sel { Color32::WHITE } else if resp.hovered() { TEXT } else { DIM };
        let color = if ui.is_enabled() { color } else { color.gamma_multiply(0.5) };
        p.text(r.center(), Align2::CENTER_CENTER, label, font.clone(), color);
        if resp.clicked() && ui.is_enabled() {
            clicked = Some(i);
        }
        x += w;
    }
    clicked
}

/// The big Play button: pink to orange with a glow.
pub fn play_button(ui: &mut Ui, size: Vec2, label: &str, ready: bool) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hover = ui.ctx().animate_bool_responsive(resp.id, resp.hovered());
    let p = ui.painter();
    // Not ready (no larp.exe or game folder): the same gradient, muted; a click explains.
    let (a, b) = if ready { (ACCENT, ACCENT_2) } else { (lerp_color(ACCENT, CONTROL, 0.45), lerp_color(ACCENT_2, CONTROL, 0.45)) };
    glow(p, rect.center(), rect.width() * (0.6 + 0.1 * hover), lerp_color(a, b, 0.4), if ready { 0.6 + 0.4 * hover } else { 0.3 });
    let r = rect.expand(2.0 * hover);
    gradient_rect(p, r, r.height() / 2.0, lerp_color(a, Color32::WHITE, 0.1 * hover), lerp_color(b, Color32::WHITE, 0.1 * hover));
    // Glass highlight on the upper half.
    let hi = Rect::from_min_max(r.min + vec2(10.0, 4.0), pos2(r.right() - 10.0, r.center().y - 2.0));
    p.rect_filled(hi, CornerRadius::same(20), Color32::from_white_alpha(22));
    let font = FontId::new(22.0, display());
    let text = format!("{}  {label}", egui_phosphor::regular::PLAY);
    shadowed_text(p, r.center(), Align2::CENTER_CENTER, &text, font, if ready { Color32::WHITE } else { Color32::from_white_alpha(200) });
    if resp.has_focus() {
        focus_ring(ui, r, r.height() / 2.0);
    }
    resp
}

/// The keyboard / controller focus: a cyan outline just outside the control.
pub fn focus_ring(ui: &Ui, rect: Rect, radius: f32) {
    ui.painter().rect_stroke(rect.expand(4.0), radius + 4.0, Stroke::new(2.0, CYAN), StrokeKind::Outside);
}

/// A small rounded tag.
pub fn chip(ui: &mut Ui, text: &str, fg: Color32, bg: Color32) -> Response {
    let font = FontId::new(11.0, semibold());
    let g = ui.painter().layout_no_wrap(text.to_string(), font, fg);
    let (rect, resp) = ui.allocate_exact_size(g.size() + vec2(14.0, 6.0), Sense::hover());
    ui.painter().rect_filled(rect, 99, bg);
    ui.painter().galley(rect.center() - g.size() / 2.0, g, fg);
    resp
}

/// The frame of a card: translucent plum with a soft neon glow.
pub fn card() -> egui::Frame {
    egui::Frame::new()
        .fill(SURFACE)
        .stroke(Stroke::new(1.0, lerp_color(BORDER, ACCENT, 0.18)))
        .corner_radius(R_CARD)
        .inner_margin(egui::Margin::symmetric(18, 14))
        .shadow(Shadow { offset: [0, 0], blur: 18, spread: 0, color: Color32::from_rgba_unmultiplied(0xFF, 0x3D, 0x9A, 22) })
}

/// A card that is the active choice: brighter edge, stronger glow.
pub fn card_active() -> egui::Frame {
    card()
        .stroke(Stroke::new(1.5, ACCENT))
        .shadow(Shadow { offset: [0, 0], blur: 26, spread: 1, color: Color32::from_rgba_unmultiplied(0xFF, 0x3D, 0x9A, 70) })
}

pub fn heading(ui: &mut Ui, icon: &str, title: &str, blurb: &str) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(icon).size(24.0).color(ACCENT));
        ui.label(egui::RichText::new(title).font(FontId::new(25.0, display())).color(TEXT));
    });
    if !blurb.is_empty() {
        ui.label(egui::RichText::new(blurb).color(DIM));
    }
    ui.add_space(6.0);
}

pub fn strong(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text.into()).font(FontId::new(14.0, semibold())).color(TEXT)
}

pub fn dim(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text.into()).color(DIM)
}

pub fn small(text: impl Into<String>) -> egui::RichText {
    egui::RichText::new(text.into()).size(11.5).color(FAINT)
}

#[cfg(test)]
mod icon_tests {
    use super::icon_from_ico;

    fn ico(entries: &[(u8, Vec<u8>)]) -> Vec<u8> {
        let mut out = vec![0, 0, 1, 0];
        out.extend((entries.len() as u16).to_le_bytes());
        let mut off = 6 + entries.len() * 16;
        for (dim, data) in entries {
            out.extend([*dim, *dim, 0, 0, 1, 0, 32, 0]);
            out.extend((data.len() as u32).to_le_bytes());
            out.extend((off as u32).to_le_bytes());
            off += data.len();
        }
        for (_, data) in entries {
            out.extend(data);
        }
        out
    }

    fn png_image(n: u32, rgba: [u8; 4]) -> Vec<u8> {
        let mut buf = Vec::new();
        let mut enc = png::Encoder::new(&mut buf, n, n);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        let mut w = enc.write_header().unwrap();
        w.write_image_data(&rgba.repeat((n * n) as usize)).unwrap();
        w.finish().unwrap();
        buf
    }

    fn bmp_image(n: u32) -> Vec<u8> {
        let mut d = Vec::new();
        d.extend(40u32.to_le_bytes());
        d.extend(n.to_le_bytes());
        d.extend((n * 2).to_le_bytes());
        d.extend([1, 0, 32, 0]);
        d.extend([0u8; 24]);
        // BGRA, bottom-up: bottom row blue, top row red.
        for y in 0..n {
            for _ in 0..n {
                d.extend(if y == 0 { [255, 0, 0, 255] } else { [0, 0, 255, 255] });
            }
        }
        d.extend(vec![0u8; (n * n / 8).max(1) as usize]);
        d
    }

    #[test]
    fn picks_the_largest_png_entry() {
        let file = ico(&[(16, png_image(16, [1, 2, 3, 255])), (32, png_image(32, [9, 8, 7, 255]))]);
        let i = icon_from_ico(&file).unwrap();
        assert_eq!((i.width, i.height), (32, 32));
        assert_eq!(&i.rgba[..4], &[9, 8, 7, 255]);
    }

    #[test]
    fn decodes_a_bottom_up_bgra_bmp_entry() {
        let i = icon_from_ico(&ico(&[(2, bmp_image(2))])).unwrap();
        assert_eq!((i.width, i.height), (2, 2));
        assert_eq!(&i.rgba[..4], &[255, 0, 0, 255], "top row is red");
        assert_eq!(&i.rgba[8..12], &[0, 0, 255, 255], "bottom row is blue");
    }

    #[test]
    fn rejects_garbage() {
        assert!(icon_from_ico(b"not an icon").is_none());
        assert!(icon_from_ico(&[0, 0, 1, 0, 1, 0]).is_none());
    }
}
