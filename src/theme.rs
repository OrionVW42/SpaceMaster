//! Look and feel: colours, fonts and the small painting helpers the pages share.
use crate::rules::{Outcome, Safety};
use eframe::egui::{self, text::LayoutJob, Align2, Color32, FontFamily, FontId, Mesh, Painter, Pos2, Rect, Rounding, Shape, Stroke, TextFormat, Ui, Vec2};

pub const BG: Color32 = Color32::from_rgb(7, 9, 14);
pub const PANEL: Color32 = Color32::from_rgb(11, 14, 21);
pub const CARD: Color32 = Color32::from_rgb(16, 21, 33);
pub const CARD_HI: Color32 = Color32::from_rgb(22, 29, 45);
pub const LINE: Color32 = Color32::from_rgb(30, 38, 56);
pub const TEXT: Color32 = Color32::from_rgb(232, 236, 245);
pub const SUB: Color32 = Color32::from_rgb(170, 178, 196);
pub const MUTED: Color32 = Color32::from_rgb(128, 137, 157);
pub const DIM: Color32 = Color32::from_rgb(84, 93, 114);
pub const ACCENT: Color32 = Color32::from_rgb(94, 234, 212);
pub const ACCENT2: Color32 = Color32::from_rgb(129, 140, 255);
pub const SAFE: Color32 = Color32::from_rgb(52, 211, 153);
pub const OPT: Color32 = Color32::from_rgb(251, 191, 36);
pub const REVIEW: Color32 = Color32::from_rgb(124, 183, 255);
pub const LOCK: Color32 = Color32::from_rgb(154, 163, 181);
pub const DANGER: Color32 = Color32::from_rgb(248, 113, 113);
pub const ON_ACCENT: Color32 = Color32::from_rgb(4, 30, 27);

pub fn safety_color(s: Safety) -> Color32 {
    match s {
        Safety::Safe => SAFE,
        Safety::Optional => OPT,
        Safety::Review => REVIEW,
        Safety::Locked => LOCK,
    }
}
pub fn outcome_color(o: Outcome) -> Color32 {
    match o {
        Outcome::Rebuilds => SAFE,
        Outcome::Windows => ACCENT,
        Outcome::Compress => ACCENT2,
        Outcome::Recycle => REVIEW,
        Outcome::Permanent => DANGER,
        Outcome::Nothing => LOCK,
    }
}
pub fn outcome_short(o: Outcome) -> &'static str {
    match o {
        Outcome::Rebuilds => "Deleted · rebuilds itself",
        Outcome::Windows => "Windows' own cleanup",
        Outcome::Compress => "Compressed · nothing deleted",
        Outcome::Recycle => "Recycle Bin · restorable",
        Outcome::Permanent => "Deleted for good",
        Outcome::Nothing => "Not touched",
    }
}
pub fn outcome_title(o: Outcome) -> &'static str {
    match o {
        Outcome::Rebuilds => "Deleted: caches and leftovers that rebuild by themselves",
        Outcome::Windows => "Cleaned by Windows' own tools",
        Outcome::Compress => "Compressed: every byte kept, just smaller on disk",
        Outcome::Recycle => "Moved to the Recycle Bin: you can still restore these",
        Outcome::Permanent => "Deleted for good: these skip the Recycle Bin",
        Outcome::Nothing => "Not touched",
    }
}

pub fn alpha(c: Color32, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a.clamp(0.0, 1.0) * 255.0) as u8)
}
pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

// ---------- fonts ----------
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let dir = format!("{}\\Fonts", crate::win::windows_dir());
    let mut load = |key: &str, files: &[&str]| -> bool {
        for f in files {
            if let Ok(bytes) = std::fs::read(format!("{dir}\\{f}")) {
                fonts.font_data.insert(key.to_string(), egui::FontData::from_owned(bytes));
                return true;
            }
        }
        false
    };
    let regular = load("ui", &["segoeui.ttf"]);
    let semibold = load("ui-sb", &["seguisb.ttf", "segoeuib.ttf"]);
    let bold = load("ui-b", &["segoeuib.ttf", "seguisb.ttf"]);
    let icons = load("icons", &["SegoeIcons.ttf", "segmdl2.ttf"]);
    let light = load("ui-l", &["segoeuisl.ttf", "segoeuil.ttf"]);
    let fallback: Vec<String> = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let fam = |main: Option<&str>| -> Vec<String> {
        let mut v: Vec<String> = main.into_iter().map(|s| s.to_string()).collect();
        v.extend(fallback.iter().cloned());
        v
    };
    if regular {
        fonts.families.insert(FontFamily::Proportional, fam(Some("ui")));
    }
    fonts.families.insert(FontFamily::Name("sb".into()), fam(if semibold { Some("ui-sb") } else if regular { Some("ui") } else { None }));
    fonts.families.insert(FontFamily::Name("b".into()), fam(if bold { Some("ui-b") } else if regular { Some("ui") } else { None }));
    fonts.families.insert(FontFamily::Name("l".into()), fam(if light { Some("ui-l") } else if regular { Some("ui") } else { None }));
    let mut ic: Vec<String> = if icons { vec!["icons".into()] } else { vec![] };
    ic.extend(fallback.iter().cloned());
    fonts.families.insert(FontFamily::Name("icons".into()), ic);
    ctx.set_fonts(fonts);
}
pub fn f(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}
pub fn fsb(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("sb".into()))
}
pub fn fb(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("b".into()))
}
pub fn fl(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("l".into()))
}
pub fn ficon(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

pub fn apply_style(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = CARD;
    v.extreme_bg_color = Color32::from_rgb(10, 13, 20);
    v.faint_bg_color = CARD;
    v.override_text_color = Some(TEXT);
    v.selection.bg_fill = alpha(ACCENT, 0.35);
    v.selection.stroke = Stroke::new(1.0, ACCENT);
    v.hyperlink_color = ACCENT;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
    v.widgets.inactive.bg_fill = CARD_HI;
    v.widgets.inactive.weak_bg_fill = CARD_HI;
    v.widgets.hovered.bg_fill = mix(CARD_HI, ACCENT, 0.12);
    v.widgets.hovered.weak_bg_fill = mix(CARD_HI, ACCENT, 0.12);
    v.widgets.active.bg_fill = mix(CARD_HI, ACCENT, 0.2);
    v.text_cursor.stroke = Stroke::new(2.0, ACCENT);
    ctx.set_visuals(v);
    ctx.style_mut(|s| {
        s.spacing.item_spacing = Vec2::new(8.0, 8.0);
        s.spacing.scroll = egui::style::ScrollStyle::solid();
        s.spacing.scroll.bar_width = 8.0;
        s.text_styles.insert(egui::TextStyle::Body, f(14.0));
        s.text_styles.insert(egui::TextStyle::Button, fsb(14.0));
        s.interaction.tooltip_delay = 0.6;
    });
}

// ---------- painting ----------
/// Left-to-right (or top-to-bottom) colour blend over a rectangle.
pub fn grad_rect(p: &Painter, r: Rect, a: Color32, b: Color32, horizontal: bool) {
    let mut m = Mesh::default();
    let (c0, c1, c2, c3) = if horizontal { (a, b, b, a) } else { (a, a, b, b) };
    m.colored_vertex(r.left_top(), c0);
    m.colored_vertex(r.right_top(), c1);
    m.colored_vertex(r.right_bottom(), c2);
    m.colored_vertex(r.left_bottom(), c3);
    m.add_triangle(0, 1, 2);
    m.add_triangle(0, 2, 3);
    p.add(Shape::mesh(m));
}

fn arc_points(c: Pos2, r: f32, a0: f32, a1: f32) -> Vec<Pos2> {
    let n = (((a1 - a0).abs() * r / 3.0).ceil() as usize).clamp(8, 256);
    (0..=n).map(|i| {
        let a = a0 + (a1 - a0) * i as f32 / n as f32;
        Pos2::new(c.x + r * a.cos(), c.y + r * a.sin())
    }).collect()
}

/// A progress ring with a soft glow, starting at 12 o'clock.
pub fn ring(p: &Painter, c: Pos2, r: f32, w: f32, frac: f32, col: Color32, track: Color32) {
    p.circle_stroke(c, r, Stroke::new(w, track));
    let frac = frac.clamp(0.0, 1.0);
    if frac <= 0.001 {
        return;
    }
    let a0 = -std::f32::consts::FRAC_PI_2;
    let a1 = a0 + frac * std::f32::consts::TAU;
    let pts = arc_points(c, r, a0, a1);
    p.add(Shape::line(pts.clone(), Stroke::new(w + 7.0, alpha(col, 0.10))));
    p.add(Shape::line(pts.clone(), Stroke::new(w + 3.0, alpha(col, 0.18))));
    p.add(Shape::line(pts, Stroke::new(w, col)));
    if frac > 0.04 {
        let end = Pos2::new(c.x + r * a1.cos(), c.y + r * a1.sin());
        p.circle_filled(end, w * 0.5, col);
    }
}

/// A rotating arc used while something is running.
pub fn spinner_arc(p: &Painter, c: Pos2, r: f32, w: f32, t: f64, col: Color32) {
    let a0 = (t * 2.4) as f32;
    let pts = arc_points(c, r, a0, a0 + 1.6);
    p.add(Shape::line(pts.clone(), Stroke::new(w + 6.0, alpha(col, 0.12))));
    p.add(Shape::line(pts, Stroke::new(w, col)));
}

/// Faint dotted grid behind the content, for depth.
pub fn dot_grid(p: &Painter, r: Rect) {
    let step = 26.0;
    let col = Color32::from_rgba_unmultiplied(120, 140, 190, 10);
    let mut y = r.top() + 12.0;
    while y < r.bottom() {
        let mut x = r.left() + 12.0;
        while x < r.right() {
            p.circle_filled(Pos2::new(x, y), 1.0, col);
            x += step;
        }
        y += step;
    }
}

/// Soft radial glow: a smooth fade built from a fan of triangles with per-vertex colour.
pub fn glow(p: &Painter, c: Pos2, r: f32, col: Color32, strength: f32) {
    let rings = 6;
    let seg = 48;
    let mut m = Mesh::default();
    for k in 0..=rings {
        let t = k as f32 / rings as f32;
        let a = strength * 0.10 * (1.0 - t).powf(2.2);
        let rr = r * t;
        for s in 0..seg {
            let ang = s as f32 / seg as f32 * std::f32::consts::TAU;
            m.colored_vertex(Pos2::new(c.x + rr * ang.cos(), c.y + rr * ang.sin()), alpha(col, a));
        }
    }
    for k in 0..rings as u32 {
        for s in 0..seg as u32 {
            let i0 = k * seg as u32 + s;
            let i1 = k * seg as u32 + (s + 1) % seg as u32;
            let j0 = i0 + seg as u32;
            let j1 = i1 + seg as u32;
            m.add_triangle(i0, i1, j1);
            m.add_triangle(i0, j1, j0);
        }
    }
    p.add(Shape::mesh(m));
}

/// Single line of text cut with "…" at `max_w`.
pub fn text_line(ui: &Ui, p: &Painter, pos: Pos2, anchor: Align2, text: &str, font: FontId, col: Color32, max_w: f32) -> Rect {
    let mut job = LayoutJob::single_section(text.to_string(), TextFormat { font_id: font, color: col, ..Default::default() });
    job.wrap.max_width = max_w.max(10.0);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    let g = ui.fonts(|fo| fo.layout_job(job));
    let r = anchor.anchor_size(pos, g.size());
    p.galley(r.min, g, col);
    r
}

pub fn text_w(ui: &Ui, text: &str, font: FontId) -> f32 {
    ui.fonts(|fo| fo.layout_no_wrap(text.to_string(), font, TEXT).size().x)
}

/// Shortens a path in the middle ("C:\Users\…\project\file.zip") so the start and the file name stay visible.
pub fn short_path(ui: &Ui, path: &str, font: FontId, max_w: f32) -> String {
    if text_w(ui, path, font.clone()) <= max_w {
        return path.to_string();
    }
    let parts: Vec<&str> = path.split('\\').collect();
    if parts.len() < 4 {
        return path.to_string();
    }
    let mut keep_end = 1;
    loop {
        let head = &parts[..2.min(parts.len())];
        let tail = &parts[parts.len() - keep_end..];
        let cand = format!("{}\\…\\{}", head.join("\\"), tail.join("\\"));
        let next_ok = keep_end + 1 < parts.len() - 2 && {
            let tail2 = &parts[parts.len() - keep_end - 1..];
            text_w(ui, &format!("{}\\…\\{}", head.join("\\"), tail2.join("\\")), font.clone()) <= max_w
        };
        if !next_ok {
            return cand;
        }
        keep_end += 1;
    }
}

/// A small rounded label.
pub fn pill(ui: &Ui, p: &Painter, pos: Pos2, anchor: Align2, text: &str, fg: Color32, bg: Color32, size: f32) -> Rect {
    let font = fsb(size);
    let w = text_w(ui, text, font.clone()) + 16.0;
    let h = size + 10.0;
    let r = anchor.anchor_size(pos, Vec2::new(w, h));
    p.rect_filled(r, Rounding::same(h / 2.0), bg);
    p.text(r.center(), Align2::CENTER_CENTER, text, font, fg);
    r
}

/// Custom checkbox: rounded square with a glowing tick.
pub fn check_box(p: &Painter, c: Pos2, on: bool, enabled: bool, hovered: bool) {
    let r = Rect::from_center_size(c, Vec2::splat(20.0));
    if !enabled {
        p.rect_stroke(r, Rounding::same(6.0), Stroke::new(1.2, alpha(LOCK, 0.35)));
        p.text(c, Align2::CENTER_CENTER, "\u{E72E}", ficon(11.0), alpha(LOCK, 0.8));
        return;
    }
    if on {
        p.rect_filled(r.expand(3.0), Rounding::same(8.0), alpha(ACCENT, 0.15));
        p.rect_filled(r, Rounding::same(6.0), ACCENT);
        let pts = vec![Pos2::new(c.x - 5.0, c.y + 0.5), Pos2::new(c.x - 1.5, c.y + 4.0), Pos2::new(c.x + 5.5, c.y - 4.0)];
        p.add(Shape::line(pts, Stroke::new(2.4, ON_ACCENT)));
    } else {
        p.rect_filled(r, Rounding::same(6.0), if hovered { CARD_HI } else { Color32::from_rgb(13, 17, 27) });
        p.rect_stroke(r, Rounding::same(6.0), Stroke::new(1.4, if hovered { ACCENT } else { Color32::from_rgb(58, 68, 92) }));
    }
}

pub fn kind_icon(kind: &str) -> &'static str {
    match kind {
        "Video" => "\u{E714}",
        "Audio" => "\u{E8D6}",
        "Image" => "\u{EB9F}",
        "Archive" => "\u{E7B8}",
        "Disk image" => "\u{E958}",
        "Virtual disk" => "\u{EDA2}",
        "Installer" => "\u{E896}",
        "AI model" | "AI model store" => "\u{E99A}",
        "Game data" | "Game folder" => "\u{E7FC}",
        "Document" => "\u{E8A5}",
        "3D / project" => "\u{F158}",
        "Database" => "\u{E1D3}",
        "Program file" => "\u{ECAA}",
        "Folder" | "App folder" => "\u{E8B7}",
        "Build folder" => "\u{E943}",
        "Unfinished download" => "\u{E7BA}",
        "Screenshot" => "\u{E722}",
        "Screen or game recording" => "\u{E714}",
        "Movie" | "TV episode" => "\u{E8B2}",
        "Song or audio" => "\u{E8D6}",
        "Picture" | "Photo from a phone or camera" => "\u{EB9F}",
        _ => "\u{E7C3}",
    }
}
