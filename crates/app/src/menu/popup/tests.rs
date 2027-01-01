//! The logo's popup in passes as `App::ui` runs them, real events and the injected ones included: its content against
//! the table, its presses by name, F10, the picks with a text field's focus, the focus given back, the screens' keys.

use super::{Popup, names};
use crate::menu::{self, *};
use crate::{Tab, press};
use eframe::egui::{self, Event, Id, Key as K, Modifiers, Pos2, Role, accesskit, vec2};

/// The window in small: the popup's passes as `App::ui` runs them (the hook's press, a key typed while it is open, the
/// focus given back, the keymap, the commands queued, the logo with the popup, another place under it, then the
/// screen), over a screen of two single-line text fields and the screens' plain keys; the menus' events handed to it as
/// eframe's raw-input hook does.
struct Rig {
    ctx: egui::Context,
    now: f64,
    /// the window's height: under the rail's full one the logo is the small one
    high: f32,
    os: Os,
    popup: Popup,
    /// the state published last; what the next pass ends with, but for the text state, which egui says
    menu: State,
    ends: State,
    due: Vec<Due>,
    /// what ran: each command with the state it ran against
    ran: Vec<(Cmd, State)>,
    fields: [String; 2],
    /// the rail's other place was clicked: the screen has no fields from then on, in that pass already
    gone: bool,
    /// egui asked for another pass at once
    again: bool,
    /// the screens' plain keys that acted
    acted: Vec<String>,
    /// a clipboard event for the next pass (eframe's answer to a request); what was copied
    clip: Vec<Event>,
    copied: String,
    /// the last pass's menu entries and the logo's, as AccessKit has them, from the top
    nodes: Vec<(accesskit::NodeId, accesskit::Node)>,
    /// the last pass's labels (a tooltip's text is one)
    texts: Vec<String>,
    /// File › Open Recent's entries as published
    recents: Vec<Recent>,
}

/// Whether `ctx` has text to copy, as `App::menu_state` asks.
fn copies(ctx: &egui::Context) -> bool {
    ctx.text_edit_focused() || selected(ctx)
}

/// The text fields' ids.
fn field(i: usize) -> Id {
    Id::unique(["field a", "field b"][i])
}

/// The middle of text field `i`'s line, right of its text's start.
fn line(i: usize) -> Pos2 {
    egui::pos2(760.0, 418.0 + 36.0 * i as f32)
}

/// The rail's other place.
const PLACE: Pos2 = egui::pos2(38.0, 600.0);

/// A press of `key` with `m`, as egui-winit sends it.
fn down(key: K, m: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: Some(key),
        pressed: true,
        repeat: false,
        modifiers: m,
    }
}

/// Ctrl, as egui-winit sends it off macOS; Cmd on macOS.
fn ctrl(os: Os) -> Modifiers {
    match os {
        Os::Mac => Modifiers::MAC_CMD | Modifiers::COMMAND,
        _ => Modifiers::CTRL | Modifiers::COMMAND,
    }
}

impl Rig {
    fn new(os: Os, s: State) -> Rig {
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        ctx.enable_accesskit();
        let mut r = Rig {
            ctx,
            now: 0.0,
            high: 800.0,
            os,
            popup: Popup::default(),
            menu: s,
            ends: s,
            due: vec![],
            ran: vec![],
            fields: Default::default(),
            gone: false,
            again: false,
            acted: vec![],
            clip: vec![],
            copied: String::new(),
            nodes: vec![],
            texts: vec![],
            recents: vec![],
        };
        // what another test left queued (a ↓ waits for a pass's input, whatever the rest says)
        while !r.raw(vec![]).events.is_empty() | menu::seen() {}
        menu::fresh();
        r.idle(0.1);
        r
    }

    /// A pass's input: `events`, then what was injected, as eframe's hook adds it.
    fn raw(&mut self, events: Vec<Event>) -> egui::RawInput {
        let mut raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                Pos2::ZERO,
                vec2(1200.0, self.high),
            )),
            time: Some(self.now),
            focused: true,
            events: std::mem::take(&mut self.clip),
            ..Default::default()
        };
        raw.events.extend(events);
        menu::drain(&mut raw);
        raw
    }

    /// A frame with `events`, the keys pressed in it released again; the popup's pick in it, if any.
    fn pass(&mut self, mut events: Vec<Event>) -> Option<Due> {
        let mut up = events.clone();
        up.retain_mut(|e| match e {
            Event::Key { pressed, .. } => std::mem::replace(pressed, false),
            _ => false,
        });
        events.extend(up);
        self.frame(events)
    }

    /// A frame with `events` as they are.
    fn frame(&mut self, events: Vec<Event>) -> Option<Due> {
        self.now += 0.02;
        let raw = self.raw(events);
        let ctx = self.ctx.clone();
        let mut got = None;
        let mut out = ctx.run_ui(raw, |ui| {
            let ctx = ui.ctx().clone();
            press::begin(&ctx);
            menu::seen();
            let inj = menu::fresh();
            self.popup.typed(&ctx, self.os, &inj);
            if let Some(f) = self.popup.give_back(&ctx) {
                self.menu = f.over(self.menu)
            }
            let k = menu::keymap(&ctx, &self.menu, false, self.os, inj);
            let due = |cmd| Due { cmd, found: None };
            self.due.extend(k.cmds.into_iter().map(due));
            self.popup.f10 = k.f10;
            for d in std::mem::take(&mut self.due) {
                let s = d.state(State {
                    text: ctx.text_edit_focused(),
                    copy: copies(&ctx),
                    ..self.ends
                });
                assert!(enabled(d.cmd, &s), "{d:?} {s:?}");
                if s.text || d.cmd == Cmd::Copy {
                    run::hand(&ctx, d.cmd)
                }
                self.ran.push((d.cmd, s))
            }
            let s = self.menu;
            let full = self.high >= crate::FULL;
            let d = self
                .popup
                .show(ui, &s, self.os, true, &self.recents, |ui, open| {
                    crate::logo(ui, full, Some(open))
                });
            self.due.extend(d);
            got = got.or(d);
            let at = egui::Rect::from_center_size(PLACE, vec2(60.0, 56.0));
            let place = ui.interact(at, Id::unique("place"), egui::Sense::click());
            self.gone |= place.clicked();
            // the screen, drawn after the rail
            let busy = menu::busy(&ctx);
            let keys = ui.input(|i| {
                (
                    crate::editor::keys(i, busy),
                    crate::player::keys(i, busy),
                    crate::movie::keys(i, busy),
                )
            });
            if keys != Default::default() {
                self.acted.push(format!("{keys:?}"))
            }
            let at = egui::Rect::from_min_size(egui::pos2(700.0, 400.0), vec2(300.0, 200.0));
            ui.scope_builder(egui::UiBuilder::new().max_rect(at), |ui| {
                for (i, t) in self.fields.iter_mut().enumerate().filter(|_| !self.gone) {
                    ui.add(egui::TextEdit::singleline(t).id(field(i)));
                }
                ui.add(egui::Label::new("label").selectable(true))
            });
            press::end();
            self.menu = State {
                text: ctx.text_edit_focused(),
                copy: copies(&ctx),
                ..self.ends
            }
        });
        out.textures_delta.clear();
        self.again = out.viewport_output[&egui::ViewportId::ROOT]
            .repaint_delay
            .is_zero();
        for c in &out.viewport_output[&egui::ViewportId::ROOT].commands {
            match c {
                egui::ViewportCommand::RequestCut => self.clip.push(Event::Cut),
                egui::ViewportCommand::RequestCopy => self.clip.push(Event::Copy),
                egui::ViewportCommand::RequestPaste => {
                    self.clip.push(Event::Paste(self.copied.clone()))
                }
                _ => {}
            }
        }
        for c in &out.platform_output.commands {
            if let egui::OutputCommand::CopyText(t) = c {
                self.copied = t.clone()
            }
        }
        let u = out
            .platform_output
            .accesskit_update
            .expect("AccessKit is on");
        self.texts = (u.nodes.iter())
            .filter(|(_, n)| n.role() == Role::Label)
            .filter_map(|(_, n)| n.value().map(String::from))
            .collect();
        let menu = [Role::MenuItem, Role::MenuItemRadio, Role::Button];
        self.nodes = (u.nodes.into_iter())
            .filter(|(_, n)| menu.contains(&n.role()))
            .collect();
        let top = |n: &accesskit::Node| n.bounds().map_or(0.0, |b| b.y0);
        self.nodes.sort_by(|a, b| top(&a.1).total_cmp(&top(&b.1)));
        got
    }

    /// Frames for `s` seconds with no input.
    fn idle(&mut self, s: f64) {
        let end = self.now + s;
        while self.now < end {
            self.pass(vec![]);
        }
    }

    /// A key pressed, then a few frames; the pick in them.
    fn key(&mut self, k: K, m: Modifiers) -> Option<Due> {
        let mut e = vec![down(k, m)];
        // Space types too, as egui-winit sends it
        if k == K::Space {
            e.push(Event::Text(" ".into()))
        }
        let d = self.pass(e);
        (0..4).fold(d, |d, _| d.or(self.pass(vec![])))
    }

    fn plain(&mut self, k: K) -> Option<Due> {
        self.key(k, Modifiers::NONE)
    }

    fn press(&mut self, pos: Pos2, pressed: bool) -> Option<Due> {
        let moved = Event::PointerMoved(pos);
        let b = Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        self.pass(vec![moved, b])
    }

    /// A click at `pos`, its press and its release in frames of their own; the pick in the release's.
    fn click(&mut self, pos: Pos2) -> Option<Due> {
        self.pass(vec![Event::PointerMoved(pos)]);
        self.press(pos, true);
        self.press(pos, false)
    }

    /// A screen reader's `action` on the entry (or the logo) named `name`, then a few frames.
    fn reader(&mut self, action: accesskit::Action, name: &str) {
        let n = self.nodes.iter().find(|n| n.1.label() == Some(name));
        let r = accesskit::ActionRequest {
            action,
            target_tree: accesskit::TreeId::ROOT,
            target_node: n.unwrap_or_else(|| panic!("no {name}")).0,
            data: None,
        };
        self.pass(vec![Event::AccessKitActionRequest(r)]);
        self.idle(0.1)
    }

    /// The menu entry named `name`, as the last frame drew it.
    fn node(&self, name: &str) -> &accesskit::Node {
        let n = self.nodes.iter().find(|n| n.1.label() == Some(name));
        &n.unwrap_or_else(|| panic!("no {name}: {:?}", self.labels()))
            .1
    }

    fn labels(&self) -> Vec<&str> {
        self.nodes.iter().filter_map(|n| n.1.label()).collect()
    }

    fn at(&self, name: &str) -> Pos2 {
        let b = self.node(name).bounds().expect("its bounds");
        let mid = |a: f64, b: f64| ((a + b) / 2.0) as f32;
        egui::pos2(mid(b.x0, b.x1), mid(b.y0, b.y1))
    }

    fn size(&self, name: &str) -> egui::Vec2 {
        let b = self.node(name).bounds().expect("its bounds");
        vec2((b.x1 - b.x0) as f32, (b.y1 - b.y0) as f32)
    }

    fn open(&self) -> bool {
        egui::Popup::is_id_open(&self.ctx, super::id())
    }

    fn focused(&self) -> Option<Id> {
        self.ctx.memory(|m| m.focused())
    }

    /// The entry with the focus, by name.
    fn on(&self) -> Option<&str> {
        let f = self.focused()?.accesskit_id();
        self.nodes.iter().find(|n| n.0 == f)?.1.label()
    }

    /// Text field `i` clicked into, then `text` typed.
    fn typing(&mut self, i: usize, text: &str) {
        self.click(line(i));
        assert_eq!(self.focused(), Some(field(i)), "field {i} clicked into");
        self.pass(vec![Event::Text(text.into())]);
        self.pass(vec![]);
        assert!(self.menu.text);
    }

    /// The mouse button pressed at the start of text field `i`, dragged over its text and released: no click.
    fn drag(&mut self, i: usize) {
        let from = egui::pos2(715.0, line(i).y);
        self.pass(vec![Event::PointerMoved(from)]);
        self.press(from, true);
        for x in [725.0, 740.0, 755.0] {
            self.pass(vec![Event::PointerMoved(egui::pos2(x, from.y))]);
        }
        self.press(line(i), false);
        assert_eq!(self.focused(), Some(field(i)), "field {i} dragged over");
    }

    /// The queued commands' names by the hook, one a frame, until all were offered; the pick.
    fn names(&mut self, n: &[&str]) -> Option<Due> {
        press::push(&self.ctx, n.iter().map(|n| n.to_string()));
        (0..n.len()).fold(None, |d, _| d.or(self.pass(vec![])))
    }
}

/// The hook's press queue and the injected keys are the process's: one of these tests at a time.
fn alone() -> std::sync::MutexGuard<'static, ()> {
    press::TESTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A state on place `tab`, with an editor's step to undo.
fn on(tab: Tab) -> State {
    State {
        tab,
        clips: true,
        undo: true,
        ..Default::default()
    }
}

/// The popup's entries on each OS against the table: a submenu a menu but the app menu and Window, each with the
/// table's items in order (titles as the state has them, the first key as Help writes it there, none in the name;
/// enabled by the rules; the place's checkmark; one line high), at the foot About, Settings… and Quit; nothing of
/// macOS's own.
#[test]
fn content() {
    let _q = alone();
    let states = [
        State::default(),
        on(Tab::Editor),
        State {
            playing: true,
            full: true,
            conn: Conn::On,
            shutter: Some(Shutter::Stop(Run::Rec)),
            rec: true,
            ..on(Tab::Camera)
        },
        State {
            text: true,
            copy: true,
            ..on(Tab::Library)
        },
    ];
    for os in [Os::Linux, Os::Windows, Os::Mac] {
        for s in states {
            let mut r = Rig::new(os, s);
            // the popup's state is the last pass's: the text state that of no field here
            r.names(&["logo"]);
            r.idle(0.1);
            let s = State {
                text: false,
                copy: false,
                ..s
            };
            assert_eq!(r.size("Menu"), vec2(40.0, 40.0));
            let heads = r.labels();
            let want = [
                "Menu",
                "File",
                "Edit",
                "View",
                "Playback",
                "Clip",
                "Camera",
                "Stream",
                "Help",
                "About x5desk",
                "Settings…",
                "Quit x5desk",
            ];
            assert_eq!(heads, want, "{os:?}");
            for m in BAR.iter().filter(|m| m.id != "window") {
                let mut entries: Vec<accesskit::Node> = vec![];
                if m.id != "app" {
                    let before = r.nodes.clone();
                    r.names(&[&format!("menu-{}", m.id)]);
                    r.idle(0.1);
                    assert!(r.node(m.title).is_expanded() == Some(true), "{}", m.id);
                    entries.extend(
                        r.nodes
                            .iter()
                            .filter(|n| before.iter().all(|b| b.0 != n.0))
                            .map(|n| n.1.clone()),
                    );
                    // the next menu's opens from a popup with no submenu
                    r.plain(K::Escape);
                    r.names(&["logo"]);
                    r.idle(0.1);
                } else {
                    let foot = ["About x5desk", "Settings…", "Quit x5desk"];
                    entries.extend(foot.map(|f| r.node(f).clone()));
                }
                let got: Vec<_> = (entries.iter())
                    .map(|n| {
                        (
                            n.role(),
                            n.label().unwrap_or_default().to_string(),
                            n.keyboard_shortcut().map(String::from),
                            !n.is_disabled(),
                            n.toggled().map(|t| t == accesskit::Toggled::True),
                        )
                    })
                    .collect();
                // Open Recent a submenu of its own, always openable (its entries are `recent`'s)
                let want: Vec<_> = (m.items.iter())
                    .filter(|i| i.run != Do::Sep && !i.mac_only)
                    .map(|i| {
                        let place = matches!(i.run, Do::App(Cmd::Place(_)));
                        (
                            if place {
                                Role::MenuItemRadio
                            } else {
                                Role::MenuItem
                            },
                            title(i, &s).to_string(),
                            i.keys.on(os).map(|k| k.text(os)),
                            i.cmd().is_none_or(|c| enabled(c, &s)),
                            place.then(|| checked(i, &s)),
                        )
                    })
                    .collect();
                assert_eq!(got, want, "{os:?} {} {:?}", m.id, s.tab);
                // a line each, the widest too
                for n in &entries {
                    let b = n.bounds().unwrap();
                    assert_eq!((b.y1 - b.y0).round(), 26.0, "{os:?} {:?}", n.label());
                }
            }
        }
    }
    // the titles the states turn, and a key off macOS, said once by hand
    let mut r = Rig::new(Os::Linux, states[2]);
    r.names(&["logo", "menu-camera"]);
    r.idle(0.1);
    assert!(!r.node("Stop Recording").is_disabled());
    assert_eq!(r.node("Stop Recording").keyboard_shortcut(), Some("Space"));
    r.names(&["menu-view"]);
    r.idle(0.1);
    assert_eq!(r.node("Exit Full Screen").keyboard_shortcut(), Some("F11"));
    r.plain(K::Escape);
}

/// In a window lower than the rail's full height the logo is the small one and opens the menus too; lower than a
/// submenu its entries scroll, the one the keys reach into view. The pointer resting on either logo shows its tooltip,
/// which says F10.
#[test]
fn low() {
    let _q = alone();
    let mut r = Rig::new(Os::Linux, on(Tab::Editor));
    for (high, size) in [(800.0, 40.0), (300.0, 32.0)] {
        r.high = high;
        r.pass(vec![Event::PointerMoved(egui::pos2(600.0, 250.0))]);
        r.idle(1.0);
        assert_eq!(r.size("Menu"), vec2(40.0, size));
        let tip = |r: &Rig| r.texts.iter().any(|t| t == "Menu (F10)");
        assert!(!tip(&r), "{high}: {:?}", r.texts);
        r.pass(vec![Event::PointerMoved(r.at("Menu"))]);
        r.idle(1.0);
        assert!(tip(&r), "{high}: {:?}", r.texts);
    }
    r.click(r.at("Menu"));
    assert!(r.open());
    r.plain(K::Escape);
    r.plain(K::F10);
    r.plain(K::ArrowDown);
    r.plain(K::ArrowDown);
    r.plain(K::ArrowRight);
    assert_eq!(r.on(), Some("Library"));
    // ↑ from the first entry: the last
    r.plain(K::ArrowUp);
    r.idle(1.0);
    assert_eq!(r.on(), Some("Enter Full Screen"));
    let b = r.node("Enter Full Screen").bounds().unwrap();
    assert!(b.y0 > 0.0 && b.y1 < 300.0, "{b:?}");
    let top = r.node("Library").bounds();
    assert!(top.is_none_or(|b| b.y0 < 0.0), "scrolled: {top:?}");
}

/// The hook's press names: each item's, its submenu first, for every item of the popup, none for macOS's own; a menu's
/// item picked in the third pass, its submenu open since the second though no pointer is over it (one resting on the
/// screen changes nothing); the foot's items with two names; the logo's name opens and never closes; a disabled item
/// runs nothing and leaves the popup open; the shutter's pick carries the state its title showed; none opens in a
/// modal state.
#[test]
fn presses() {
    let _q = alone();
    for i in items().filter(|i| i.run != Do::Sep) {
        let menu = BAR
            .iter()
            .find(|m| m.items.iter().any(|x| x.id == i.id))
            .unwrap();
        let item = format!("menu-{}", i.id);
        let want = match (i.mac_only, menu.id) {
            (true, _) => None,
            (_, "app") => Some(vec!["logo".to_string(), item]),
            (_, m) => Some(vec!["logo".into(), format!("menu-{m}"), item]),
        };
        assert_eq!(names(i.id), want, "{}", i.id);
    }
    assert_eq!(names("-"), None);
    assert_eq!(names("nope"), None);
    // Open Recent's items one level deeper, after its submenu's
    let deep = |i: &str| {
        [
            "logo",
            "menu-file",
            "menu-file.recent",
            &format!("menu-{i}"),
        ]
        .map(String::from)
    };
    for i in ["file.recent.0", "file.recent.19", "file.recent.clear"] {
        assert_eq!(names(i), Some(deep(i).to_vec()), "{i}");
    }
    for i in [
        "file.recent.",
        "file.recent.x",
        "file.recent.300",
        "file.recentx",
    ] {
        assert_eq!(names(i), None, "{i}");
    }
    let s = State {
        modified: true,
        ..on(Tab::Editor)
    };
    for pointer in [false, true] {
        let mut r = Rig::new(Os::Linux, s);
        if pointer {
            r.pass(vec![Event::PointerMoved(egui::pos2(600.0, 700.0))]);
        }
        press::push(&r.ctx, names("file.save").unwrap());
        assert_eq!((r.pass(vec![]), r.open()), (None, true), "the logo's");
        assert_eq!((r.pass(vec![]), r.open()), (None, true), "the menu's");
        let d = r.pass(vec![]).expect("the item's");
        assert_eq!(d.cmd, Cmd::Save);
        assert!(!r.open(), "a pick closes it");
        r.idle(0.1);
        assert_eq!(
            r.ran.iter().map(|r| r.0).collect::<Vec<_>>(),
            [Cmd::Save],
            "once"
        );
        // some passes between the names: the submenu stays open
        r.names(&["logo", "menu-file"]);
        r.idle(1.0);
        assert!(r.labels().contains(&"New Project"), "{:?}", r.labels());
        assert_eq!(
            r.names(&["menu-file.new"]).map(|d| d.cmd),
            Some(Cmd::NewProject)
        );
        r.idle(0.1);
        r.names(&["logo", "logo"]);
        assert!(r.open(), "the logo's name never closes it");
        assert_eq!(
            r.names(&["menu-app.settings"]).map(|d| d.cmd),
            Some(Cmd::Settings)
        );
        r.idle(0.1);
        assert_eq!(
            r.names(&["logo", "menu-edit", "menu-edit.redo"]),
            None,
            "disabled"
        );
        assert!(r.open(), "a disabled item leaves it open");
        r.plain(K::Escape);
        assert!(!r.open());
    }
    let mut r = Rig::new(
        Os::Linux,
        State {
            shutter: Some(Shutter::Start(Run::Lapse)),
            ..on(Tab::Camera)
        },
    );
    let d = r.names(&["logo", "menu-camera", "menu-camera.shutter"]);
    let want = Cmd::Shutter(Shutter::Start(Run::Lapse).code());
    assert_eq!(d.map(|d| d.cmd), Some(want));
    let mut r = Rig::new(Os::Linux, State { modal: true, ..s });
    r.names(&["logo"]);
    assert!(!r.open(), "a modal state");
}

/// The shutter's pick carries what its title said to the user: a recording that ends by itself while the mouse button
/// is down on Stop Recording, or in the pass before the Enter, leaves the pick a stop (`capture::menu_press` then drops
/// it), whatever the title says by the release; a pick once the new title was drawn is a start.
#[test]
fn shutter() {
    let _q = alone();
    let (stop, start) = (Shutter::Stop(Run::Rec), Shutter::Start(Run::Rec));
    let cmd = |s: Shutter| Some(Cmd::Shutter(s.code()));
    let new = || {
        let s = State {
            shutter: Some(stop),
            conn: Conn::On,
            ..on(Tab::Camera)
        };
        let mut r = Rig::new(Os::Linux, s);
        r.names(&["logo", "menu-camera"]);
        r.idle(0.1);
        r
    };
    // the passes between the change and the release: none, the one that publishes it, the new title's
    for n in 0..4 {
        let mut r = new();
        let at = r.at("Stop Recording");
        r.pass(vec![Event::PointerMoved(at)]);
        r.press(at, true);
        r.ends.shutter = Some(start);
        (0..n).for_each(|_| assert_eq!(r.pass(vec![]), None));
        let title = ["Stop Recording", "Start Recording"][(n > 1) as usize];
        assert!(r.labels().contains(&title), "{n}: {:?}", r.labels());
        assert_eq!(r.press(at, false).map(|d| d.cmd), cmd(stop), "{n}");
        // pressed on the new title: a start
        r.names(&["logo", "menu-camera"]);
        r.idle(0.1);
        assert_eq!(r.click(at).map(|d| d.cmd), cmd(start), "{n}: once drawn");
    }
    // a press let go elsewhere, then the item picked by its new title
    let mut r = new();
    let at = r.at("Stop Recording");
    r.pass(vec![Event::PointerMoved(at)]);
    r.press(at, true);
    r.ends.shutter = Some(start);
    r.press(r.at("Mark Highlight"), false);
    r.idle(0.1);
    assert_eq!(r.click(at).map(|d| d.cmd), cmd(start), "another press");
    // picked in the pass that draws it again, the popup opened anew: what it says then, not what it once said
    let mut r = new();
    r.plain(K::Escape);
    r.ends.shutter = Some(start);
    r.idle(0.1);
    let d = r.names(&["logo", "menu-camera", "menu-camera.shutter"]);
    assert_eq!(d.map(|d| d.cmd), cmd(start), "opened again");
    // by a key: the state published in the pass before, its title not drawn yet
    for (n, want) in [(1, stop), (2, start)] {
        let mut r = new();
        for on in ["Disconnect", "Stop Recording"] {
            r.plain(K::ArrowDown);
            assert_eq!(r.on(), Some(on));
        }
        r.ends.shutter = Some(start);
        (0..n).for_each(|_| assert_eq!(r.pass(vec![]), None));
        let d = r.pass(vec![down(K::Enter, Modifiers::NONE)]);
        assert_eq!(d.map(|d| d.cmd), cmd(want), "{n} passes before Enter");
    }
}

/// F10: the popup opens with the logo focused and its own ↓ highlights the first entry the pass after; → then Enter
/// picks File's first item. F10 again closes it, and the focus is gone from the logo where nothing had it. In a modal
/// state it opens nothing, and one that begins while the popup is open closes it. Held, it opens or closes it once. An
/// arrow in its pass already, or in that of the Enter that opens the popup, closes it not again.
#[test]
fn f10() {
    let _q = alone();
    let mut r = Rig::new(Os::Linux, on(Tab::Library));
    assert_eq!(r.focused(), None);
    r.pass(vec![down(K::F10, Modifiers::NONE)]);
    assert!(r.open() && r.focused() == r.popup.logo, "the logo focused");
    // what else is injected waits: the ↓ alone in its pass
    let raw = r.raw(vec![]);
    assert_eq!(raw.events[0], down(K::ArrowDown, Modifiers::NONE));
    assert_eq!(
        raw.events.len(),
        2,
        "pressed and released: {:?}",
        raw.events
    );
    r.pass(raw.events);
    r.pass(vec![]);
    assert_eq!(r.on(), Some("File"));
    assert_eq!(r.plain(K::ArrowRight), None);
    assert_eq!(r.on(), Some("New Project"));
    assert_eq!(r.plain(K::Enter).map(|d| d.cmd), Some(Cmd::NewProject));
    assert_eq!((r.open(), r.focused()), (false, None));
    // twice: opened, closed
    r.plain(K::F10);
    assert_eq!(r.on(), Some("File"));
    r.plain(K::F10);
    assert_eq!((r.open(), r.focused()), (false, None));
    // ← goes back to the logo, whose focus no key of the user's gave it: gone too once closed
    r.plain(K::F10);
    r.plain(K::ArrowLeft);
    assert_eq!((r.open(), r.on()), (true, Some("Menu")));
    r.plain(K::F10);
    assert_eq!((r.open(), r.focused()), (false, None));
    r.ends.modal = true;
    r.idle(0.1);
    r.plain(K::F10);
    assert_eq!((r.open(), r.focused()), (false, None), "modal");
    r.ends.modal = false;
    r.idle(0.1);
    r.plain(K::F10);
    assert!(r.open());
    r.ends.modal = true;
    r.idle(0.1);
    assert!(!r.open(), "a question closes it");
    r.ends.modal = false;
    r.idle(0.1);
    // held: its repeats (egui's, a press with no release before) neither close nor open it
    for open in [true, false] {
        for n in 0..6 {
            r.frame(vec![down(K::F10, Modifiers::NONE)]);
            assert_eq!(r.open(), open, "press {n}");
            r.frame(vec![]);
        }
        let mut up = down(K::F10, Modifiers::NONE);
        if let Event::Key { pressed, .. } = &mut up {
            *pressed = false
        }
        r.frame(vec![up]);
        assert_eq!(r.open(), open, "released");
    }
    assert!(r.acted.is_empty(), "{:?}", r.acted);
    // an arrow typed ahead: the popup open on File all the same, whatever had the focus
    let no = Modifiers::NONE;
    for at in [None, Some(Id::unique("place")), Some(field(0))] {
        for k in [K::ArrowDown, K::ArrowRight, K::ArrowUp] {
            let mut r = Rig::new(Os::Linux, on(Tab::Library));
            if let Some(at) = at {
                r.ctx.memory_mut(|m| m.request_focus(at));
                r.pass(vec![]);
            }
            assert_eq!(r.focused(), at);
            r.pass(vec![down(K::F10, no), down(k, no)]);
            r.idle(0.1);
            assert_eq!((r.open(), r.on()), (true, Some("File")), "{at:?} {k:?}");
            r.plain(K::Enter);
            assert_eq!(r.on(), Some("New Project"), "{at:?} {k:?}");
            r.plain(K::Escape);
            assert_eq!((r.open(), r.focused()), (false, at), "{at:?} {k:?}");
            assert!(r.acted.is_empty() && !r.gone, "{:?}", r.acted);
        }
    }
    // by Enter on the logo, the focus staying there
    let mut r = Rig::new(Os::Linux, on(Tab::Library));
    r.plain(K::Tab);
    assert_eq!(r.on(), Some("Menu"));
    r.pass(vec![down(K::Enter, no), down(K::ArrowDown, no)]);
    r.idle(0.1);
    assert_eq!((r.open(), r.on()), (true, Some("Menu")));
    r.plain(K::ArrowDown);
    assert_eq!((r.open(), r.on()), (true, Some("File")));
}

/// A text field's focus comes back in the pass after the popup closed, by Escape, by F10 and by a click on the logo;
/// typing then goes on in the field, its cursor where it was. So it does when the key that closes it comes in the pass
/// after F10 already, with F10's ↓, which then moves the focus nowhere, and when a screen reader opened it, whose click
/// or Expand on the logo no press of the pointer comes with: the focus is the logo's then, nothing typed reaches the
/// field, and the arrows enter the menu.
#[test]
fn gives_back() {
    let _q = alone();
    for how in ["Escape", "F10", "the logo"] {
        let mut r = Rig::new(Os::Linux, on(Tab::Library));
        r.typing(0, "ac");
        r.plain(K::ArrowLeft);
        match how {
            "the logo" => drop(r.click(r.at("Menu"))),
            _ => drop(r.plain(K::F10)),
        }
        r.idle(0.1);
        assert!(r.open() && r.focused() != Some(field(0)), "{how}");
        assert_eq!(
            r.popup.found.map(|f| (f.focus, f.text)),
            Some((Some(field(0)), true))
        );
        match how {
            "Escape" => drop(r.pass(vec![down(K::Escape, Modifiers::NONE)])),
            "F10" => drop(r.pass(vec![down(K::F10, Modifiers::NONE)])),
            _ => drop(r.click(r.at("Menu"))),
        }
        assert!(!r.open(), "{how}");
        assert_ne!(
            r.focused(),
            Some(field(0)),
            "{how}: not in the closing pass"
        );
        r.pass(vec![]);
        assert_eq!(r.focused(), Some(field(0)), "{how}: in the next pass");
        r.pass(vec![Event::Text("b".into())]);
        assert_eq!(r.fields[0], "abc", "{how}");
        assert!(r.acted.is_empty() && r.ran.is_empty(), "{:?}", r.acted);
    }
    // the key that closes it in the pass after F10 already, F10's ↓ behind it: Escape (the ↓ moves the focus to an
    // entry as the popup closes), F10, Enter and Space on the logo, keys with Ctrl (the field's, the keymap's)
    let (no, c) = (Modifiers::NONE, ctrl(Os::Linux));
    for (k, m) in [
        (K::Escape, no),
        (K::F10, no),
        (K::Enter, no),
        (K::Space, no),
        (K::Z, c),
        (K::A, c),
        (K::Num3, c),
    ] {
        let mut r = Rig::new(Os::Linux, on(Tab::Library));
        r.typing(0, "a");
        r.pass(vec![down(K::F10, no)]);
        assert!(r.open(), "{k:?}");
        r.key(k, m);
        assert_eq!(
            (r.open(), r.focused()),
            (false, Some(field(0))),
            "{k:?} a pass after F10"
        );
        r.pass(vec![Event::Text("b".into())]);
        assert!(r.fields[0].ends_with('b'), "{k:?}: {:?}", r.fields);
        let ran: Vec<Cmd> = r.ran.iter().map(|r| r.0).collect();
        assert_eq!(ran, [Cmd::Place(2)][..(k == K::Num3) as usize], "{k:?}");
        assert!(r.acted.is_empty(), "{k:?}: {:?}", r.acted);
    }
    // a screen reader's click (Orca's, and VoiceOver's), and what Windows' ones send instead, a submenu's too
    use accesskit::Action::{Click, Collapse, Expand};
    for (open, close) in [(Click, Click), (Expand, Collapse)] {
        let mut r = Rig::new(Os::Windows, on(Tab::Library));
        r.typing(0, "ac");
        r.plain(K::ArrowLeft);
        r.reader(open, "Menu");
        assert_eq!((r.open(), r.on()), (true, Some("Menu")), "{open:?}");
        assert_eq!(r.popup.found.map(|f| f.focus), Some(Some(field(0))));
        r.pass(vec![down(K::S, no), Event::Text("s".into())]);
        assert!(r.open() && r.fields[0] == "ac", "{:?}", r.fields);
        r.plain(K::ArrowDown);
        assert_eq!((r.open(), r.on()), (true, Some("File")), "{open:?}");
        r.reader(open, "Help");
        assert!(r.labels().contains(&"Keyboard Shortcuts"), "{open:?}");
        assert_eq!(r.node("Help").is_expanded(), Some(true));
        r.reader(close, "Help");
        assert_eq!(r.node("Help").is_expanded(), Some(false), "{close:?}");
        r.reader(close, "Menu");
        assert_eq!((r.open(), r.focused()), (false, Some(field(0))));
        r.pass(vec![Event::Text("b".into())]);
        assert_eq!(r.fields[0], "abc", "{close:?}");
        assert!(r.acted.is_empty() && r.ran.is_empty(), "{:?}", r.acted);
    }
    // the field has lost the focus since the state was published with it: nothing found, the text state none
    let mut r = Rig::new(Os::Linux, on(Tab::Library));
    r.typing(0, "a");
    r.ctx.memory_mut(|m| m.surrender_focus(field(0)));
    assert!(r.menu.text);
    r.pass(vec![down(K::F10, Modifiers::NONE)]);
    let f = r.popup.found.expect("open");
    assert_eq!((f.focus, f.text, f.copy), (None, false, false));
}

/// Picks of Edit's items with a text field's focus found, by a click, Enter and Space: the pick carries the text state
/// found, the field has the focus again in the next pass, where the command runs against that state, and only then
/// does its key or clipboard event come, which the field takes: Cut, Copy and Paste on what was selected in it as the
/// popup opened. The click, Enter and Space change nothing in the field, and neither the editor's Undo nor a screen's
/// key acts.
#[test]
fn picks() {
    let _q = alone();
    let shown = |r: &mut Rig| {
        r.typing(0, "a b");
        // an undo point: the same text for a second (egui's `Undoer`)
        r.idle(1.3);
        r.pass(vec![Event::Text("x".into())]);
        r.idle(1.3);
        assert_eq!(r.fields[0], "a bx");
    };
    let enter = |r: &mut Rig, steps: &[K]| {
        r.plain(K::F10);
        steps.iter().fold(None, |d, k| d.or(r.plain(*k)))
    };
    // Select All by a click, then a letter replaces the text
    let mut r = Rig::new(Os::Linux, on(Tab::Editor));
    shown(&mut r);
    r.click(r.at("Menu"));
    r.idle(0.1);
    r.click(r.at("Edit"));
    r.idle(0.1);
    let at = r.at("Select All");
    let d = r.click(at).expect("picked");
    let f = d.found.expect("what was found");
    assert_eq!(
        (d.cmd, f.text, f.focus),
        (Cmd::SelectAll, true, Some(field(0)))
    );
    assert_ne!(r.focused(), Some(field(0)), "not in the click's pass");
    assert!(r.ran.is_empty());
    r.pass(vec![]);
    assert_eq!(r.focused(), Some(field(0)), "back before its key comes");
    assert_eq!(r.ran.len(), 1);
    assert!(r.ran[0].1.text && r.ran[0].1.copy, "the state found");
    r.pass(vec![]);
    r.pass(vec![Event::Text("z".into())]);
    assert_eq!(r.fields[0], "z", "all selected");
    // Undo by Enter undoes the typing
    let mut r = Rig::new(Os::Linux, on(Tab::Editor));
    shown(&mut r);
    let d = enter(&mut r, &[K::ArrowDown, K::ArrowRight, K::Enter]).expect("picked");
    assert_eq!((d.cmd, d.found.map(|f| f.text)), (Cmd::Undo, Some(true)));
    assert_eq!(
        r.focused(),
        Some(field(0)),
        "Enter did not end the field's input"
    );
    assert_eq!(r.fields[0], "a b", "the typing undone");
    assert!(
        r.ran.len() == 1 && r.ran[0].1.text,
        "the field's, not the editor's"
    );
    // Redo types it again
    let d = enter(
        &mut r,
        &[K::ArrowDown, K::ArrowRight, K::ArrowDown, K::Enter],
    );
    assert_eq!(
        d.map(|d| (d.cmd, d.found.map(|f| f.text))),
        Some((Cmd::Redo, Some(true)))
    );
    assert_eq!(
        (r.fields[0].as_str(), r.focused()),
        ("a bx", Some(field(0))),
        "redone"
    );
    assert!(
        r.ran.len() == 2 && r.ran[1].1.text,
        "the field's, not the editor's"
    );
    r.pass(vec![Event::Text("c".into())]);
    assert_eq!(r.fields[0], "a bxc");
    // by Space: none typed into the field
    let mut r = Rig::new(Os::Linux, on(Tab::Editor));
    shown(&mut r);
    let d = enter(&mut r, &[K::ArrowDown, K::ArrowRight, K::Space]).expect("picked");
    assert_eq!(d.cmd, Cmd::Undo);
    assert_eq!((r.fields[0].as_str(), r.focused()), ("a b", Some(field(0))));
    // Cut, then Paste twice
    let mut r = Rig::new(Os::Linux, on(Tab::Editor));
    shown(&mut r);
    r.key(K::A, ctrl(Os::Linux));
    for (i, text) in [
        ("edit.cut", ""),
        ("edit.paste", "a bx"),
        ("edit.paste", "a bxa bx"),
    ] {
        let n = names(i).unwrap();
        r.names(&n.iter().map(|n| n.as_str()).collect::<Vec<_>>());
        r.idle(0.1);
        assert_eq!(r.fields[0], text, "{i}");
    }
    // two in one `menu=` file: the first one's key comes with the popup open again for the second, and closes it not
    for (items, text, copied) in [
        (["edit.undo", "edit.redo"], "a bx", ""),
        (["edit.selectall", "edit.copy"], "a bx", "a bx"),
        (["edit.selectall", "edit.cut"], "", "a bx"),
    ] {
        let mut r = Rig::new(Os::Linux, on(Tab::Editor));
        shown(&mut r);
        let n = items.map(|i| names(i).unwrap()).concat();
        r.names(&n.iter().map(|n| n.as_str()).collect::<Vec<_>>());
        r.idle(0.1);
        let ran: Vec<_> = r.ran.iter().map(|r| id(r.0)).collect();
        assert_eq!(ran, items);
        assert_eq!((r.fields[0].as_str(), r.copied.as_str()), (text, copied));
        assert_eq!((r.open(), r.focused()), (false, Some(field(0))));
    }
    // what was selected as the popup opened, by a click or F10, is what Copy, Cut and Paste act on
    for keys in [true, false] {
        for (item, text, copied) in [
            ("Copy", "a bx", "x"),
            ("Cut", "a b", "x"),
            ("Paste", "a bq", "q"),
        ] {
            let mut r = Rig::new(Os::Linux, on(Tab::Editor));
            shown(&mut r);
            r.copied = "q".into();
            r.key(K::ArrowLeft, Modifiers::SHIFT);
            let d = if keys {
                let n = ["Undo", "Redo", "Cut", "Copy", "Paste"];
                let n = n.iter().position(|n| *n == item).unwrap();
                enter(&mut r, &[K::ArrowDown, K::ArrowRight]);
                (0..n).for_each(|_| assert_eq!(r.plain(K::ArrowDown), None));
                assert_eq!(r.on(), Some(item));
                r.plain(K::Enter)
            } else {
                r.click(r.at("Menu"));
                r.idle(0.1);
                r.click(r.at("Edit"));
                r.idle(0.1);
                r.click(r.at(item))
            };
            assert!(d.is_some(), "{item}");
            r.idle(0.1);
            let got = (r.fields[0].as_str(), r.copied.as_str());
            assert_eq!(got, (text, copied), "{item}, F10 {keys}");
        }
    }
    // with no field found Undo is the editor's
    let mut r = Rig::new(Os::Linux, on(Tab::Editor));
    let d = enter(&mut r, &[K::ArrowDown, K::ArrowRight, K::Enter]).expect("picked");
    assert_eq!((d.cmd, d.found.map(|f| f.text)), (Cmd::Undo, Some(false)));
    assert!(r.ran.len() == 1 && !r.ran[0].1.text);
    assert!(r.acted.is_empty(), "{:?}", r.acted);
}

/// Text selected in a label: Copy by F10 and the keys copies it. A click on the logo takes the selection away (egui's,
/// at the end of the pass of a press anywhere else, after that pass published its state), so Copy is off then.
#[test]
fn label() {
    let _q = alone();
    for keys in [true, false] {
        let mut r = Rig::new(Os::Linux, on(Tab::Library));
        // a double-click on the label, under the two fields
        let at = egui::pos2(715.0, 400.0 + 2.0 * 36.0 + 10.0);
        r.click(at);
        r.click(at);
        r.pass(vec![]);
        assert!(r.menu.copy && !r.menu.text, "selected");
        match keys {
            true => {
                r.plain(K::F10);
                r.plain(K::ArrowDown);
                // Undo and Cut are off: the first entry is Copy
                assert_eq!(r.plain(K::ArrowRight), None);
                assert_eq!(r.on(), Some("Copy"));
                assert_eq!(r.plain(K::Enter).map(|d| d.cmd), Some(Cmd::Copy));
                assert_eq!(r.copied, "label");
            }
            false => {
                r.click(r.at("Menu"));
                r.idle(0.1);
                r.click(r.at("Edit"));
                r.idle(0.1);
                assert!(r.node("Copy").is_disabled());
                r.plain(K::Escape);
            }
        }
    }
}

/// A click outside closes the popup: into another text field, that keeps the focus (the click's choice); on nothing,
/// the focus goes back to the field it was in; on another place of the rail, nothing gets it, the field gone, and the
/// next Ctrl+Z is the editor's though egui asked for no more passes. A click on the line between two items or on a
/// disabled one closes nothing.
#[test]
fn outside() {
    let _q = alone();
    let mut r = Rig::new(Os::Linux, on(Tab::Library));
    r.typing(0, "a");
    r.click(r.at("Menu"));
    r.idle(0.1);
    r.click(r.at("Edit"));
    r.idle(0.1);
    let copy = r.at("Copy");
    // the separator between Redo and Cut
    let between = |r: &Rig| {
        let [a, b] = ["Redo", "Cut"].map(|n| r.node(n).bounds().unwrap());
        assert!(b.y0 - a.y1 > 4.0, "no gap: {a:?} {b:?}");
        egui::pos2(copy.x, ((a.y1 + b.y0) / 2.0) as f32)
    };
    assert_eq!(r.click(between(&r)), None);
    r.idle(0.1);
    assert!(r.open() && r.labels().contains(&"Copy"), "the line's click");
    assert_eq!(r.click(copy).map(|d| d.cmd), Some(Cmd::Copy));
    r.idle(0.1);
    // the same menu, no text field: Copy disabled, a click on it
    let mut q = Rig::new(Os::Linux, on(Tab::Library));
    q.click(q.at("Menu"));
    q.idle(0.1);
    q.click(q.at("Edit"));
    q.idle(0.1);
    assert!(q.node("Copy").is_disabled());
    assert_eq!(q.click(copy), None);
    assert!(q.open(), "a disabled item's click");
    for (what, pos, want) in [
        ("field b", line(1), field(1)),
        ("nothing", egui::pos2(600.0, 700.0), field(0)),
    ] {
        let mut r = Rig::new(Os::Linux, on(Tab::Library));
        r.typing(0, "a");
        r.click(r.at("Menu"));
        r.idle(0.1);
        assert!(r.open());
        r.click(pos);
        assert!(!r.open(), "{what}");
        let now = r.focused();
        r.pass(vec![]);
        let next = r.focused();
        r.pass(vec![]);
        assert_eq!(
            (next, r.focused()),
            (Some(want), Some(want)),
            "{what}: {now:?}"
        );
        if want == field(1) {
            assert_eq!(now, Some(want), "in the click's pass already");
        }
    }
    let mut r = Rig::new(Os::Linux, on(Tab::Editor));
    r.typing(0, "a");
    r.click(r.at("Menu"));
    r.idle(0.1);
    assert!(r.open());
    r.click(PLACE);
    assert!(r.gone && !r.open());
    let n = (0..20).take_while(|_| r.again && r.pass(vec![]).is_none());
    assert!(n.count() < 20, "egui asks for no more passes");
    assert_eq!((r.focused(), r.menu.text), (None, false));
    r.pass(vec![down(K::Z, ctrl(Os::Linux))]);
    assert_eq!(r.ran.iter().map(|r| r.0).collect::<Vec<_>>(), [Cmd::Undo]);
}

/// The focus gone to a widget outside the popup while it is open closes it, that widget keeping it, so what is typed
/// there is never undone by items that follow the widget found: a drag over a text field's text, no click (nothing
/// found, another field found, the same one), and Tab past the last entry. Tab among the entries closes nothing.
#[test]
fn away() {
    let _q = alone();
    for found in [None, Some(0), Some(1)] {
        for keys in [true, false] {
            let mut r = Rig::new(Os::Linux, on(Tab::Editor));
            r.fields[1] = "hello world".into();
            if let Some(i) = found {
                r.typing(i, "x");
            }
            match keys {
                true => drop(r.plain(K::F10)),
                false => drop(r.click(r.at("Menu"))),
            }
            r.idle(0.1);
            assert!(r.open());
            let at = r.popup.found.unwrap().focus;
            assert_eq!(at, found.map(field));
            r.drag(1);
            assert!(!r.open(), "{found:?}, F10 {keys}");
            r.idle(0.1);
            assert_eq!(r.focused(), Some(field(1)), "{found:?}, F10 {keys}");
            assert!(r.menu.text && r.menu.copy, "its text selected");
        }
    }
    let mut r = Rig::new(Os::Linux, on(Tab::Editor));
    r.typing(0, "a");
    r.plain(K::F10);
    // through File's submenu, which the ↓ opened, and the popup
    let mut seen = vec![];
    for _ in 0..30 {
        r.plain(K::Tab);
        let Some(on) = r.on().map(String::from) else {
            break;
        };
        assert!(r.open(), "{on}");
        seen.push(on)
    }
    assert!(seen.len() > 9 && seen.last().unwrap() == "Quit x5desk");
    assert_eq!(
        (r.open(), r.focused()),
        (false, Some(Id::unique("place"))),
        "past the last entry"
    );
    assert!(r.ran.is_empty() && r.acted.is_empty(), "{:?}", r.acted);
    // a Tab more in the pass that closes the popup, the focus outside since the last one: on to the next widget
    let mut r = Rig::new(Os::Linux, on(Tab::Editor));
    r.plain(K::F10);
    r.plain(K::ArrowUp);
    assert_eq!(r.on(), Some("Quit x5desk"));
    r.pass(vec![down(K::Tab, Modifiers::NONE)]);
    assert_eq!(
        (r.open(), r.focused()),
        (true, Some(Id::unique("place"))),
        "the popup closes a pass later"
    );
    r.plain(K::Tab);
    assert_eq!((r.open(), r.focused()), (false, Some(field(0))));
}

/// A key with Ctrl, or a function key of the table's, typed while the popup is open acts as without it: the popup
/// closes, the focus back first, so a text field's key is the field's (Ctrl+Z undoes the typing, Ctrl+A selects all),
/// the clipboard's keys (egui-winit's events) too, and the table's others run once; a plain key types nothing and acts
/// on no screen, the popup open; nor does a modifier key alone close it (Windows sends Ctrl's with Ctrl set, AltGr as
/// Ctrl, then Alt), the entry keeping the focus.
#[test]
fn typed() {
    let _q = alone();
    let c = ctrl(Os::Linux);
    let mut r = Rig::new(Os::Linux, on(Tab::Editor));
    r.typing(0, "a b");
    r.idle(1.3);
    r.pass(vec![Event::Text("x".into())]);
    r.idle(1.3);
    r.plain(K::F10);
    assert!(r.open());
    r.pass(vec![down(K::Z, c)]);
    assert_eq!((r.open(), r.focused()), (false, Some(field(0))));
    assert_eq!(r.fields[0], "a b", "the field's undo");
    assert!(r.ran.is_empty(), "{:?}", r.ran);
    r.plain(K::F10);
    r.key(K::A, c);
    r.pass(vec![Event::Text("z".into())]);
    assert_eq!(r.fields[0], "z");
    r.key(K::A, c);
    for (e, text) in [
        (Event::Copy, "z"),
        (Event::Cut, ""),
        (Event::Paste("zz".into()), "zz"),
    ] {
        r.plain(K::F10);
        assert!(r.open());
        r.pass(vec![e.clone()]);
        assert_eq!((r.open(), r.fields[0].as_str()), (false, text), "{e:?}");
        assert_eq!(r.copied, "z", "{e:?}");
    }
    r.typing(0, "");
    r.key(K::A, c);
    r.pass(vec![Event::Text("z".into())]);
    r.plain(K::F10);
    for k in [K::S, K::K, K::Delete] {
        r.pass(vec![down(k, Modifiers::NONE), Event::Text("s".into())]);
    }
    let alt = c | Modifiers::ALT;
    let shift = c | Modifiers::SHIFT;
    for (k, m) in [
        (K::ControlLeft, c),
        (K::ControlRight, c),
        (K::ShiftLeft, shift),
        (K::AltRight, alt),
        (K::Q, alt),
        (K::SuperLeft, Modifiers::COMMAND | Modifiers::MAC_CMD),
    ] {
        r.pass(vec![Event::ModifiersChanged(m), down(k, m)]);
        r.pass(vec![Event::ModifiersChanged(Modifiers::NONE)]);
        assert_eq!((r.open(), r.on()), (true, Some("File")), "{k:?} alone");
    }
    assert!(r.open() && r.fields[0] == "z");
    r.key(K::Num3, c);
    assert!(!r.open());
    let f1 = [down(K::F10, Modifiers::NONE), down(K::F1, Modifiers::NONE)];
    for e in f1 {
        r.pass(vec![e]);
        r.idle(0.1);
    }
    assert!(!r.open());
    let ran: Vec<Cmd> = r.ran.iter().map(|r| r.0).collect();
    assert_eq!(ran, [Cmd::Place(2), Cmd::Help]);
    assert!(r.acted.is_empty(), "{:?}", r.acted);
}

/// The popup's keys reach no screen: opened by a click (nothing focused) or by F10, the arrows, Space and Enter act in
/// it alone; so does the key that picks, and Escape; nor does a key typed in the pass of the one that closes it, before
/// or after it, a text field found or nothing. Closed, Space is the screens' again.
#[test]
fn still() {
    let _q = alone();
    let mut r = Rig::new(Os::Linux, on(Tab::Library));
    r.click(r.at("Menu"));
    r.idle(0.1);
    assert_eq!(r.focused(), None, "a click focuses nothing");
    for k in [K::ArrowRight, K::Space, K::ArrowLeft] {
        r.plain(k);
        assert!(r.open(), "{k:?}");
    }
    r.plain(K::ArrowDown);
    assert_eq!(r.on(), Some("File"), "↓ with nothing focused");
    r.plain(K::Escape);
    for pick in [K::Enter, K::Space] {
        r.plain(K::F10);
        r.plain(K::ArrowRight);
        assert_eq!(r.plain(pick).map(|d| d.cmd), Some(Cmd::NewProject));
        assert!(!r.open());
    }
    assert!(r.acted.is_empty(), "{:?}", r.acted);
    r.plain(K::Space);
    assert_eq!(r.acted.len(), 1, "closed: {:?}", r.acted);
    let no = Modifiers::NONE;
    for text in [true, false] {
        for how in [K::Escape, K::F10, K::Enter] {
            for (k, c) in [(K::S, "s"), (K::K, "k"), (K::Space, " ")] {
                for first in [true, false] {
                    let mut r = Rig::new(Os::Linux, on(Tab::Editor));
                    if text {
                        r.typing(0, "a");
                    }
                    // Enter closes it on the logo, the others with nothing focused in it too
                    match how {
                        K::Enter => r.reader(accesskit::Action::Click, "Menu"),
                        _ => drop(r.click(r.at("Menu"))),
                    }
                    r.idle(0.1);
                    assert!(r.open());
                    let mut e = vec![down(k, no), Event::Text(c.into())];
                    e.insert(if first { 2 } else { 0 }, down(how, no));
                    r.pass(e);
                    assert!(!r.open(), "{how:?}");
                    let what = format!("{k:?} with {how:?}, before it: {first}, a field: {text}");
                    r.idle(0.1);
                    assert!(r.acted.is_empty(), "{what}: {:?}", r.acted);
                    assert_eq!(r.fields[0], ["", "a"][text as usize], "{what}");
                    assert_eq!(r.focused(), text.then(|| field(0)), "{what}");
                    // the next key is the field's, else the screens'
                    r.pass(vec![down(k, no), Event::Text(c.into())]);
                    assert_eq!(r.acted.len(), !text as usize, "{what}: {:?}", r.acted);
                }
            }
        }
    }
}

/// File › Open Recent: a submenu of File's with the recent files, newest first, by their names (two of one name by
/// their folders'), a gone one disabled, then a separator and Clear Menu; no key, a line each. Opened by its press
/// name, by the pointer and by the keys (→ from it enters it); an entry picked by its name, a click or Enter carries
/// the file it showed; a gone one's runs nothing and leaves the popup open; Clear Menu. With no file, Clear Menu alone
/// (no separator: in the first row's place), disabled.
#[test]
fn recent() {
    let _q = alone();
    let file = |p: &str, there| Recent {
        path: std::path::PathBuf::from(p),
        there,
    };
    let files = vec![
        file("/v/a/VID_1.insv", true),
        file("/v/b/VID_1.insv", true),
        file("/card/DCIM/photo.jpg", false),
    ];
    let mark = |n: usize| crate::menu::mark(&files[n].path);
    let s = State {
        recent: true,
        ..on(Tab::Editor)
    };
    let new = |files: Vec<Recent>, s| {
        let mut r = Rig::new(Os::Linux, s);
        r.recents = files;
        r
    };
    // the entries opening Open Recent adds, in order
    let entries = |r: &mut Rig| {
        r.names(&["logo", "menu-file"]);
        r.idle(0.1);
        let before = r.nodes.clone();
        r.names(&["menu-file.recent"]);
        r.idle(0.1);
        let added: Vec<accesskit::Node> = (r.nodes.iter())
            .filter(|n| before.iter().all(|b| b.0 != n.0))
            .map(|n| n.1.clone())
            .collect();
        added
    };
    let mut r = new(files.clone(), s);
    let added = entries(&mut r);
    let titles = [
        "VID_1.insv — a",
        "VID_1.insv — b",
        "photo.jpg",
        "Clear Menu",
    ];
    let got: Vec<&str> = added.iter().filter_map(|n| n.label()).collect();
    assert_eq!(got, titles);
    let open = r.node("Open Recent");
    assert_eq!(open.has_popup(), Some(accesskit::HasPopup::Menu));
    assert_eq!(open.is_expanded(), Some(true));
    for (t, on) in titles.iter().zip([true, true, false, true]) {
        let n = r.node(t);
        assert_eq!(
            (n.role(), !n.is_disabled(), n.keyboard_shortcut()),
            (Role::MenuItem, on, None),
            "{t}"
        );
        assert_eq!(r.size(t).y.round(), 26.0, "{t}");
    }
    // a separator between the files and Clear Menu: a wider gap there than between two files; the first row's top
    // against Open Recent's, for Clear Menu's with no file
    let b = |r: &Rig, t: &str| r.node(t).bounds().expect("its bounds");
    let row = b(&r, titles[1]).y0 - b(&r, titles[0]).y1;
    let sep = b(&r, titles[3]).y0 - b(&r, titles[2]).y1;
    assert!(sep > row + 4.0, "{sep} against {row}");
    let top = b(&r, titles[0]).y0 - b(&r, "Open Recent").y0;
    // by its press name, its file's mark with it
    let d = r.names(&["menu-file.recent.1"]).map(|d| d.cmd);
    assert_eq!(d, Some(Cmd::Recent(1, mark(1))));
    assert!(!r.open());
    r.idle(0.1);
    assert_eq!(
        r.ran.last().map(|x| x.0),
        Some(Cmd::Recent(1, mark(1))),
        "run once"
    );
    // a gone file's: nothing, the popup open
    let p = [
        "logo",
        "menu-file",
        "menu-file.recent",
        "menu-file.recent.2",
    ];
    assert_eq!(r.names(&p), None);
    assert!(r.open());
    // Clear Menu
    assert_eq!(
        r.names(&["menu-file.recent.clear"]).map(|d| d.cmd),
        Some(Cmd::ClearRecents)
    );
    // by the pointer: File, Open Recent, the first file clicked
    r.idle(0.1);
    r.names(&["logo"]);
    r.idle(0.1);
    r.click(r.at("File"));
    r.idle(0.2);
    r.pass(vec![Event::PointerMoved(r.at("Open Recent"))]);
    r.idle(0.5);
    assert!(r.labels().contains(&titles[0]), "{:?}", r.labels());
    assert_eq!(
        r.click(r.at(titles[0])).map(|d| d.cmd),
        Some(Cmd::Recent(0, mark(0)))
    );
    assert!(!r.open());
    // by the keys: F10 (File), →, ↓ to Open Recent, → into it, Enter on its first file
    r.idle(0.1);
    r.plain(K::F10);
    r.plain(K::ArrowRight);
    // at most File's rows down (a wrap past it fails, never loops)
    let rows = BAR.iter().find(|m| m.id == "file").unwrap().items.len();
    for _ in 0..rows {
        if r.on() == Some("Open Recent") {
            break;
        }
        r.plain(K::ArrowDown);
    }
    assert_eq!(r.on(), Some("Open Recent"), "{:?}", r.labels());
    r.plain(K::ArrowRight);
    assert_eq!(r.on(), Some(titles[0]));
    assert_eq!(
        r.plain(K::Enter).map(|d| d.cmd),
        Some(Cmd::Recent(0, mark(0)))
    );
    // no file: Clear Menu alone, disabled
    let mut r = new(vec![], on(Tab::Library));
    let added = entries(&mut r);
    assert_eq!(added.len(), 1, "{:?}", r.labels());
    assert_eq!(
        (added[0].label(), added[0].is_disabled()),
        (Some("Clear Menu"), true)
    );
    // no separator above it: in the first row's place
    let at = b(&r, "Clear Menu").y0 - b(&r, "Open Recent").y0;
    assert!((at - top).abs() < 0.5, "{at} against {top}");
    assert_eq!(r.names(&["menu-file.recent.clear"]), None, "disabled");
    assert!(r.open());
    r.plain(K::Escape);
}
