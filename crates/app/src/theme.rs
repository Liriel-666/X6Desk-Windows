//! The Darkroom look (the redesign's tokens): graphite surfaces, one amber accent for the next action, the current
//! place and the picked item, red only for record and danger; Inter for text, JetBrains Mono for timecodes and numbers
//! (bundled, SIL OFL 1.1: `fonts/README`). [`apply`] puts them into egui's style, which every screen picks up; what is
//! drawn by hand takes the colours here, and the parts several screens draw ([`btn`], [`caps`], [`icon`]; their text is
//! source text, looked up here: `l10n`). egui picks
//! no font weight, so the weights are families of their own: Inter 400 (`Proportional`), 500 ([`medium`]) and 600
//! ([`semibold`]), JetBrains Mono 400 (`Monospace`) and 500 ([`mono`]).

use crate::l10n::t;
use eframe::egui::{
    self, Color32, FontFamily, FontId, Pos2, Stroke, TextStyle, Vec2,
    class::HasClasses,
    epaint::text::{FontData, FontDefinitions, FontTweak, VariationCoords},
    pos2,
    theme::{DefaultStyle, StyleProvider},
    vec2,
    widget_style::{ButtonStyle, StyleArgs},
};
use std::sync::{Arc, LazyLock};

const fn rgb(x: u32) -> Color32 {
    Color32::from_rgb((x >> 16) as u8, (x >> 8) as u8, x as u8)
}

pub const GROUND: Color32 = rgb(0x0D0E10);
pub const PANEL: Color32 = rgb(0x111316);
pub const SURFACE: Color32 = rgb(0x16181C);
pub const RAISED: Color32 = rgb(0x1D2025);
/// lines, and the picked one of a set of choices
pub const LINE: Color32 = rgb(0x2A2E35);
pub const DIVIDER: Color32 = rgb(0x22252B);
pub const TEXT: Color32 = rgb(0xECEDEF);
pub const SECOND: Color32 = rgb(0xA6ACB5);
pub const QUIET: Color32 = rgb(0x858C96);
/// what can't be used now
pub const OFF: Color32 = rgb(0x5A616B);
pub const AMBER: Color32 = rgb(0xF5A524);
/// on amber
pub const INK: Color32 = rgb(0x1B1300);
/// under selected text: amber dimmed until [`TEXT`] reads on it, 3:1 from every surface a field or label is on
pub const SELECTED: Color32 = rgb(0x8A6324);
/// danger's text
pub const DANGER: Color32 = rgb(0xFF8A80);
/// connected; the audio's waveform
pub const GREEN: Color32 = rgb(0x3DD68C);
/// the shutter of a recording, and a recording's running time
pub const RECORD: Color32 = rgb(0xFF4D4D);
/// around video
pub const VIDEO: Color32 = rgb(0x08090A);
/// under labels over footage: the ground at 80 %
pub const SCRIM: Color32 = Color32::from_rgba_premultiplied(10, 11, 13, 204);

static INTER: &[u8] = include_bytes!("../fonts/InterVariable.ttf");
static MONO: &[u8] = include_bytes!("../fonts/JetBrainsMono[wght].ttf");

static MEDIUM: LazyLock<FontFamily> = LazyLock::new(|| FontFamily::Name("medium".into()));
static SEMIBOLD: LazyLock<FontFamily> = LazyLock::new(|| FontFamily::Name("semibold".into()));

/// Inter 500: buttons, labels of controls.
pub fn medium(size: f32) -> FontId {
    FontId::new(size, MEDIUM.clone())
}

/// Inter 600: headings, names.
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, SEMIBOLD.clone())
}

/// JetBrains Mono 500: timecodes that lead.
pub fn mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("mono-medium".into()))
}

/// egui's buttons, but the picked one of a set on [`LINE`]: egui fills it as it does selected text ([`SELECTED`]).
struct Buttons;

impl StyleProvider<ButtonStyle> for Buttons {
    fn style(&mut self, a: &StyleArgs<'_>) -> ButtonStyle {
        let mut s: ButtonStyle = DefaultStyle.style(a);
        let fill = &mut s.atom_layout.frame.fill;
        if a.classes.has_class(&egui::Button::CLASS_SELECTED) && *fill == SELECTED {
            *fill = LINE
        }
        s
    }
}

/// The look, app-wide: fonts, type sizes, colours, radii, spacing.
pub fn apply(ctx: &egui::Context) {
    ctx.replace_widget_theme::<ButtonStyle>(Buttons);
    let mut f = FontDefinitions::default();
    // egui's own fonts stay behind ours: symbols and emoji (★ ✔ ⚠), scripts Inter lacks
    let [text, mono] =
        [FontFamily::Proportional, FontFamily::Monospace].map(|k| f.families[&k].clone());
    for (name, data, w, family, rest) in [
        ("inter", INTER, 400.0, FontFamily::Proportional, &text),
        ("inter-500", INTER, 500.0, MEDIUM.clone(), &text),
        ("inter-600", INTER, 600.0, SEMIBOLD.clone(), &text),
        ("mono", MONO, 400.0, FontFamily::Monospace, &mono),
        (
            "mono-500",
            MONO,
            500.0,
            FontFamily::Name("mono-medium".into()),
            &mono,
        ),
    ] {
        let tweak = FontTweak {
            coords: VariationCoords::new([(b"wght", w)]),
            ..Default::default()
        };
        f.font_data.insert(
            name.into(),
            Arc::new(FontData::from_static(data).tweak(tweak)),
        );
        let list = std::iter::once(name.to_owned()).chain(rest.iter().cloned());
        f.families.insert(family, list.collect());
    }
    ctx.set_fonts(f);
    ctx.set_theme(egui::ThemePreference::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |s| {
        s.text_styles = [
            (TextStyle::Small, FontId::proportional(11.0)),
            (TextStyle::Body, FontId::proportional(13.0)),
            (TextStyle::Button, medium(13.0)),
            (TextStyle::Heading, semibold(20.0)),
            (TextStyle::Monospace, FontId::monospace(12.0)),
        ]
        .into();
        // spacing 4 · 8 · 12 · 16; controls 30 tall
        let sp = &mut s.spacing;
        sp.item_spacing = vec2(8.0, 6.0);
        sp.button_padding = vec2(12.0, 6.0);
        sp.interact_size.y = 30.0;
        sp.window_margin = egui::Margin::same(16);
        sp.menu_margin = egui::Margin::same(6);
        sp.indent = 16.0;
        let v = &mut s.visuals;
        v.dark_mode = true;
        v.panel_fill = GROUND;
        v.faint_bg_color = PANEL;
        v.extreme_bg_color = PANEL;
        v.text_edit_bg_color = Some(PANEL);
        v.code_bg_color = RAISED;
        v.weak_text_color = Some(QUIET);
        v.hyperlink_color = TEXT;
        v.warn_fg_color = DANGER;
        v.error_fg_color = DANGER;
        v.selection.bg_fill = SELECTED;
        v.selection.stroke = Stroke::new(1.0, TEXT);
        v.text_cursor.stroke.color = TEXT;
        // sheets: the only shadows
        v.window_fill = SURFACE;
        v.window_stroke = Stroke::new(1.0, LINE);
        v.window_corner_radius = 14.into();
        v.menu_corner_radius = 10.into();
        v.popup_shadow = egui::Shadow::NONE;
        let w = &mut v.widgets;
        for (x, fill, line, fg, r) in [
            (&mut w.noninteractive, SURFACE, DIVIDER, TEXT, 6u8),
            (&mut w.inactive, RAISED, LINE, TEXT, 8),
            (&mut w.hovered, LINE, QUIET, TEXT, 8),
            (&mut w.active, LINE, SECOND, Color32::WHITE, 8),
            (&mut w.open, LINE, LINE, TEXT, 8),
        ] {
            (x.bg_fill, x.weak_bg_fill, x.bg_stroke.color) = (fill, fill, line);
            (x.fg_stroke.color, x.corner_radius) = (fg, r.into());
        }
    });
}

/// The next number of path data at `*i`, after separators; None at a command or the end.
fn num(s: &[u8], i: &mut usize) -> Option<f32> {
    while s.get(*i).is_some_and(|c| matches!(c, b' ' | b',')) {
        *i += 1
    }
    let (a, mut dot) = (*i, false);
    if s.get(*i).is_some_and(|c| matches!(c, b'-' | b'+')) {
        *i += 1
    }
    while let Some(&c) = s.get(*i)
        && (c.is_ascii_digit() || c == b'.' && !dot)
    {
        dot |= c == b'.';
        *i += 1
    }
    std::str::from_utf8(&s[a..*i]).ok()?.parse().ok()
}

/// The polylines of SVG path data, and whether each is closed: M L H V C A Z, absolute and relative; arcs circular and
/// unrotated, as the design's icons draw them.
fn lines(d: &str) -> Vec<(Vec<Pos2>, bool)> {
    let (s, mut out) = (d.as_bytes(), vec![]);
    let (mut i, mut cmd) = (0, b'M');
    let (mut cur, mut start, mut pts) = (Pos2::ZERO, Pos2::ZERO, vec![]);
    let mut flush = |pts: &mut Vec<Pos2>, closed| {
        if !pts.is_empty() {
            out.push((std::mem::take(pts), closed))
        }
    };
    'path: loop {
        while s.get(i) == Some(&b' ') {
            i += 1
        }
        let Some(&ch) = s.get(i) else { break };
        if ch.is_ascii_alphabetic() {
            i += 1;
            cmd = ch;
            if ch.eq_ignore_ascii_case(&b'z') {
                // closed_line draws the side back to the start
                if pts.len() > 1 && pts.last() == Some(&start) {
                    pts.pop();
                }
                flush(&mut pts, true);
                cur = start;
            }
            continue;
        }
        let up = cmd.to_ascii_uppercase();
        let k = match up {
            b'M' | b'L' => 2,
            b'H' | b'V' => 1,
            b'C' => 6,
            b'A' => 7,
            _ => break,
        };
        let mut a = [0.0; 7];
        for x in &mut a[..k] {
            let Some(v) = num(s, &mut i) else {
                break 'path;
            };
            *x = v
        }
        let o = match cmd.is_ascii_lowercase() {
            true => cur.to_vec2(),
            false => Vec2::ZERO,
        };
        let at = |j: usize| pos2(a[j], a[j + 1]) + o;
        match up {
            b'M' => {
                flush(&mut pts, false);
                (cur, start) = (at(0), at(0));
                pts.push(cur);
                // more pairs after a move are lines
                cmd = if cmd == b'm' { b'l' } else { b'L' };
            }
            b'L' => {
                cur = at(0);
                pts.push(cur)
            }
            b'H' => {
                cur.x = a[0] + o.x;
                pts.push(cur)
            }
            b'V' => {
                cur.y = a[0] + o.y;
                pts.push(cur)
            }
            b'C' => {
                let [p0, p1, p2, p3] = [cur, at(0), at(2), at(4)].map(|q| q.to_vec2());
                for j in 1..=8 {
                    let (t, u) = (j as f32 / 8.0, 1.0 - j as f32 / 8.0);
                    let q = p0 * (u * u * u)
                        + p1 * (3.0 * u * u * t)
                        + p2 * (3.0 * u * t * t)
                        + p3 * (t * t * t);
                    pts.push(q.to_pos2());
                }
                cur = at(4);
            }
            _ => {
                // the centre from the endpoints (SVG's implementation notes, B.2.4, for a circle)
                let (e, sweep) = (at(5), a[4] != 0.0);
                let h = (e - cur) / 2.0;
                let d = h.length().max(1e-6);
                let r = a[0].max(d);
                let side = if (a[3] != 0.0) == sweep { -1.0 } else { 1.0 };
                let m = cur + h + vec2(-h.y, h.x) * (side * (r * r - d * d).sqrt() / d);
                let a0 = (cur - m).angle();
                let mut da = (e - m).angle() - a0;
                if sweep && da < 0.0 {
                    da += std::f32::consts::TAU
                } else if !sweep && da > 0.0 {
                    da -= std::f32::consts::TAU
                }
                // 15° steps
                let n = (da.abs() / (std::f32::consts::PI / 12.0)).ceil().max(1.0);
                for j in 1..=n as usize {
                    let t = a0 + da * j as f32 / n;
                    pts.push(m + vec2(t.cos(), t.sin()) * r);
                }
                cur = e;
            }
        }
    }
    flush(&mut pts, false);
    out
}

/// Draws a stroke icon of the design (SVG path data `d` on a 24 × 24 grid) into the square `r`, `w` wide on that grid,
/// with round caps.
pub fn icon(p: &egui::Painter, r: egui::Rect, d: &str, w: f32, c: Color32) {
    let k = r.width() / 24.0;
    let stroke = Stroke::new(w * k, c);
    for (v, closed) in lines(d) {
        let v: Vec<Pos2> = v.into_iter().map(|q| r.min + q.to_vec2() * k).collect();
        if !closed {
            for q in [v[0], v[v.len() - 1]] {
                p.circle_filled(q, stroke.width / 2.0, c);
            }
        }
        p.add(match closed {
            true => egui::Shape::closed_line(v, stroke),
            false => egui::Shape::line(v, stroke),
        });
    }
}

/// A button of the design: `d`'s icon (if any) and `s`; amber when `main` (one per view), danger outlined when `bad`;
/// `w`: its width (none: its content's).
pub fn btn(
    ui: &mut egui::Ui,
    d: Option<&str>,
    s: &str,
    main: bool,
    bad: bool,
    w: Option<f32>,
    on: bool,
) -> egui::Response {
    let (f, s) = (if main { semibold(13.0) } else { medium(13.0) }, t(s));
    let (fg, fill, line) = match (main, bad, on) {
        (_, _, false) => (OFF, RAISED, LINE),
        (true, ..) => (INK, AMBER, AMBER),
        (_, true, _) => (
            DANGER,
            egui::Color32::TRANSPARENT,
            egui::Color32::from_rgb(0x3A, 0x2A, 0x2A),
        ),
        _ => (TEXT, RAISED, LINE),
    };
    let g = ui.painter().layout_no_wrap(s.into(), f, fg);
    let iw = if d.is_some() { 22.0 } else { 0.0 };
    let size = vec2(
        w.unwrap_or(g.size().x + iw + 28.0),
        if main { 38.0 } else { 34.0 },
    );
    let (r, res) = ui.allocate_exact_size(
        size,
        if on {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        },
    );
    res.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on, s));
    let p = ui.painter();
    let hot = on && (res.hovered() || res.has_focus());
    let fill = match (hot, main) {
        (true, true) => AMBER.gamma_multiply(0.9),
        (true, false) => LINE,
        _ => fill,
    };
    p.rect(r, 8.0, fill, (1.0, line), egui::StrokeKind::Inside);
    let x = r.center().x - (g.size().x + iw) / 2.0;
    if let Some(d) = d {
        icon(
            p,
            egui::Rect::from_center_size(pos2(x + 8.0, r.center().y), vec2(16.0, 16.0)),
            d,
            2.0,
            fg,
        );
    }
    p.galley(pos2(x + iw, r.center().y - g.size().y / 2.0), g, fg);
    if on {
        res.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        res
    }
}

/// A small caps heading of a group (`THIS COMPUTER`, `FILES`).
pub fn caps(ui: &mut egui::Ui, s: &str) {
    ui.label(
        egui::RichText::new(t(s).to_uppercase())
            .font(semibold(11.0))
            .color(QUIET)
            .extra_letter_spacing(0.6),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Selected text reads on its own colour (WCAG's 4.5:1), which shows on every surface under it (3:1); the picked
    /// button of a set keeps its own, and one not picked its fill.
    #[test]
    fn selected() {
        let lum = |c: Color32| {
            let f = |x: u8| {
                let x = x as f32 / 255.0;
                match x <= 0.04045 {
                    true => x / 12.92,
                    false => ((x + 0.055) / 1.055).powf(2.4),
                }
            };
            0.2126 * f(c.r()) + 0.7152 * f(c.g()) + 0.0722 * f(c.b())
        };
        let contrast = |a, b| {
            let (a, b) = (lum(a), lum(b));
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        };
        let c = contrast(TEXT, SELECTED);
        assert!(c >= 4.5, "text on it {c}");
        for x in [GROUND, PANEL, SURFACE, RAISED] {
            let c = contrast(SELECTED, x);
            assert!(c >= 3.0, "{x:?}: {c}");
        }
        let ctx = egui::Context::default();
        apply(&ctx);
        // the fills drawn behind a set of two, the first picked, in the second pass (the first has no state of them)
        let mut fills = vec![];
        for _ in 0..2 {
            let mut o = ctx.run_ui(Default::default(), |ui| {
                _ = ui.selectable_label(true, "a");
                _ = ui.button("b");
            });
            o.textures_delta.clear();
            fills = (o.shapes.iter())
                .filter_map(|s| match &s.shape {
                    egui::Shape::Rect(r) if r.fill != Color32::TRANSPARENT => Some(r.fill),
                    _ => None,
                })
                .collect();
        }
        assert_eq!(fills, [LINE, RAISED]);
        assert_eq!(ctx.global_style().visuals.selection.bg_fill, SELECTED);
    }

    /// Path data as the icons write it: numbers run together, relative commands, arcs, closed shapes.
    #[test]
    fn path() {
        let s = b"-.6.3-1 1.5v";
        let mut i = 0;
        let v: Vec<f32> = std::iter::from_fn(|| num(s, &mut i)).collect();
        assert_eq!((v, i), (vec![-0.6, 0.3, -1.0, 1.5], 11));
        // the help icon's hook: from (9.6, 9.2) over the top, a circle round (12.10, 9.17) of radius 2.5, to (13, 11.5)
        let l = lines("M9.6 9.2a2.5 2.5 0 1 1 3.4 2.3");
        let top = l[0].0.iter().map(|q| q.y).fold(f32::MAX, f32::min);
        assert!((top - 6.67).abs() < 0.05, "{top}");
        assert!((*l[0].0.last().unwrap() - pos2(13.0, 11.5)).length() < 1e-3);
        // the Library icon: four closed squares of four corners each
        let l = lines("M4 4h6v6H4z M14 4h6v6h-6z M4 14h6v6H4z M14 14h6v6h-6z");
        assert_eq!(l.len(), 4);
        assert!(l.iter().all(|(v, c)| *c && v.len() == 4));
        assert_eq!(l[3].0[2], pos2(20.0, 20.0));
        // the help icon's dot: an open line 0.2 long
        assert_eq!(
            lines("M12 16.8v.2"),
            vec![(vec![pos2(12.0, 16.8), pos2(12.0, 17.0)], false)]
        );
    }
}
