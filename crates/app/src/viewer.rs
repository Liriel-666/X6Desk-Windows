//! The Viewer, the Library's open item in the redesign: what the player, the photo viewer and the plain-video viewer
//! share. One side panel of sections, the first the View: the lens presets, what Dewarp does, the zoom and the whole
//! sphere. Under the picture the seek bar (the highlight marks white on a halo, the tracking band under it) and the
//! transport row; over it the chips (view, seam, stabilisation), the hint, yaw and pitch, the Dewarp button. And the
//! Darkroom's controls they are made of: switch, segmented choice, slider, quiet buttons. Their labels and tips are
//! source text, looked up here (`l10n`).

use crate::{
    l10n::t,
    player::{Eye, Lens, MARK},
    theme::*,
};
use eframe::egui::{self, Align2, FontId, Rect, Response, Role, Sense, Ui, WidgetInfo, pos2, vec2};
use stitch::View;

/// The design's icons (24 × 24 grid).
pub const GRAB: &str = "M4 8a2 2 0 0 1 2-2h2l1.5-2h5L16 6h2a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2z M12 9a3.5 3.5 0 1 0 0 7a3.5 3.5 0 1 0 0-7z";
pub const ADD: &str = "M3 6h18 M3 12h11 M3 18h11 M18 13v8 M14 17h8";
pub const EXPORT: &str = "M12 15V4 M7.5 8.5L12 4l4.5 4.5 M5 14v4a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2v-4";
pub const PREV: &str = "M7 5v14 M18 6l-8 6 8 6z";
pub const NEXT: &str = "M17 5v14 M6 6l8 6-8 6z";
pub const LOOP: &str =
    "M17 3l3 3-3 3 M4 11V9a3 3 0 0 1 3-3h13 M7 21l-3-3 3-3 M20 13v2a3 3 0 0 1-3 3H4";
pub const PICK: &str = "M12 5a7 7 0 1 0 0 14a7 7 0 1 0 0-14z M12 2v4 M12 18v4 M2 12h4 M18 12h4";
pub const WAND: &str = "M5 19L15 9 M14 5l1-2 1 2 2 1-2 1-1 2-1-2-2-1z M19 12l.6-1.2L21 10l-1.4-.6L19 8l-.6 1.4L17 10l1.4.8z";
const VOLUME: &str = "M4 9.5h3.5L12 6v12l-4.5-3.5H4z M16 9a4 4 0 0 1 0 6";
const FULL: &str = "M4 9V4h5 M20 9V4h-5 M4 15v5h5 M20 15v5h-5";
const DEWARP: &str = "M3 8.5c5.5-3.5 12.5-3.5 18 0 M3 16.5h18 M12 11v3 M10 12.5l2 2 2-2";

/// `0:21.86`.
pub fn mmss(t: f64) -> String {
    format!("{}:{:05.2}", (t / 60.0) as u32, t % 60.0)
}

/// The side panel at the right, full height under the bar, scrolling; its sections go in `add`.
pub fn side(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    // Keep the controls column inside the window and leave room for the picture on narrower layouts.
    let available = ui.available_width();
    let w = (available * 0.30).clamp(220.0, 300.0).min(available * 0.45);
    egui::Panel::right("viewer side")
        .resizable(false)
        .exact_size(w)
        .frame(egui::Frame::new().fill(PANEL))
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    add(ui)
                })
        });
}

/// The seek area's frame under the picture.
pub fn under() -> egui::Frame {
    egui::Frame::new().fill(PANEL).inner_margin(egui::Margin {
        left: 20,
        right: 20,
        top: 12,
        bottom: 14,
    })
}

/// A section of the side panel: `add`'s content 16 in, a divider under it unless it is the `last`.
pub fn section(ui: &mut Ui, last: bool, add: impl FnOnce(&mut Ui)) {
    let r = egui::Frame::new()
        .inner_margin(egui::Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 10.0;
            add(ui)
        })
        .response
        .rect;
    if !last {
        ui.painter().hline(r.x_range(), r.bottom(), (1.0, DIVIDER));
    }
}

/// Wrapped text: `s` in colour `c`, `size` points.
pub fn text(ui: &mut Ui, s: &str, size: f32, c: egui::Color32) {
    ui.add(egui::Label::new(egui::RichText::new(t(s)).size(size).color(c)).wrap());
}

/// The design's switch, 36 × 20: amber with the knob at the right while `on`; `ok`: usable.
pub fn switch(ui: &mut Ui, on: bool, ok: bool, label: &str) -> Response {
    let s = if ok { Sense::click() } else { Sense::hover() };
    let (r, res) = ui.allocate_exact_size(vec2(36.0, 20.0), s);
    res.widget_info(|| WidgetInfo::selected(Role::Switch, ok, on, t(label)));
    let (p, a) = (ui.painter(), if ok { 1.0 } else { 0.4 });
    p.rect_filled(r, 10.0, if on { AMBER } else { LINE }.gamma_multiply(a));
    let x = if on {
        r.right() - 10.0
    } else {
        r.left() + 10.0
    };
    let k = if on { INK } else { SECOND };
    p.circle_filled(pos2(x, r.center().y), 8.0, k.gamma_multiply(a));
    match ok {
        true => res.on_hover_cursor(egui::CursorIcon::PointingHand),
        false => res,
    }
}

/// A row of the side panel: `s` and its switch at the right; true when switched.
pub fn row(ui: &mut Ui, s: &str, on: bool, tip: &str) -> bool {
    let (s, tip) = (t(s), t(tip));
    ui.horizontal(|ui| {
        ui.label(s);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            switch(ui, on, true, s).on_hover_text(tip).clicked()
        })
        .inner
    })
    .inner
}

/// The design's segmented choice: `items` in a grid `cols` wide on the surface, the picked one (`cur`) raised, `f`
/// points; the one clicked (`tips[i]`, if any, on hover).
pub fn seg(
    ui: &mut Ui,
    id: &str,
    items: &[&str],
    cur: Option<usize>,
    cols: usize,
    f: f32,
    tips: &[&str],
) -> Option<usize> {
    let (w, rows) = (ui.available_width(), items.len().div_ceil(cols));
    let gap = if rows > 1 { 4.0 } else { 2.0 };
    let h = 6.0 + rows as f32 * 30.0 + (rows - 1) as f32 * gap;
    let (r, _) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    ui.painter()
        .rect(r, 9.0, SURFACE, (1.0, LINE), egui::StrokeKind::Inside);
    let cw = (w - 6.0 - (cols - 1) as f32 * gap) / cols as f32;
    let mut hit = None;
    for (i, s) in items.iter().map(|s| t(s)).enumerate() {
        let (y, x) = ((i / cols) as f32, (i % cols) as f32);
        let c = Rect::from_min_size(
            r.min + vec2(3.0 + x * (cw + gap), 3.0 + y * (30.0 + gap)),
            vec2(cw, 30.0),
        );
        let on = cur == Some(i);
        let mut res = ui.interact(c, ui.make_persistent_id((id, i)), Sense::click());
        res.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, s));
        let hot = res.hovered() || res.has_focus();
        let p = ui.painter();
        if on || hot {
            p.rect_filled(c, 6.0, if on { LINE } else { RAISED });
        }
        let fg = if on || hot { TEXT } else { SECOND };
        p.text(c.center(), Align2::CENTER_CENTER, s, medium(f), fg);
        if let Some(tip) = tips.get(i).filter(|t| !t.is_empty()) {
            res = res.on_hover_text(t(tip));
        }
        if res.clicked() {
            hit = Some(i);
        }
    }
    hit
}

/// The design's slider in `r`: a 4-point rail, amber up to `v` (within `lo..=hi`) and an amber knob; pressed, dragged
/// or released, `v` follows the pointer (`changed`). As egui's slider it senses drags only, so a drag starts with the
/// press that moves the knob (the editor's undo steps begin there).
pub fn slide(
    ui: &mut Ui,
    r: Rect,
    id: egui::Id,
    v: &mut f32,
    lo: f32,
    hi: f32,
    ok: bool,
) -> Response {
    let s = if ok { Sense::drag() } else { Sense::hover() };
    let mut res = ui.interact(r, id, s);
    let (x0, x1, y) = (r.left() + 7.0, r.right() - 7.0, r.center().y);
    // pressed, dragged or released there (as egui's slider: a release that moves it counts)
    if ok && let Some(q) = res.interact_pointer_pos() {
        let n = lo + (hi - lo) * ((q.x - x0) / (x1 - x0)).clamp(0.0, 1.0);
        if n != *v {
            *v = n;
            res.mark_changed();
        }
    }
    let u = if hi > lo {
        ((*v - lo) / (hi - lo)).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (x, a) = (x0 + (x1 - x0) * u, if ok { 1.0 } else { 0.4 });
    let p = ui.painter();
    p.rect_filled(
        Rect::from_x_y_ranges(x0..=x1, (y - 2.0)..=(y + 2.0)),
        2.0,
        LINE,
    );
    let amber = AMBER.gamma_multiply(a);
    p.rect_filled(
        Rect::from_x_y_ranges(x0..=x, (y - 2.0)..=(y + 2.0)),
        2.0,
        amber,
    );
    p.circle_filled(pos2(x, y), 7.0, amber);
    res.widget_info(|| WidgetInfo::slider(ok, *v as f64, ""));
    res
}

/// A labelled slider of the side panel, full width: `s` and the value `shown` above it.
pub fn slider(
    ui: &mut Ui,
    s: &str,
    shown: &str,
    v: &mut f32,
    lo: f32,
    hi: f32,
    ok: bool,
) -> Response {
    let l = ui
        .horizontal(|ui| {
            let l = ui.label(egui::RichText::new(t(s)).color(if ok { SECOND } else { OFF }));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(egui::RichText::new(shown).font(mono(12.0)).color(TEXT));
            });
            l
        })
        .inner;
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
    slide(ui, r, ui.make_persistent_id(s), v, lo, hi, ok).labelled_by(l.id)
}

/// A quiet icon button, 34 square: raised while `on`.
pub fn ghost(ui: &mut Ui, d: &str, tip: &str, on: bool) -> Response {
    let tip = t(tip);
    let (r, res) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::click());
    res.widget_info(|| WidgetInfo::selected(Role::Button, true, on, tip));
    let hot = res.hovered() || res.has_focus();
    let p = ui.painter();
    if on || hot {
        p.rect_filled(r, 8.0, if on { LINE } else { SURFACE });
    }
    let c = if on || hot { TEXT } else { SECOND };
    icon(
        p,
        Rect::from_center_size(r.center(), vec2(18.0, 18.0)),
        d,
        2.0,
        c,
    );
    res.on_hover_text(tip)
}

/// A quiet button of `s` with `d`'s icon, 30 tall: raised while `on`.
pub fn quiet(ui: &mut Ui, d: Option<&str>, s: &str, on: bool) -> Response {
    let s = t(s);
    let g = ui
        .painter()
        .layout_no_wrap(s.into(), medium(12.0), egui::Color32::PLACEHOLDER);
    let iw = if d.is_some() { 22.0 } else { 0.0 };
    let (r, res) = ui.allocate_exact_size(vec2(g.size().x + iw + 20.0, 30.0), Sense::click());
    res.widget_info(|| WidgetInfo::selected(Role::Button, true, on, s));
    let hot = res.hovered() || res.has_focus();
    let p = ui.painter();
    if on || hot {
        p.rect_filled(r, 7.0, if on { LINE } else { SURFACE });
    }
    let c = if on || hot { TEXT } else { SECOND };
    if let Some(d) = d {
        let i = Rect::from_center_size(pos2(r.left() + 18.0, r.center().y), vec2(16.0, 16.0));
        icon(p, i, d, 2.0, c);
    }
    p.galley(
        pos2(r.left() + 10.0 + iw, r.center().y - g.size().y / 2.0),
        g,
        c,
    );
    res.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The play / pause button, an amber disc 40 across; true when clicked.
pub fn play(ui: &mut Ui, playing: bool) -> bool {
    let (r, res) = ui.allocate_exact_size(vec2(40.0, 40.0), Sense::click());
    let s = t(if playing { "Pause" } else { "Play" });
    res.widget_info(|| WidgetInfo::labeled(Role::Button, true, s));
    let hot = res.hovered() || res.has_focus();
    let p = ui.painter();
    p.circle_filled(
        r.center(),
        20.0,
        if hot {
            AMBER.gamma_multiply(0.9)
        } else {
            AMBER
        },
    );
    // the icon's 24 grid at 18 points
    let q = |x: f32, y: f32| r.center() + vec2(x - 12.0, y - 12.0) * 0.75;
    match playing {
        true => {
            for x in [7.0, 14.0] {
                p.rect_filled(Rect::from_two_pos(q(x, 5.5), q(x + 3.0, 18.5)), 1.0, INK);
            }
        }
        false => {
            let v = vec![q(8.0, 5.5), q(18.5, 12.0), q(8.0, 18.5)];
            p.add(egui::Shape::convex_polygon(v, INK, egui::Stroke::NONE));
        }
    }
    res.on_hover_text(t("Play / pause (Space)")).clicked()
}

/// The timecode shown and the length: `0:10.00 / 0:21.86`.
pub fn timecode(ui: &mut Ui, t: f64, end: f64) {
    let mut j = egui::text::LayoutJob::default();
    j.append(&mmss(t), 0.0, egui::TextFormat::simple(mono(13.0), TEXT));
    let b = format!(" / {}", mmss(end));
    j.append(&b, 0.0, egui::TextFormat::simple(mono(13.0), QUIET));
    ui.label(j);
}

/// `frame 300 of 655`.
pub fn frames(ui: &mut Ui, k: usize, n: usize) {
    let s = tr!("frame {k} of {n}", k, n);
    ui.label(
        egui::RichText::new(s)
            .font(FontId::monospace(12.0))
            .color(QUIET),
    );
}

/// How many highlight marks the clip has, beside a mark.
pub fn marks(ui: &mut Ui, n: usize) {
    let s = trn!(n, "{n} highlight mark", "{n} highlight marks", n);
    let g = ui
        .painter()
        .layout_no_wrap(s.clone(), FontId::proportional(12.0), QUIET);
    let (r, res) = ui.allocate_exact_size(vec2(g.size().x + 8.0, 30.0), Sense::hover());
    let p = ui.painter();
    let m = Rect::from_center_size(pos2(r.left() + 1.0, r.center().y), vec2(2.0, 12.0));
    p.rect_filled(m, 1.0, MARK);
    p.galley(
        pos2(r.left() + 8.0, r.center().y - g.size().y / 2.0),
        g,
        QUIET,
    );
    res.on_hover_text(tr!(
        "{marks}: set on the camera while recording; auto edit always keeps them",
        marks = s
    ));
}

/// The volume: its icon and a 90-point slider in one piece (a wrapping row keeps them together); true when changed.
/// Without sound, greyed.
pub fn volume(ui: &mut Ui, v: &mut f32, sound: bool) -> bool {
    let (r, res) = ui.allocate_exact_size(vec2(114.0, 30.0), Sense::hover());
    let i = Rect::from_center_size(pos2(r.left() + 8.0, r.center().y), vec2(16.0, 16.0));
    icon(
        ui.painter(),
        i,
        VOLUME,
        2.0,
        if sound { SECOND } else { OFF },
    );
    let s = Rect::from_x_y_ranges((r.left() + 24.0)..=r.right(), r.y_range());
    let c = slide(ui, s, ui.make_persistent_id("volume"), v, 0.0, 1.0, sound).changed();
    if !sound {
        res.on_hover_text(t("No audio"));
    }
    c
}

/// The window full screen, or back.
pub fn full(ui: &mut Ui) {
    let fs = ui.input(|i| i.viewport().fullscreen.unwrap_or(false));
    let tip = if fs {
        "Leave full screen"
    } else {
        "Full screen"
    };
    if ghost(ui, FULL, tip, fs).clicked() {
        ui.ctx()
            .send_viewport_cmd(egui::ViewportCommand::Fullscreen(!fs));
    }
}

/// The playback menu's button: three dots.
pub fn more(ui: &mut Ui, tip: &str) -> Response {
    let tip = t(tip);
    let (r, res) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::click());
    res.widget_info(|| WidgetInfo::labeled(Role::Button, true, tip));
    let hot = res.hovered() || res.has_focus();
    let p = ui.painter();
    if hot {
        p.rect_filled(r, 8.0, SURFACE);
    }
    for x in [-5.0, 0.0, 5.0] {
        p.circle_filled(
            r.center() + vec2(x, 0.0),
            1.6,
            if hot { TEXT } else { SECOND },
        );
    }
    res.on_hover_text(tip)
}

/// Before a wrapping row's group at the right `w` wide: the space up to it, or a new line when it doesn't fit.
pub fn right(ui: &mut Ui, w: f32) {
    let room = ui.available_size_before_wrap().x;
    match room >= w {
        true => ui.add_space(room - w),
        false => ui.end_row(),
    }
}

/// The width of a [`quiet`] button with an icon.
pub fn quiet_w(ui: &Ui, s: &str) -> f32 {
    let g = ui
        .painter()
        .layout_no_wrap(t(s).into(), medium(12.0), egui::Color32::PLACEHOLDER);
    g.size().x + 42.0
}

/// The seek bar, full width: the rail amber up to `t` of `end` (s), the highlight marks white on a halo (their times
/// on hover), the handle. The time pressed or dragged to; the rail's left end and width, for the band under it.
pub fn seek(ui: &mut Ui, t: f64, end: f64, marks: &[f64]) -> (Option<f64>, f32, f32) {
    let (r, res) =
        ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::click_and_drag());
    // the handle's ring stays inside at either end
    let (x0, w, y) = (r.left() + 10.0, r.width() - 20.0, r.center().y);
    let xs = |s: f64| x0 + w * (s / end.max(1e-6)).clamp(0.0, 1.0) as f32;
    let to = (res.interact_pointer_pos())
        .filter(|_| res.is_pointer_button_down_on() || res.dragged())
        .map(|q| end * ((q.x - x0) / w).clamp(0.0, 1.0) as f64);
    let (t, p) = (to.unwrap_or(t), ui.painter());
    let rail = |a: f32, b: f32| Rect::from_x_y_ranges(a..=b, (y - 2.0)..=(y + 2.0));
    p.rect_filled(rail(x0, x0 + w), 2.0, LINE);
    p.rect_filled(rail(x0, xs(t)), 2.0, AMBER);
    for &m in marks {
        let c = pos2(xs(m), y);
        p.rect_filled(Rect::from_center_size(c, vec2(4.0, 16.0)), 2.0, PANEL);
        p.rect_filled(Rect::from_center_size(c, vec2(2.0, 14.0)), 1.0, MARK);
    }
    p.circle_filled(pos2(xs(t), y), 10.0, AMBER.gamma_multiply(0.35));
    p.circle_filled(pos2(xs(t), y), 7.0, TEXT);
    res.widget_info(|| WidgetInfo::slider(true, t, crate::l10n::t("Seek")));
    let near = res
        .hover_pos()
        .and_then(|h| marks.iter().find(|&&m| (xs(m) - h.x).abs() <= 3.0));
    if let Some(&m) = near {
        res.on_hover_text(tr!("Highlight mark, {at}", at = mmss(m)));
    }
    (to, x0, w)
}

/// Labels over the picture from its top left corner: `chips` in a row, `lines` (wrapped) under them.
pub fn chips(p: &egui::Painter, r: Rect, chips: &[&str], lines: &[String]) {
    let mut at = r.min + vec2(16.0, 16.0);
    for s in chips {
        let g = p.layout_no_wrap(t(s).to_string(), medium(12.0), TEXT);
        let c = Rect::from_min_size(at, g.size() + vec2(18.0, 8.0));
        p.rect_filled(c, 6.0, SCRIM);
        p.galley(at + vec2(9.0, 4.0), g, TEXT);
        at.x = c.right() + 6.0;
    }
    let mut y = r.top() + 16.0 + if chips.is_empty() { 0.0 } else { 30.0 };
    for l in lines {
        let g = p.layout(
            l.clone(),
            FontId::proportional(12.0),
            TEXT,
            r.width() - 50.0,
        );
        let c = Rect::from_min_size(pos2(r.left() + 16.0, y), g.size() + vec2(18.0, 8.0));
        p.rect_filled(c, 6.0, SCRIM);
        p.galley(c.min + vec2(9.0, 4.0), g, TEXT);
        y = c.bottom() + 6.0;
    }
}

/// A short confirmation at the bottom middle of the picture `r`, as small as the chips: `s`, in the danger color
/// when `bad`, and the action `act` after it; the chip's response and whether the action was clicked.
pub fn toast(ui: &mut Ui, r: Rect, s: &str, act: Option<&str>, bad: bool) -> (Response, bool) {
    let (s, act, p) = (t(s), act.map(t), ui.painter());
    let a = act.map(|a| p.layout_no_wrap(a.into(), medium(12.0), AMBER));
    let aw = a.as_ref().map_or(0.0, |a| a.size().x + 14.0);
    let c = if bad { DANGER } else { TEXT };
    let g = p.layout(
        s.into(),
        medium(12.0),
        c,
        (r.width() - 80.0 - aw).max(120.0),
    );
    let sz = vec2(g.size().x + aw, g.size().y) + vec2(18.0, 8.0);
    let b = Align2::CENTER_BOTTOM.anchor_size(r.center_bottom() + vec2(0.0, -16.0), sz);
    let res = ui.interact(b, ui.make_persistent_id("toast"), Sense::hover());
    p.rect_filled(b, 6.0, SCRIM);
    p.galley(b.min + vec2(9.0, 4.0), g, c);
    let Some((a, act)) = a.zip(act) else {
        return (res, false);
    };
    let ar = Rect::from_min_size(pos2(b.right() - 9.0 - a.size().x, b.top() + 4.0), a.size());
    let ra = ui.interact(
        ar.expand(3.0),
        ui.make_persistent_id("toast act"),
        Sense::click(),
    );
    ra.widget_info(|| WidgetInfo::labeled(Role::Button, true, act));
    if ra.hovered() || ra.has_focus() {
        p.hline(ar.x_range(), ar.bottom(), (1.0, AMBER));
    }
    p.galley(ar.min, a, AMBER);
    let hit = ra.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
    (res, hit)
}

/// The hint at the picture's top right.
pub fn hint(p: &egui::Painter, r: Rect, s: &str) {
    let g = p.layout(
        t(s).into(),
        FontId::proportional(12.0),
        SECOND,
        r.width() / 2.0,
    );
    let c = Align2::RIGHT_TOP.anchor_size(
        r.right_top() + vec2(-16.0, 16.0),
        g.size() + vec2(18.0, 8.0),
    );
    p.rect_filled(c, 6.0, SCRIM);
    p.galley(c.min + vec2(9.0, 4.0), g, SECOND);
}

/// Yaw and pitch at the picture's bottom left: a compass of the view's direction and width (ahead up, turning
/// clockwise), the angles.
pub fn compass(p: &egui::Painter, r: Rect, v: &View) {
    let yaw = (v.yaw + 180.0).rem_euclid(360.0) - 180.0;
    let s = tr!(
        "yaw {yaw}° · pitch {pitch}°",
        yaw = format_args!("{yaw:.0}"),
        pitch = format_args!("{:.0}", v.pitch)
    );
    let g = p.layout_no_wrap(s, mono(12.0), TEXT);
    let card = Align2::LEFT_BOTTOM.anchor_size(
        r.left_bottom() + vec2(16.0, -16.0),
        vec2(g.size().x + 66.0, 52.0),
    );
    p.rect_filled(card, 10.0, SCRIM);
    let c = pos2(card.left() + 26.0, card.center().y);
    p.circle_stroke(c, 15.0, (1.5, OFF));
    if v.mode == stitch::Mode::Equirect {
        // all round
        p.circle(c, 15.0, AMBER.gamma_multiply(0.35), (1.5, AMBER));
    } else {
        let (a, h) = (v.yaw.to_radians(), (v.fov.min(120.0) / 2.0).to_radians());
        let at = |t: f32| c + vec2(t.sin(), -t.cos()) * 15.0;
        let wedge = std::iter::once(c).chain((0..=8).map(|i| at(a - h + 2.0 * h * i as f32 / 8.0)));
        p.add(egui::Shape::convex_polygon(
            wedge.collect(),
            AMBER.gamma_multiply(0.35),
            (1.5, AMBER),
        ));
    }
    p.circle_filled(c, 2.2, TEXT);
    p.galley(
        pos2(card.left() + 54.0, card.center().y - g.size().y / 2.0),
        g,
        TEXT,
    );
}

/// The Dewarp button at the picture's bottom right, for the presets it applies to (greyed on Narrow, always
/// straight); true when clicked.
pub fn dewarp(ui: &mut Ui, r: Rect, e: Eye) -> bool {
    if e.sphere || e.lens == Lens::Planet {
        return false;
    }
    let (ok, on) = (e.lens.bends(), e.lens.bends() && e.dewarp);
    let g = ui.painter().layout_no_wrap(
        t("Dewarp").into(),
        semibold(13.0),
        egui::Color32::PLACEHOLDER,
    );
    let b = Align2::RIGHT_BOTTOM.anchor_size(
        r.right_bottom() + vec2(-16.0, -16.0),
        vec2(g.size().x + 51.0, 38.0),
    );
    let res = ui.interact(
        b,
        ui.make_persistent_id("dewarp"),
        if ok { Sense::click() } else { Sense::hover() },
    );
    res.widget_info(|| WidgetInfo::selected(Role::Button, ok, on, t("Dewarp")));
    let hot = ok && (res.hovered() || res.has_focus());
    let (fg, line) = match (ok, on) {
        (false, _) => (OFF, LINE),
        (_, true) => (AMBER, AMBER.gamma_multiply(0.65)),
        _ => (
            if hot { TEXT } else { SECOND },
            if hot { QUIET } else { LINE },
        ),
    };
    let p = ui.painter();
    p.rect(b, 10.0, SCRIM, (1.0, line), egui::StrokeKind::Inside);
    let i = Rect::from_center_size(pos2(b.left() + 20.0, b.center().y), vec2(18.0, 18.0));
    icon(p, i, DEWARP, 1.9, fg);
    p.galley(
        pos2(b.left() + 37.0, b.center().y - g.size().y / 2.0),
        g,
        fg,
    );
    let tip = match ok {
        true => "Straightens the lines that bend at the edges (Wide and Linear)",
        false => "Narrow is always straight",
    };
    res.on_hover_text(t(tip)).clicked()
}

/// The View section for a 360 picture: the lens presets, what Dewarp does, the zoom, the whole sphere; true when the
/// view changed (`e` and `v` then the new ones).
pub fn view(ui: &mut Ui, e: &mut Eye, v: &mut View) -> bool {
    caps(ui, "View");
    let names = Lens::ALL.map(Lens::name);
    let mut to = *e;
    let cur = (!e.sphere).then_some(e.lens as usize);
    if let Some(i) = seg(ui, "lens", &names, cur, 2, 13.0, &[]) {
        (to.lens, to.sphere) = (Lens::ALL[i], false);
    }
    let s = "Dewarp, on the picture, straightens the lines that bend at the edges of Wide and Linear. Narrow is always \
             straight.";
    text(ui, s, 12.0, QUIET);
    // the whole sphere has no field of view to zoom (its view's is unused)
    let ([a, b], mut z) = (e.fov(), if e.sphere { 360.0 } else { v.fov });
    let zoom = slider(ui, "Zoom", &format!("{z:.0}°"), &mut z, a, b, !e.sphere).changed();
    if quiet(ui, None, "Show the whole sphere (equirect)", e.sphere)
        .on_hover_text(t(
            "The whole frame flat, 360° across and 180° high, centered where the view looks",
        ))
        .clicked()
    {
        to.sphere = !e.sphere;
    }
    if to != *e {
        (*v, *e) = (e.turn(to, v), to);
        return true;
    }
    if zoom {
        v.fov = z;
    }
    zoom
}

/// The Dewarp button's click on `e` and `v`: true when it changed them.
pub fn flip(ui: &mut Ui, r: Rect, e: &mut Eye, v: &mut View) -> bool {
    if !dewarp(ui, r, *e) {
        return false;
    }
    let to = Eye {
        dewarp: !e.dewarp,
        ..*e
    };
    (*v, *e) = (e.turn(to, v), to);
    true
}
