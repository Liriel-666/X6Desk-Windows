//! The menus as a popup of the rail's logo, on Linux and Windows (and on macOS without a bar of the table's, the test
//! hook's `menubar=off`; never with it, `menu::native`): the table's menus ([`BAR`]) as submenus but the app menu and
//! Window (File, Edit, View, Playback, Clip, Camera, Stream, Help), then the app menu's About, Settings… and Quit,
//! without macOS's own items. Titles, keys (as Help writes them, an item's first), enabled rules and the place's
//! checkmark are the table's over `menu::State`, as the bar's validation reads them, the text state the one found when
//! the popup opened.
//!
//! A click on the logo opens or closes it, F10 too (the keymap's; ↓ injected then, `menu::down`, so its first entry is
//! highlighted); never in a modal state, which closes it, as the focus going to a widget outside does. Opening it takes
//! the focus from a text field (the pointer's press does; a key or a screen reader gives it to the logo), so it keeps
//! what it found ([`Found`], the field's selection), and the focus goes back in the pass after it closed
//! ([`Popup::give_back`]): the closing pass's click, Enter or Space would take it from the field again or type into it.
//! A pick is queued with what was found and runs in that next pass, so a key it injects (Undo's, Redo's, Select All's)
//! reaches the field a pass after the focus did. The screens' plain keys wait meanwhile (`menu::busy`: the popup is
//! open, or the item picked, or the logo once Escape closed it, has the focus).
//!
//! File › Open Recent is a submenu of File's, built from the Library's recent list as published (`menu::Recent`), the
//! files, then Clear Menu.
//!
//! The test hook's press names (`press.rs`): `logo` opens it (never closes it), `menu-<menu id>` a submenu (Open
//! Recent's `menu-file.recent`), `menu-<item id>` clicks an item (a disabled one is said, `x5desk: menu: <id>:
//! disabled`; Open Recent's `menu-file.recent.<n>`, `menu-file.recent.clear`); `menu=` queues an item's names
//! ([`names`]).

use super::{
    BAR, By, Cmd, Do, Due, Found, Item, Os, RECENT, Recent, Shutter, State, checked, enabled,
    id as cmd_id, owned, selected, title,
};
use crate::{
    l10n::t,
    press,
    theme::{self, AMBER},
};
use eframe::egui::{
    self, AtomExt, Event, Id, Key as K, Role,
    accesskit::{Action, HasPopup, Toggled},
    containers::menu::{MenuState, SubMenu, SubMenuButton, menu_style},
    text::CCursorRange,
    text_edit::TextEditState,
    vec2,
};

#[cfg(test)]
mod tests;

/// The popup between passes (`App.popup`).
#[derive(Debug, Default)]
pub struct Popup {
    /// F10 in this pass's events (the keymap's): the logo opens or closes the popup as it draws
    pub f10: bool,
    /// what it found as it opened, while it is open, and what was selected in the text field then: egui drops a
    /// field's selection with its focus, and Cut, Copy and Paste picked act on it
    found: Option<Found>,
    sel: Option<CCursorRange>,
    /// closed, the focus not given back yet: what it had found
    back: Option<Found>,
    /// the logo, as last drawn; the widget with the focus as it drew
    logo: Option<Id>,
    on: Option<Id>,
}

/// The popup's id: fixed, so F10 and the hook open it.
fn id() -> Id {
    Id::unique("menus")
}

/// Whether widget `w` is outside the popup and its submenus, whose layers are the foreground's, above the rail and the
/// screens; none for one not drawn, neither in the last pass nor so far in this one.
fn outside(ctx: &egui::Context, w: Id) -> Option<bool> {
    ctx.read_response(w)
        .map(|r| r.layer_id.order != egui::Order::Foreground)
}

/// Whether `k` is a modifier key: egui has those as keys too, on Windows with themselves in their modifiers already
/// (winit sends the new modifiers first), so Ctrl alone, which stops a screen reader's speech, comes as Ctrl with a
/// key.
fn modifier(k: K) -> bool {
    matches!(
        k,
        K::ControlLeft
            | K::ControlRight
            | K::ShiftLeft
            | K::ShiftRight
            | K::AltLeft
            | K::AltRight
            | K::SuperLeft
            | K::SuperRight
    )
}

/// A screen reader's Expand and Collapse as clicks: on Windows AccessKit offers those two and no click on a widget that
/// is expanded or not (the logo and the submenus, no other of the app's), and egui acts on neither. They come only for
/// one that is not so already.
fn unfold(ctx: &egui::Context) {
    ctx.input_mut(|i| {
        for e in &mut i.events {
            if let Event::AccessKitActionRequest(r) = e
                && matches!(r.action, Action::Expand | Action::Collapse)
            {
                r.action = Action::Click
            }
        }
    })
}

/// Whether menu `m` is a submenu of the popup: not the app menu, whose items are at its foot, nor macOS's Window.
fn sub(m: &super::Menu) -> bool {
    m.id != "app" && m.items.iter().any(|i| i.cmd().is_some())
}

/// The press names that click item `id` (the hook's `menu=`), one a pass: the logo, its menu's submenu (none for the
/// foot's items), the item; File › Open Recent's (`file.recent`) opens that submenu, its items (`file.recent.<n>`,
/// `file.recent.clear`) are one level deeper, after it; none for an item that is not in the popup (macOS's own).
pub fn names(id: &str) -> Option<Vec<String>> {
    if let Some(rest) = id.strip_prefix(RECENT).and_then(|r| r.strip_prefix('.')) {
        let ok = rest == "clear" || rest.parse::<u8>().is_ok();
        let mut v = names(RECENT).filter(|_| ok)?;
        v.push(format!("menu-{id}"));
        return Some(v);
    }
    let ours = |i: &Item| i.cmd().is_some() || i.run == Do::Recent;
    let m = BAR
        .iter()
        .find(|m| m.items.iter().any(|i| i.id == id && ours(i)))?;
    let sub = sub(m).then(|| format!("menu-{}", m.id));
    let (logo, item) = ("logo".to_string(), format!("menu-{id}"));
    Some(
        [Some(logo), sub, Some(item)]
            .into_iter()
            .flatten()
            .collect(),
    )
}

impl Popup {
    /// Before the keymap reads a pass's events: a key with Cmd (Ctrl off macOS; not Ctrl alone, [`modifier`]) or
    /// another of the table's keys on `os` typed while the popup is open acts as without it: the popup closes, and
    /// [`Popup::give_back`] then gives the focus back in this pass already, so a field's own key (Ctrl+Z, Ctrl+A)
    /// reaches the field. Not a key injected for the field (`inj`, `menu::fresh`): a pick's, two passes after it, when
    /// the hook's `menu=` has opened the popup again for its next item.
    pub fn typed(&mut self, ctx: &egui::Context, os: Os, inj: &[Event]) {
        let key = |e: &Event| match e {
            Event::Cut | Event::Copy | Event::Paste(_) => true,
            Event::Key {
                key,
                pressed: true,
                modifiers: m,
                ..
            } if !modifier(*key) => {
                (m.command && !m.alt)
                    || owned(os).iter().any(|(k, _)| k.matches(e, os, By::Logical))
            }
            _ => false,
        };
        if self.found.is_some()
            && ctx.input(|i| i.events.iter().any(|e| key(e) && !inj.contains(e)))
        {
            egui::Popup::close_id(ctx, id());
            self.closed(ctx)
        }
    }

    /// Whether `w`, which has the focus, is a widget outside the popup, the logo not counted.
    fn away(&self, ctx: &egui::Context, w: Option<Id>) -> bool {
        w != self.logo && w.and_then(|w| outside(ctx, w)) == Some(true)
    }

    /// The popup closed: the focus goes back at the next [`Popup::give_back`]. Until then an arrow of this pass (F10's
    /// ↓, when the next key came a pass after it) moves it nowhere: egui would go on to the widget below the logo, or
    /// below the field that [`Popup::typed`] gives it back to at once. A widget outside that has it already keeps its
    /// keys (a second Tab). With the focus on nothing (Escape took it at the start of the pass; a click opened the
    /// popup) the logo has it until then, as the entry has that Enter or F10 closes the popup from, so this pass's
    /// other keys, typed in the popup or for the field, are no screen's (`menu::busy`).
    fn closed(&mut self, ctx: &egui::Context) {
        self.back = self.found.take();
        let now = ctx.memory(|m| m.focused());
        if !self.away(ctx, now) {
            ctx.memory_mut(|m| {
                m.move_focus(egui::FocusDirection::None);
                if let (None, Some(logo)) = (now, self.logo) {
                    m.request_focus(logo)
                }
            })
        }
        ctx.request_repaint()
    }

    /// At the start of the pass after the popup closed, before the keymap: the focus goes back to the widget that had
    /// it when the popup opened, unless another one outside the popup has it now (a field the closing click was in,
    /// from its press on), not the logo or an entry (the one picked). Nothing had it, or what had it was not drawn in
    /// the last pass (the closing click showed another place): those give it up. A text field gets its selection back
    /// too. What was found, when it went back: the text state is the field's again.
    pub fn give_back(&mut self, ctx: &egui::Context) -> Option<Found> {
        let f = self.back.take()?;
        let now = ctx.memory(|m| m.focused());
        if self.away(ctx, now) {
            return None;
        }
        let focus = f.focus.filter(|w| outside(ctx, *w).is_some());
        ctx.memory_mut(|m| match (focus, now) {
            (Some(w), _) => m.request_focus(w),
            (None, Some(w)) => m.surrender_focus(w),
            (None, None) => {}
        });
        let w = focus?;
        if let Some(mut s) = TextEditState::load(ctx, w) {
            s.cursor.set_char_range(self.sel);
            s.store(ctx, w)
        }
        Some(f)
    }

    /// Draws the logo (`logo`, given whether the popup is open) and the popup while it is open, the menus in state `s`
    /// (as the last pass published it) on `os`, Open Recent's entries `recents` (as published with it); the item
    /// picked. `hook`: the test hook's press names are looked for, its lines said.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        s: &State,
        os: Os,
        hook: bool,
        recents: &[Recent],
        logo: impl FnOnce(&mut egui::Ui, bool) -> egui::Response,
    ) -> Option<Due> {
        let ctx = ui.ctx().clone();
        unfold(&ctx);
        // what has the focus, and whether that is a text field, now (the state published is the last pass's)
        let (focus, text) = (ctx.memory(|m| m.focused()), ctx.text_edit_focused());
        let moved = std::mem::replace(&mut self.on, focus) != focus;
        let was = egui::Popup::is_id_open(&ctx, id());
        let res = logo(ui, was);
        self.logo = Some(res.id);
        // open, the focus gone to a widget outside (a press into a text field, though a drag there is no click outside;
        // Tab past the last entry): closed, its items being the found widget's
        let left = was && moved && self.away(&ctx, focus);
        let f10 = std::mem::take(&mut self.f10);
        let toggle = f10 || res.clicked() || left;
        // the hook's press opens, and leaves an open one open
        let pressed = hook && !s.modal && press::hit("logo");
        let open = !s.modal && if was { !toggle } else { toggle || pressed };
        if open && !was {
            self.found = Some(Found {
                focus,
                text,
                // a label's selection as it is now: the click on the logo took it away
                copy: text || selected(&ctx),
            });
            let field = focus.and_then(|w| TextEditState::load(&ctx, w));
            self.sel = field.and_then(|s| s.cursor.char_range());
            // opened by a key or a screen reader the logo has the focus, from which the arrows enter the menu (the
            // pointer's press has taken it from a text field)
            if f10 || (res.clicked() && !res.clicked_by(egui::PointerButton::Primary)) {
                res.request_focus()
            }
            if f10 {
                super::down(&ctx, hook)
            }
            // an arrow typed in this pass already would move it on to a widget outside, which closes the popup again
            ctx.memory_mut(|m| m.move_focus(egui::FocusDirection::None))
        }
        let found = self.found;
        let s = found.map_or(*s, |f| f.over(*s));
        let cmd = egui::Popup::menu(&res)
            .id(id())
            .open_memory((open != was).then_some(egui::SetOpenCommand::Bool(open)))
            .align(egui::RectAlign::RIGHT_START)
            // beside the rail
            .gap(20.0)
            .accessible_name(t("Menu"))
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .style(style)
            .show(|ui| scroll(ui, |ui| menus(ui, &s, os, hook, recents)))
            .and_then(|r| r.inner);
        let open = egui::Popup::is_id_open(&ctx, id());
        if !open && self.found.is_some() {
            self.closed(&ctx)
        }
        ctx.accesskit_node_builder(res.id, |n| {
            n.set_has_popup(HasPopup::Menu);
            n.set_expanded(open)
        });
        cmd.map(|cmd| Due { cmd, found })
    }
}

/// The popup's look, its submenus' too: the app's menus', its rows closer and never wrapped (the scroll area rounds its
/// width, which the widest row fills).
fn style(s: &mut egui::Style) {
    menu_style(s);
    s.wrap_mode = Some(egui::TextWrapMode::Extend);
    s.spacing.item_spacing.y = 1.0;
    s.spacing.interact_size.y = 26.0;
    s.spacing.button_padding = vec2(8.0, 3.0);
}

/// A menu's content, scrolling in a window lower than it.
fn scroll<R>(ui: &mut egui::Ui, f: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let edge = egui::Frame::popup(ui.style()).total_margin().sum().y;
    let h = ui.ctx().content_rect().height() - edge;
    egui::ScrollArea::vertical().max_height(h).show(ui, f).inner
}

/// The popup's content: a submenu per menu, the app menu's items at the foot; the command picked.
fn menus(ui: &mut egui::Ui, s: &State, os: Os, hook: bool, recents: &[Recent]) -> Option<Cmd> {
    let mut got = None;
    for m in BAR.iter().filter(|m| sub(m)) {
        // a column for the place's checkmark
        let marks = (m.items.iter()).any(|i| place(i));
        let rows = |ui: &mut egui::Ui| {
            let draw = |ui: &mut egui::Ui, i: &Item| match i.run {
                Do::Recent => recent(ui, i, s, hook, recents),
                _ => row(ui, i, s, os, marks, hook),
            };
            (m.items.iter()).fold(None, |got, i| got.or(draw(ui, i)))
        };
        got = got.or(submenu(ui, t(m.title), m.id, hook, rows))
    }
    ui.separator();
    for i in BAR[0].items.iter().filter(|i| i.cmd().is_some()) {
        if i.run == Do::Quit {
            ui.separator();
        }
        got = got.or(row(ui, i, s, os, false, hook))
    }
    got
}

/// A submenu titled `title`, the test hook's press name `menu-<id>` opening it, its content `rows` (scrolling in a
/// window lower than it); the command picked in it.
fn submenu(
    ui: &mut egui::Ui,
    title: &str,
    id: &str,
    hook: bool,
    rows: impl FnOnce(&mut egui::Ui) -> Option<Cmd>,
) -> Option<Cmd> {
    let (res, r) = SubMenuButton::new(title).ui(ui, |ui| scroll(ui, rows));
    let sub = SubMenu::id_from_widget_id(res.id);
    // the hook's press: open as on a click, but whatever the pointer is over
    if hook && press::hit(&format!("menu-{id}")) {
        MenuState::mark_shown(ui.ctx(), sub);
        MenuState::from_ui(ui, |x, _| x.open_item = Some(sub))
    }
    if res.gained_focus() {
        res.scroll_to_me(None)
    }
    ui.ctx().accesskit_node_builder(res.id, |n| {
        n.set_role(Role::MenuItem);
        n.set_has_popup(HasPopup::Menu);
        n.set_expanded(r.is_some())
    });
    r.and_then(|r| r.inner)
}

/// File › Open Recent (`i`) as a submenu of its own: the recent files `recents`, newest first, each titled by its name
/// ([`super::recent_titles`]; off while it is gone), a separator, then Clear Menu (off with no file); the item picked,
/// a file's with the mark of the file it showed. Press names `menu-file.recent`, `menu-file.recent.<n>` and
/// `menu-file.recent.clear`.
fn recent(ui: &mut egui::Ui, i: &Item, s: &State, hook: bool, recents: &[Recent]) -> Option<Cmd> {
    let rows = |ui: &mut egui::Ui| {
        let titles = super::recent_titles(recents);
        let files = (recents.iter().zip(titles).enumerate())
            .map(|(n, (r, t))| (Cmd::Recent(n as u8, super::mark(&r.path)), t, r.there));
        let mut got = None;
        for (c, title, there) in files {
            got = got.or(entry(ui, c, &title, enabled(c, s) && there, hook))
        }
        if !recents.is_empty() {
            ui.separator();
        }
        let clear = Cmd::ClearRecents;
        got.or(entry(ui, clear, t("Clear Menu"), enabled(clear, s), hook))
    };
    submenu(ui, t(i.title), i.id, hook, rows)
}

/// An Open Recent entry: command `c` titled `title`, enabled (`on`) or not, no key; `c` once picked.
fn entry(ui: &mut egui::Ui, c: Cmd, title: &str, on: bool, hook: bool) -> Option<Cmd> {
    let res = ui.add_enabled(on, egui::Button::new(title));
    ui.ctx().accesskit_node_builder(res.id, |n| {
        n.set_role(Role::MenuItem);
        n.set_label(title)
    });
    if res.gained_focus() {
        res.scroll_to_me(None)
    }
    picked(ui, &res, &cmd_id(c), on, hook).then_some(c)
}

/// Whether item `id` drawn as `res`, enabled (`on`) or not, was picked: clicked, or the test hook's press name
/// `menu-<id>` (a disabled one's said, `x5desk: menu: <id>: disabled`, the popup left open); the popup closed then.
fn picked(ui: &egui::Ui, res: &egui::Response, id: &str, on: bool, hook: bool) -> bool {
    let hit = hook && press::hit(&format!("menu-{id}"));
    if hit && !on {
        eprintln!("x5desk: menu: {id}: disabled")
    }
    let p = on && (hit || res.clicked());
    if p {
        ui.close()
    }
    p
}

/// Whether item `i` is a place of the rail's.
fn place(i: &Item) -> bool {
    matches!(i.run, Do::App(Cmd::Place(_)))
}

/// The shutter's item as pass `pass` drew it: the state its title said ([`Shutter::code`]), and while the mouse button
/// is down on it the one it said when that went down.
#[derive(Clone, Copy)]
struct Seen {
    pass: u64,
    title: u8,
    held: Option<u8>,
}

/// The state a pick of the shutter's item `res` in this pass, which draws it as `now`, stands for, as the user saw it:
/// its title's when the mouse button went down on it, for a key or the hook's press the last pass's. So a click on Stop
/// Recording whose recording ends by itself before the release starts no new one (`capture::menu_press` drops it).
fn seen(ui: &egui::Ui, res: &egui::Response, now: u8) -> u8 {
    let pass = ui.ctx().cumulative_pass_nr();
    ui.data_mut(|d| {
        let last = d.get_temp::<Seen>(res.id);
        let want = (last.filter(|s| s.pass + 1 == pass)).map_or(now, |s| s.held.unwrap_or(s.title));
        let s = Seen {
            pass,
            title: now,
            held: res.is_pointer_button_down_on().then_some(want),
        };
        d.insert_temp(res.id, s);
        want
    })
}

/// Item `i` as a row: its title, its first key, the place's checkmark (`marks`: its column); its command once picked,
/// the shutter's with the state its title showed ([`seen`]).
fn row(ui: &mut egui::Ui, i: &Item, s: &State, os: Os, marks: bool, hook: bool) -> Option<Cmd> {
    if i.run == Do::Sep {
        ui.separator();
        return None;
    }
    let cmd = match i.cmd()? {
        Cmd::Shutter(_) => Cmd::Shutter(s.shutter.map_or(0, Shutter::code)),
        c => c,
    };
    let (on, name) = (enabled(cmd, s), t(title(i, s)));
    let key = i.keys.on(os).map(|k| k.text(os));
    let mut b = match marks {
        true => egui::Button::new((egui::Atom::default().atom_size(vec2(14.0, 0.0)), name)),
        false => egui::Button::new(name),
    };
    if let Some(k) = &key {
        // apart from the longest title too
        b = b.right_text(egui::Atom::default().atom_size(vec2(16.0, 0.0)));
        b = b.shortcut_text(k)
    }
    let res = ui.add_enabled(on, b);
    if checked(i, s) {
        let r = egui::Rect::from_center_size(
            res.rect.left_center() + vec2(15.0, 0.0),
            vec2(14.0, 14.0),
        );
        theme::icon(ui.painter(), r, TICK, 2.0, AMBER)
    }
    ui.ctx().accesskit_node_builder(res.id, |n| {
        n.set_role(match place(i) {
            true => Role::MenuItemRadio,
            false => Role::MenuItem,
        });
        n.set_label(name);
        if let Some(k) = &key {
            n.set_keyboard_shortcut(k.as_str())
        }
        if place(i) {
            n.set_toggled(Toggled::from(checked(i, s)))
        }
    });
    if res.gained_focus() {
        res.scroll_to_me(None)
    }
    let cmd = match cmd {
        Cmd::Shutter(now) => Cmd::Shutter(seen(ui, &res, now)),
        c => c,
    };
    picked(ui, &res, i.id, on, hook).then_some(cmd)
}

const TICK: &str = "M5 12.5l4.5 4.5L19 7.5";
