//! The command table, its keys, its rules and the keymap, on every OS's keys (the tests pass the OS, so each runs on
//! any host); the screens' plain keys.

use super::*;
use eframe::egui::{Event, Id, Key as K, Modifiers, RawInput};

/// Every command, as (variant, static payload): the places, the frames and seconds each, the shutter once, Open
/// Recent's items once; every variant `Cmd` declares ([`table`] reads the declaration).
const ALL: [Cmd; 54] = [
    Cmd::About,
    Cmd::Settings,
    Cmd::Quit,
    Cmd::NewProject,
    Cmd::Open,
    Cmd::OpenProject,
    Cmd::AddRecording,
    Cmd::Close,
    Cmd::Save,
    Cmd::SaveAs,
    Cmd::Export,
    Cmd::Grab,
    Cmd::Undo,
    Cmd::Redo,
    Cmd::Cut,
    Cmd::Copy,
    Cmd::Paste,
    Cmd::Delete,
    Cmd::SelectAll,
    Cmd::Place(0),
    Cmd::Place(1),
    Cmd::Place(2),
    Cmd::Place(3),
    Cmd::Place(4),
    Cmd::Browser,
    Cmd::Refresh,
    Cmd::ZoomIn,
    Cmd::ZoomOut,
    Cmd::ActualSize,
    Cmd::FullScreen,
    Cmd::PlayPause,
    Cmd::Frame(-1),
    Cmd::Frame(1),
    Cmd::Second(-1),
    Cmd::Second(1),
    Cmd::Split,
    Cmd::Key,
    Cmd::Freeze,
    Cmd::Duplicate,
    Cmd::Earlier,
    Cmd::Later,
    Cmd::AddToTimeline,
    Cmd::AutoEdit,
    Cmd::Connect,
    Cmd::Disconnect,
    Cmd::Shutter(0),
    Cmd::Highlight,
    Cmd::Help,
    Cmd::Keys,
    Cmd::Find,
    Cmd::Recent(0, 0),
    Cmd::ClearRecents,
    Cmd::GoLive,
    Cmd::StopLive,
];

const OSES: [Os; 3] = [Os::Mac, Os::Linux, Os::Windows];

/// The command an item runs, the shutter's payload as the table holds it, Open Recent's items' none.
fn norm(c: Cmd) -> Cmd {
    match c {
        Cmd::Shutter(_) => Cmd::Shutter(0),
        Cmd::Recent(..) => Cmd::Recent(0, 0),
        c => c,
    }
}

/// Cmd (Ctrl elsewhere) as egui-winit sends it on `os`: Ctrl sets both `ctrl` and `command` off macOS.
fn cmd(os: Os) -> Modifiers {
    match os {
        Os::Mac => Modifiers::MAC_CMD | Modifiers::COMMAND,
        _ => Modifiers::CTRL | Modifiers::COMMAND,
    }
}

/// A press of `key` (its position `phys`) with `m`.
fn press(key: K, phys: Option<K>, m: Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: phys,
        pressed: true,
        repeat: false,
        modifiers: m,
    }
}

/// A press as on a US layout: the key at its own position.
fn us(key: K, m: Modifiers) -> Event {
    press(key, Some(key), m)
}

/// The ids, the commands, the app menu's order, Quit, the titles and their ellipses, and one Cmd/Ctrl key per
/// command on each OS.
#[test]
fn table() {
    let real: Vec<&Item> = items().filter(|i| i.run != Do::Sep).collect();
    let mut ids = std::collections::HashSet::new();
    for i in &real {
        assert!(ids.insert(i.id), "{} twice", i.id);
        assert!(
            i.id.chars().all(|c| c.is_ascii_lowercase() || c == '.'),
            "{}",
            i.id
        );
        for stem in [
            "color", "colour", "center", "centre", "minimiz", "minimis", "favorit", "favourit",
            "licen",
        ] {
            assert!(!i.id.contains(stem), "{}", i.id);
        }
    }
    // every variant declared in `ALL` (no match in a test sees a variant it never builds: the declaration, read as
    // l10n's tests read the sources), and every command in exactly one item, with its id there
    // LF, as a checkout with CRLF line ends is
    let src = include_str!("../menu.rs").replace("\r\n", "\n");
    let decl = &src[src.find("pub enum Cmd {\n").unwrap()..];
    let decl = &decl[..decl.find("\n}\n").unwrap()];
    let declared: Vec<&str> = (decl.lines().skip(1))
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with("//") && !l.starts_with('#'))
        .map(|l| l.split(['(', ',']).next().unwrap())
        .collect();
    let named = |c: &Cmd| format!("{c:?}").split('(').next().unwrap().to_string();
    let mut listed: Vec<String> = ALL.iter().map(named).collect();
    listed.dedup();
    assert_eq!(listed, declared, "ALL against `Cmd`'s variants, in order");
    // Open Recent's items and Clear Menu are its submenu's, built from the recent list, under its id
    let recent: Vec<&&Item> = real.iter().filter(|i| i.run == Do::Recent).collect();
    assert_eq!(recent.len(), 1);
    assert_eq!((recent[0].id, recent[0].cmd()), (RECENT, None));
    for c in ALL {
        if matches!(c, Cmd::Recent(..) | Cmd::ClearRecents) {
            assert!(id(c).starts_with("file.recent."), "{c:?}");
            continue;
        }
        let n: Vec<&&Item> = real
            .iter()
            .filter(|i| i.cmd().map(norm) == Some(c))
            .collect();
        assert_eq!(n.len(), 1, "{c:?}");
        assert_eq!(id(c), n[0].id, "{c:?}");
    }
    for i in &real {
        assert!(i.cmd().is_none_or(|c| ALL.contains(&norm(c))), "{}", i.id);
    }
    // the app menu: About, Settings…, Services, Hide x5desk, Hide Others, Show All, Quit x5desk, Quit last
    let app: Vec<&str> = (BAR[0].items.iter())
        .filter(|i| i.run != Do::Sep)
        .map(|i| i.title)
        .collect();
    let want = [
        "About x5desk",
        "Settings…",
        "Services",
        "Hide x5desk",
        "Hide Others",
        "Show All",
        "Quit x5desk",
    ];
    assert_eq!(app, want);
    let ids: Vec<&str> = BAR.iter().map(|m| m.id).collect();
    assert_eq!(
        ids,
        [
            "app", "file", "edit", "view", "play", "clip", "camera", "stream", "window", "help"
        ]
    );
    // File: Open Recent after the editor's dialogs, before Close Window; Edit: Find… last; Stream: Go Live, Stop
    let ids = |m: usize| -> Vec<&str> {
        (BAR[m].items.iter())
            .filter(|i| i.run != Do::Sep)
            .map(|i| i.id)
            .collect()
    };
    assert_eq!(
        &ids(1)[2..6],
        ["file.openproject", "file.addrec", RECENT, "file.close"]
    );
    assert_eq!(ids(2).last(), Some(&"edit.find"));
    assert_eq!(ids(7), ["stream.go", "stream.stop"]);
    // one Quit, AppKit's terminate: rerouted; no other item quits; full screen no item of AppKit's, which shows Fn-F
    assert_eq!(real.iter().filter(|i| i.run == Do::Quit).count(), 1);
    for i in &real {
        if let Do::Nil(s, _) = i.run {
            let no = [c"terminate:", c"quit:", c"toggleFullScreen:"];
            assert!(!no.contains(&s), "{}", i.id);
        }
    }
    // title case (the Apple Style Guide's small words), ellipses only where the command asks for more
    let small = [
        "a", "an", "and", "as", "at", "but", "by", "for", "in", "of", "on", "or", "the", "to",
    ];
    for i in &real {
        for (n, w) in i.title.split(' ').enumerate() {
            let c = w.chars().next().unwrap();
            let ok = c.is_uppercase() || w == "x5desk" || (n > 0 && small.contains(&w));
            assert!(ok, "{}: {w}", i.title);
        }
    }
    let dots: Vec<&str> = real
        .iter()
        .filter(|i| i.title.ends_with('…'))
        .map(|i| i.title)
        .collect();
    assert_eq!(
        dots,
        [
            "Settings…",
            "Open…",
            "Open Project…",
            "Add Recording…",
            "Save Project As…",
            "Export…",
            "Find…"
        ]
    );
    // every key with Cmd, Ctrl, Control or Alt or a function key, second keys too, once per OS as `Key::matches` tells
    // them apart there (off macOS Cmd and Ctrl are one Ctrl)
    for os in OSES {
        let mut seen = std::collections::HashSet::new();
        for i in &real {
            for k in std::iter::once(&i.keys)
                .chain(i.also)
                .filter_map(|k| k.on(os))
            {
                if !k.bare() {
                    let mac = os == Os::Mac;
                    let x = (
                        k.cmd || (k.ctrl && !mac),
                        k.ctrl && mac,
                        k.shift,
                        k.alt,
                        k.key,
                    );
                    assert!(seen.insert(x), "{os:?}: {} twice: {}", k.text(os), i.id);
                }
            }
        }
    }
}

/// The plain keys the menus show are exactly those the screens handle; no other table key is one that egui's widgets
/// act on, unless the item hands it to them (the Edit items, a field key) or it is Control-Cmd-F, which wins over
/// TextEdit's macOS Control+F.
#[test]
fn screen_keys() {
    for os in OSES {
        let mut plain: Vec<String> = items()
            .flat_map(|i| std::iter::once(&i.keys).chain(i.also))
            .filter_map(|k| k.on(os).filter(Key::bare))
            .map(|k| k.text(os))
            .collect();
        plain.sort();
        plain.dedup();
        let del = if os == Os::Mac { "⌫" } else { "Delete" };
        let mut want = ["Space", "S", "K", del, "←", "→", "Shift+←", "Shift+→"].map(String::from);
        want.sort();
        assert_eq!(plain, want, "{os:?}");
        let mac = os == Os::Mac;
        // what egui's widgets act on: Cmd+A, X, C, V, Z (Shift too), Y; TextEdit's Ctrl+H, K, U, W (Control on
        // macOS); macOS's Control+P, N, B, F, A, E without Shift
        let acts = |k: &Key| {
            let ctrl = if mac { k.ctrl } else { k.cmd || k.ctrl };
            (k.cmd && matches!(k.key, K::A | K::X | K::C | K::V | K::Z | K::Y))
                || (ctrl && matches!(k.key, K::H | K::K | K::U | K::W))
                || (mac
                    && k.ctrl
                    && !k.shift
                    && matches!(k.key, K::P | K::N | K::B | K::F | K::A | K::E))
        };
        for i in items() {
            for k in std::iter::once(&i.keys)
                .chain(i.also)
                .filter_map(|k| k.on(os))
            {
                if k.bare() || !acts(&k) {
                    continue;
                }
                let edit = matches!(
                    i.cmd(),
                    Some(
                        Cmd::Cut | Cmd::Copy | Cmd::Paste | Cmd::SelectAll | Cmd::Undo | Cmd::Redo
                    )
                );
                let full = mac && k == Key::cmd(K::F).ctrl();
                assert!(edit || k.field || full, "{os:?}: {} ({})", k.text(os), i.id);
            }
        }
    }
}

/// A pass of `ctx` with `events` at time `t`, the keymap first (as `App::ui` runs it), then `f`: what the keymap
/// found and the events it left.
fn pass(
    ctx: &egui::Context,
    events: Vec<Event>,
    t: f64,
    mut run: impl FnMut(&egui::Context) -> Keymap,
    mut f: impl FnMut(&mut egui::Ui),
) -> (Keymap, Vec<Event>) {
    let raw = RawInput {
        events,
        time: Some(t),
        ..Default::default()
    };
    let mut got = None;
    let mut out = ctx.run_ui(raw, |ui| {
        let k = run(ui.ctx());
        let left = ui.input(|i| i.events.clone());
        got = Some((k, left));
        f(ui)
    });
    out.textures_delta.clear();
    got.unwrap()
}

/// The keymap's pass on `os` in state `s`, with nothing drawn.
fn keyed(os: Os, s: &State, events: Vec<Event>) -> (Keymap, Vec<Event>) {
    let ctx = egui::Context::default();
    pass(
        &ctx,
        events,
        0.0,
        |c| super::keymap(c, s, false, os, vec![]),
        |_| {},
    )
}

/// The screens' plain keys: each alone acts, on macOS with Control too (as before the table: only Cmd is the menus')
/// and with Option; with Cmd (Ctrl off macOS) held none does, nor off macOS with Alt, whose Space is the window's menu;
/// with a widget focused, a popup open or a question up (`busy`) none does.
#[test]
fn plain_keys() {
    let ctx = egui::Context::default();
    let host = OS;
    let read = |events: Vec<Event>, busy: bool| {
        let mut r = None;
        pass(
            &ctx,
            events,
            0.0,
            |_| Keymap::default(),
            |ui| {
                r = Some(ui.input(|i| {
                    (
                        crate::editor::keys(i, busy),
                        crate::player::keys(i, busy),
                        crate::movie::keys(i, busy),
                    )
                }))
            },
        );
        r.unwrap()
    };
    use crate::{editor, player};
    let none = (
        editor::Pressed::default(),
        player::Pressed::default(),
        (false, None),
    );
    let shift = Modifiers::SHIFT;
    // Control: macOS's own; elsewhere egui-winit sets `command` with it (Ctrl)
    let control = match host {
        Os::Mac => Modifiers::CTRL,
        _ => Modifiers::CTRL | Modifiers::COMMAND,
    };
    for os in [Os::Mac, Os::Linux, Os::Windows] {
        let mac = os == Os::Mac;
        assert!(plain(&Modifiers::NONE, os) && plain(&shift, os), "{os:?}");
        assert!(!plain(&cmd(os), os), "{os:?}");
        assert_eq!(plain(&Modifiers::ALT, os), mac, "{os:?}");
        assert_eq!(plain(&(Modifiers::ALT | shift), os), mac, "{os:?}");
    }
    let alt = Modifiers::ALT;
    for m in [Modifiers::NONE, cmd(host), control, cmd(host) | shift, alt] {
        for busy in [false, true] {
            let quiet = busy || !plain(&m, host);
            let r = read(vec![us(K::Space, m)], busy);
            let want = (
                editor::Pressed {
                    play: true,
                    ..Default::default()
                },
                player::Pressed {
                    play: true,
                    ..Default::default()
                },
                (true, None),
            );
            assert_eq!(r, if quiet { none } else { want }, "Space {m:?} {busy}");
            let ed = |e: editor::Pressed| (e, player::Pressed::default(), (false, None));
            let r = read(vec![us(K::S, m)], busy);
            let split = editor::Pressed {
                split: true,
                ..Default::default()
            };
            assert_eq!(r, if quiet { none } else { ed(split) }, "S {m:?} {busy}");
            let r = read(vec![us(K::K, m)], busy);
            let key = editor::Pressed {
                key: true,
                ..Default::default()
            };
            assert_eq!(r, if quiet { none } else { ed(key) }, "K {m:?} {busy}");
            let del = editor::Pressed {
                delete: true,
                ..Default::default()
            };
            let r = read(vec![us(K::Delete, m)], busy);
            assert_eq!(r, if quiet { none } else { ed(del) }, "Delete {m:?} {busy}");
            // the key Mac keyboards label delete
            let r = read(vec![us(K::Backspace, m)], busy);
            let mac = cfg!(target_os = "macos") && !quiet;
            let del = editor::Pressed {
                delete: true,
                ..Default::default()
            };
            assert_eq!(r, if mac { ed(del) } else { none }, "⌫ {m:?} {busy}");
            for (k, d) in [(K::ArrowLeft, -1), (K::ArrowRight, 1)] {
                let r = read(vec![us(k, m)], busy);
                let want = (
                    editor::Pressed {
                        step: Some((d as f64, false)),
                        ..Default::default()
                    },
                    player::Pressed {
                        step: Some(d),
                        ..Default::default()
                    },
                    (false, Some(d)),
                );
                assert_eq!(r, if quiet { none } else { want }, "{k:?} {m:?} {busy}");
                let r = read(vec![us(k, m | shift)], busy);
                let want = (
                    editor::Pressed {
                        step: Some((d as f64, true)),
                        ..Default::default()
                    },
                    player::Pressed {
                        hop: Some(d as f64),
                        ..Default::default()
                    },
                    (false, Some(d)),
                );
                assert_eq!(
                    r,
                    if quiet { none } else { want },
                    "Shift+{k:?} {m:?} {busy}"
                );
            }
        }
    }
    // busy: a widget with the focus, a question drawn in the last pass, or a popup open
    let id = Id::unique("field");
    pass(
        &ctx,
        vec![],
        0.0,
        |_| Keymap::default(),
        |ui| ui.memory_mut(|m| m.request_focus(id)),
    );
    assert!(busy(&ctx));
    pass(
        &ctx,
        vec![],
        0.0,
        |_| Keymap::default(),
        |ui| ui.memory_mut(|m| m.surrender_focus(id)),
    );
    assert!(!busy(&ctx));
    let ask = |up: bool| {
        pass(
            &ctx,
            vec![],
            0.0,
            |_| Keymap::default(),
            |ui| {
                if up {
                    egui::Modal::new(Id::unique("ask")).show(ui.ctx(), |ui| ui.label("?"));
                }
            },
        );
        busy(&ctx)
    };
    assert!(ask(true) && ask(true), "a question up");
    assert!(!ask(false), "answered");
    egui::Popup::open_id(&ctx, Id::unique("popup"));
    assert!(busy(&ctx));
}

/// AppKit's key equivalents: characters and mask.
#[test]
fn appkit_keys() {
    let a = |k: Key| k.appkit();
    let s = |c: &str, m| (c.to_string(), m);
    assert_eq!(a(Key::cmd(K::F).ctrl()), s("f", CONTROL | COMMAND));
    assert_eq!(a(Key::cmd(K::S).shift()), s("s", SHIFT | COMMAND));
    assert_eq!(a(Key::cmd(K::Questionmark)), s("?", COMMAND));
    assert_eq!(a(Key::cmd(K::H).alt()), s("h", OPTION | COMMAND));
    assert_eq!(a(Key::plain(K::ArrowLeft)), s("\u{F702}", 0));
    assert_eq!(a(Key::plain(K::ArrowRight).shift()), s("\u{F703}", SHIFT));
    assert_eq!(a(Key::plain(K::Space)), s(" ", 0));
    assert_eq!(a(Key::plain(K::Backspace)), s("\u{8}", 0));
    assert_eq!(a(Key::cmd(K::Num1)), s("1", COMMAND));
    assert_eq!(a(Key::cmd(K::Plus)), s("+", COMMAND));
    assert_eq!(a(Key::cmd(K::Equals)), s("=", COMMAND));
    assert_eq!(a(Key::cmd(K::Minus)), s("-", COMMAND));
    assert_eq!(a(Key::cmd(K::Comma)), s(",", COMMAND));
    assert_eq!(a(Key::plain(K::F1)), s("\u{F704}", 0));
    assert_eq!(a(Key::plain(K::F5)), s("\u{F708}", 0));
    assert_eq!(a(Key::plain(K::F11)), s("\u{F70E}", 0));
    // every macOS key: one character, a mask of the four
    for i in items() {
        for k in std::iter::once(&i.keys)
            .chain(i.also)
            .filter_map(|k| k.on(Os::Mac))
        {
            let (c, m) = k.appkit();
            assert_eq!(c.chars().count(), 1, "{}", i.id);
            assert_eq!(m & !(SHIFT | CONTROL | OPTION | COMMAND), 0, "{}", i.id);
            // a real Shift-Cmd-Z matches ('z', Shift | Cmd), not ('Z', …) (by hand, macOS 27)
            assert_eq!(
                c,
                c.to_lowercase(),
                "{}: lower case, Shift in the mask",
                i.id
            );
        }
    }
}

/// AppKit's key equivalents as Help writes macOS's keys, a layout's own too (AppKit shows a French layout's Cmd-1 as
/// Cmd-&, its Cmd-0 as Cmd-À): the table's macOS keys as AppKit holds them read as `Key::text` writes them.
#[test]
fn appkit_text() {
    use super::appkit_text as a;
    assert_eq!(a("&", COMMAND), "Cmd+&");
    assert_eq!(a("é", COMMAND), "Cmd+É");
    assert_eq!(a("à", COMMAND), "Cmd+À");
    assert_eq!(a("+", COMMAND), "Cmd+Plus");
    assert_eq!(a("-", COMMAND), "Cmd+Minus");
    assert_eq!(a("f", CONTROL | COMMAND), "Control+Cmd+F");
    assert_eq!(a("h", OPTION | COMMAND), "Option+Cmd+H");
    assert_eq!(a("z", SHIFT | COMMAND), "Cmd+Shift+Z");
    assert_eq!(a("\u{F702}", SHIFT), "Shift+←");
    for i in items() {
        for k in std::iter::once(&i.keys)
            .chain(i.also)
            .filter_map(|k| k.on(Os::Mac))
            .filter(|k| !k.bare())
        {
            let (c, m) = k.appkit();
            assert_eq!(a(&c, m), k.text(Os::Mac), "{}", i.id);
        }
    }
}

/// Help's keys as macOS's bar holds them (`relabel_keys`, the table's key and the one AppKit holds, key by key): a
/// layout's localised first key (French, as the spike saw), the second keys kept; a localised hidden second key
/// (Austrian's Cmd-* and Swedish's Cmd-` for Zoom In's Cmd-=, as the spike saw), the first kept; the table's where
/// AppKit kept the key (in another case), blanked it (x5desk Help on a US layout) or gave it a mask of its own (as it
/// gives an item of `toggleFullScreen:` Fn-F).
#[test]
fn relabel() {
    use super::relabel_keys as r;
    const FN: u64 = 1 << 23;
    let one = |want, got| [Some((want, got))];
    assert_eq!(
        r(&one(("1", COMMAND), ("&", COMMAND)), "Cmd+1").as_deref(),
        Some("Cmd+&")
    );
    assert_eq!(
        r(&one(("0", COMMAND), ("à", COMMAND)), "Cmd+0").as_deref(),
        Some("Cmd+À")
    );
    // Zoom In: its first key relabelled (no layout known to do so), its hidden Cmd+= kept; its hidden Cmd+=
    // relabelled (Austrian, Swedish), its first kept; neither
    let zoom = "Cmd+Plus, Cmd+=";
    let (plus, eq) = (("+", COMMAND), ("=", COMMAND));
    assert_eq!(
        r(&[Some((plus, ("*", COMMAND))), Some((eq, eq))], zoom).as_deref(),
        Some("Cmd+*, Cmd+=")
    );
    assert_eq!(
        r(&[Some((plus, plus)), Some((eq, ("*", COMMAND)))], zoom).as_deref(),
        Some("Cmd+Plus, Cmd+*")
    );
    assert_eq!(
        r(&[Some((plus, plus)), Some((eq, ("`", COMMAND)))], zoom).as_deref(),
        Some("Cmd+Plus, Cmd+`")
    );
    // a second key not held (no bar's item for it) stays as written
    assert_eq!(
        r(&[Some((plus, ("*", COMMAND)))], zoom).as_deref(),
        Some("Cmd+*, Cmd+=")
    );
    assert_eq!(r(&[Some((plus, plus)), Some((eq, eq))], zoom), None);
    assert_eq!(r(&[None, None], zoom), None);
    let full = find("view.full")
        .unwrap()
        .keys
        .on(Os::Mac)
        .unwrap()
        .appkit();
    assert_eq!(r(&one((&full.0, full.1), ("f", FN)), "Control+Cmd+F"), None);
    assert_eq!(r(&one(("?", COMMAND), ("", COMMAND)), "Cmd+?"), None);
    let z = ("z", SHIFT | COMMAND);
    assert_eq!(r(&one(z, ("Z", SHIFT | COMMAND)), "Cmd+Shift+Z"), None);
    // the modifiers are the table's: another mask is no localisation
    assert_eq!(
        r(&one(("1", COMMAND), ("&", SHIFT | COMMAND)), "Cmd+1"),
        None
    );
}

/// Help's notation for both: macOS's Control, Option and Cmd, the others' Ctrl and Alt; second keys after ", ".
#[test]
fn key_text() {
    let (m, l) = (Os::Mac, Os::Linux);
    assert_eq!(Key::cmd(K::Plus).text(l), "Ctrl+Plus");
    assert_eq!(Key::cmd(K::Minus).text(l), "Ctrl+Minus");
    assert_eq!(Key::cmd(K::Minus).text(m), "Cmd+Minus");
    assert_eq!(Key::cmd(K::S).shift().text(m), "Cmd+Shift+S");
    assert_eq!(Key::cmd(K::S).shift().text(l), "Ctrl+Shift+S");
    assert_eq!(Key::cmd(K::F).ctrl().text(m), "Control+Cmd+F");
    assert_eq!(Key::cmd(K::H).alt().text(m), "Option+Cmd+H");
    assert_eq!(Key::cmd(K::H).alt().text(Os::Windows), "Ctrl+Alt+H");
    assert_eq!(Key::cmd(K::H).alt().shift().text(l), "Ctrl+Alt+Shift+H");
    assert_eq!(Key::cmd(K::F).ctrl().alt().text(m), "Control+Option+Cmd+F");
    assert_eq!(Key::plain(K::ArrowLeft).shift().text(l), "Shift+←");
    assert_eq!(Key::plain(K::F5).text(l), "F5");
    assert_eq!(Key::plain(K::Backspace).text(m), "⌫");
    assert_eq!(Key::plain(K::Delete).text(l), "Delete");
    assert_eq!(Key::plain(K::Space).text(m), "Space");
    assert_eq!(Key::cmd(K::Questionmark).text(m), "Cmd+?");
    assert_eq!(Key::cmd(K::Num1).text(l), "Ctrl+1");
    assert_eq!(Key::cmd(K::Comma).text(m), "Cmd+,");
    let redo = |os| {
        help_rows(os)
            .into_iter()
            .find(|r| r.title == "Redo")
            .unwrap()
            .keys
    };
    assert_eq!(redo(m), "Cmd+Shift+Z, Cmd+Y");
    assert_eq!(redo(l), "Ctrl+Shift+Z, Ctrl+Y");
}

/// `Key::matches`, one key at a time, events as egui-winit builds them: by the logical key, Alt and Shift exact but
/// for an extra Shift on the keys some layouts type with it; by the position, exact, and never without one.
#[test]
fn matcher() {
    let (l, m) = (Os::Linux, Os::Mac);
    let c = cmd(l);
    let (sh, alt) = (Modifiers::SHIFT, Modifiers::ALT);
    let lg = |k: Key, e: &Event, os| k.matches(e, os, By::Logical);
    let ph = |k: Key, e: &Event, os| k.matches(e, os, By::Physical);
    let save = Key::cmd(K::S);
    assert!(lg(save, &us(K::S, c), l));
    assert!(!lg(save, &us(K::S, c | sh), l), "an extra Shift");
    assert!(!lg(save, &us(K::S, c | alt), l), "an extra Alt (AltGr)");
    assert!(!lg(save, &us(K::S, Modifiers::NONE), l));
    assert!(!lg(save.shift(), &us(K::S, c), l), "Shift missing");
    assert!(lg(save.shift(), &us(K::S, c | sh), l));
    for k in [K::Plus, K::Equals, K::Minus, K::Comma, K::Questionmark] {
        assert!(lg(Key::cmd(k), &us(k, c | sh), l), "{k:?} with Shift");
        assert!(lg(Key::cmd(k), &us(k, c), l), "{k:?}");
        assert!(
            !ph(Key::cmd(k), &us(k, c | sh), l),
            "{k:?}: no allowance by position"
        );
    }
    assert!(
        !lg(Key::cmd(K::Z), &us(K::Z, c | sh), l),
        "Ctrl+Shift+Z is no Ctrl+Z"
    );
    // macOS: Cmd and Control apart
    let mc = cmd(m);
    assert!(lg(save, &us(K::S, mc), m));
    assert!(!lg(save, &us(K::S, Modifiers::CTRL), m), "Control+S");
    let full = Key::cmd(K::F).ctrl();
    assert!(lg(full, &us(K::F, mc | Modifiers::CTRL), m));
    assert!(!lg(full, &us(K::F, mc), m));
    // off macOS Ctrl is Ctrl (egui-winit sets both)
    assert!(lg(
        save,
        &us(K::S, Modifiers::CTRL | Modifiers::COMMAND),
        Os::Windows
    ));
    // by position: French AZERTY's Ctrl+4 is a Quote by its logical key
    let fr = press(K::Quote, Some(K::Num4), c);
    assert!(ph(Key::cmd(K::Num4), &fr, l) && !lg(Key::cmd(K::Num4), &fr, l));
    assert!(!ph(
        Key::cmd(K::Num1),
        &press(K::Plus, Some(K::Num1), c | sh),
        l
    ));
    assert!(
        !ph(Key::cmd(K::Num1), &press(K::Num1, None, c), l),
        "no position"
    );
    assert!(lg(Key::cmd(K::Num1), &press(K::Num1, None, c), l));
    // never egui's own keys; never a release
    assert!(!lg(Key::cmd(K::A).egui(), &us(K::A, c), l));
    let up = Event::Key {
        key: K::S,
        physical_key: Some(K::S),
        pressed: false,
        repeat: false,
        modifiers: c,
    };
    assert!(!lg(save, &up, l));
}

/// A state on place `tab`.
fn on(tab: crate::Tab) -> State {
    State {
        tab,
        ..Default::default()
    }
}

/// Which of `cmds` are enabled in `s`.
fn ons(s: &State, cmds: &[Cmd]) -> Vec<bool> {
    cmds.iter().map(|c| enabled(*c, s)).collect()
}

/// The enabled rules over states of each place.
#[test]
fn rules() {
    use crate::Tab;
    // the Library's browser: Refresh with a camera or a card, no content items
    let mut s = on(Tab::Library);
    let content = [
        Cmd::PlayPause,
        Cmd::Frame(1),
        Cmd::Second(1),
        Cmd::Export,
        Cmd::Grab,
        Cmd::Browser,
        Cmd::AddToTimeline,
        Cmd::AutoEdit,
        Cmd::Split,
        Cmd::Delete,
        Cmd::Cut,
        Cmd::Shutter(1),
    ];
    assert_eq!(ons(&s, &content), [false; 12]);
    assert!(!enabled(Cmd::Refresh, &s));
    s.conn = Conn::Connecting;
    assert!(enabled(Cmd::Refresh, &s));
    (s.conn, s.card) = (Conn::Off, true);
    assert!(enabled(Cmd::Refresh, &s));
    for c in [
        Cmd::Place(0),
        Cmd::Place(4),
        Cmd::Settings,
        Cmd::NewProject,
        Cmd::Open,
        Cmd::Help,
    ] {
        assert!(enabled(c, &s), "{c:?}");
    }
    // the Viewer: a player with its main file, a proxy alone, a movie, a photo
    let v = [
        Cmd::PlayPause,
        Cmd::Frame(-1),
        Cmd::Second(-1),
        Cmd::Grab,
        Cmd::Export,
        Cmd::AddToTimeline,
        Cmd::AutoEdit,
        Cmd::Browser,
    ];
    let viewer = |view, export, main| State {
        view,
        export,
        main,
        ..on(Tab::Library)
    };
    assert_eq!(ons(&viewer(View::Player, true, true), &v), [true; 8]);
    let proxy = [true, true, true, false, false, false, false, true];
    assert_eq!(ons(&viewer(View::Player, false, false), &v), proxy);
    let movie = [true, true, false, false, false, false, false, true];
    assert_eq!(ons(&viewer(View::Movie, false, false), &v), movie);
    let photo = [false, false, false, false, true, false, false, true];
    assert_eq!(ons(&viewer(View::Photo, true, false), &v), photo);
    // Edit, empty; with clips and the first, a middle and the last selected
    let e = [
        Cmd::PlayPause,
        Cmd::Split,
        Cmd::Key,
        Cmd::Freeze,
        Cmd::Export,
        Cmd::Duplicate,
        Cmd::Delete,
        Cmd::Earlier,
        Cmd::Later,
        Cmd::Second(1),
    ];
    let mut s = on(Tab::Editor);
    assert_eq!(ons(&s, &e), [false; 10]);
    s.clips = true;
    let clips = [
        true, true, true, true, true, false, false, false, false, true,
    ];
    assert_eq!(ons(&s, &e), clips);
    (s.sel, s.first) = (true, true);
    assert_eq!(ons(&s, &e)[5..9], [true, true, false, true]);
    s.first = false;
    assert_eq!(ons(&s, &e)[5..9], [true, true, true, true]);
    s.last = true;
    assert_eq!(ons(&s, &e)[5..9], [true, true, true, false]);
    // Save only with changes not saved; Save As with clips or changes: an untitled project changed with no clips
    let saves = [Cmd::Save, Cmd::SaveAs];
    assert_eq!(ons(&on(Tab::Editor), &saves), [false, false]);
    assert_eq!(
        ons(
            &State {
                clips: true,
                ..on(Tab::Editor)
            },
            &saves
        ),
        [false, true]
    );
    assert_eq!(
        ons(
            &State {
                modified: true,
                ..on(Tab::Editor)
            },
            &saves
        ),
        [true, true]
    );
    assert_eq!(
        ons(
            &State {
                modified: true,
                ..on(Tab::Library)
            },
            &saves
        ),
        [true, true]
    );
    // undo and redo: the editor's on Edit, a text field's anywhere
    let ur = [Cmd::Undo, Cmd::Redo];
    assert_eq!(
        ons(
            &State {
                undo: true,
                ..on(Tab::Library)
            },
            &ur
        ),
        [false, false]
    );
    assert_eq!(
        ons(
            &State {
                undo: true,
                ..on(Tab::Editor)
            },
            &ur
        ),
        [true, false]
    );
    assert_eq!(
        ons(
            &State {
                redo: true,
                ..on(Tab::Editor)
            },
            &ur
        ),
        [false, true]
    );
    // a text field focused: Cut, Paste, Select All, Undo on, Delete off; Copy with text selected (a label's too)
    let t = [
        Cmd::Cut,
        Cmd::Copy,
        Cmd::Paste,
        Cmd::SelectAll,
        Cmd::Undo,
        Cmd::Redo,
        Cmd::Delete,
    ];
    let s = State {
        text: true,
        copy: true,
        clips: true,
        sel: true,
        ..on(Tab::Editor)
    };
    assert_eq!(ons(&s, &t), [true, true, true, true, true, true, false]);
    let s = State {
        copy: true,
        ..on(Tab::Library)
    };
    assert_eq!(
        ons(&s, &t),
        [false, true, false, false, false, false, false]
    );
    // a modal state: Quit, zoom, full screen and text editing alone
    let full = State {
        tab: Tab::Editor,
        text: false,
        copy: false,
        view: View::Player,
        export: true,
        main: true,
        clips: true,
        sel: true,
        undo: true,
        redo: true,
        modified: true,
        conn: Conn::On,
        card: true,
        shutter: Some(Shutter::Photo),
        rec: true,
        ..Default::default()
    };
    let modal = State {
        modal: true,
        ..full
    };
    let stay = [
        Cmd::Quit,
        Cmd::ZoomIn,
        Cmd::ZoomOut,
        Cmd::ActualSize,
        Cmd::FullScreen,
    ];
    for c in ALL {
        assert_eq!(enabled(c, &modal), stay.contains(&c), "{c:?}");
    }
    let typing = State {
        text: true,
        copy: true,
        ..modal
    };
    for c in [
        Cmd::Cut,
        Cmd::Copy,
        Cmd::Paste,
        Cmd::SelectAll,
        Cmd::Undo,
        Cmd::Redo,
    ] {
        assert!(enabled(c, &typing), "{c:?}");
    }
    assert!(!enabled(Cmd::Delete, &typing) && !enabled(Cmd::Place(0), &typing));
    // the shutter on the Camera place only, while drawn
    let cam = State {
        shutter: Some(Shutter::Start(Run::Rec)),
        ..on(Tab::Camera)
    };
    assert!(enabled(Cmd::Shutter(0), &cam));
    assert!(!enabled(
        Cmd::Shutter(0),
        &State {
            shutter: None,
            ..cam
        }
    ));
    assert!(!enabled(
        Cmd::Shutter(0),
        &State {
            tab: Tab::Library,
            ..cam
        }
    ));
    // Connect against Disconnect; Mark Highlight while it records
    let c = [Cmd::Connect, Cmd::Disconnect];
    assert_eq!(
        ons(
            &State {
                plug: true,
                ..on(Tab::Camera)
            },
            &c
        ),
        [true, false]
    );
    assert_eq!(ons(&on(Tab::Camera), &c), [false, false]);
    let s = State {
        conn: Conn::Connecting,
        plug: true,
        ..on(Tab::Camera)
    };
    assert_eq!(ons(&s, &c), [false, true]);
    assert_eq!(
        ons(
            &State {
                conn: Conn::On,
                ..on(Tab::Library)
            },
            &c
        ),
        [false, true]
    );
    assert!(enabled(
        Cmd::Highlight,
        &State {
            rec: true,
            ..on(Tab::Help)
        }
    ));
    assert!(!enabled(Cmd::Highlight, &on(Tab::Camera)));
    // Find… and Open Recent's items on every place (a gone file's item is off by its entry, which the menus read);
    // Clear Menu with a file in the list; Go Live while not live with an output ready, Stop Streaming while live
    let any = [Cmd::Find, Cmd::Recent(3, 9), Cmd::ClearRecents];
    for tab in TABS {
        assert_eq!(ons(&on(tab), &any), [true, true, false], "{tab:?}");
        let s = State {
            recent: true,
            ..on(tab)
        };
        assert_eq!(ons(&s, &any), [true; 3], "{tab:?}");
    }
    let st = [Cmd::GoLive, Cmd::StopLive];
    assert_eq!(ons(&on(Tab::Live), &st), [false, false], "no output ready");
    let ready = State {
        can_live: true,
        ..on(Tab::Help)
    };
    assert_eq!(ons(&ready, &st), [true, false]);
    let live = State {
        live: true,
        ..on(Tab::Library)
    };
    assert_eq!(ons(&live, &st), [false, true]);
    let both = State {
        can_live: true,
        ..live
    };
    assert_eq!(ons(&both, &st), [false, true], "live: no Go Live");
    // all of them off in a modal state
    for s in [
        State {
            recent: true,
            ..ready
        },
        live,
    ] {
        let m = State { modal: true, ..s };
        let all = [any.as_slice(), &st].concat();
        assert_eq!(ons(&m, &all), [false; 5], "{s:?}");
    }
    // the titles that follow the state, the place's checkmark
    let it = |id| find(id).unwrap();
    assert_eq!(title(it("play.play"), &State::default()), "Play");
    assert_eq!(
        title(
            it("play.play"),
            &State {
                playing: true,
                ..Default::default()
            }
        ),
        "Pause"
    );
    assert_eq!(
        title(
            it("view.full"),
            &State {
                full: true,
                ..Default::default()
            }
        ),
        "Exit Full Screen"
    );
    assert_eq!(title(it("camera.shutter"), &State::default()), "Take Photo");
    assert_eq!(title(it("camera.shutter"), &cam), "Start Recording");
    let stop = State {
        shutter: Some(Shutter::Stop(Run::Star)),
        ..cam
    };
    assert_eq!(title(it("camera.shutter"), &stop), "Stop Starlapse");
    assert!(
        checked(it("view.edit"), &on(Tab::Editor)) && !checked(it("view.edit"), &on(Tab::Library))
    );
    assert!(checked(it("view.stream"), &on(Tab::Live)));
}

/// What each command is to a minimised or hidden window.
#[test]
fn kinds() {
    let shows = [
        Cmd::About,
        Cmd::Settings,
        Cmd::Help,
        Cmd::Keys,
        Cmd::Place(0),
        Cmd::Place(4),
        Cmd::NewProject,
        Cmd::Open,
        Cmd::OpenProject,
        Cmd::AddRecording,
        Cmd::Save,
        Cmd::SaveAs,
        Cmd::Connect,
        Cmd::Disconnect,
        Cmd::Find,
        Cmd::Recent(0, 0),
        Cmd::ClearRecents,
        Cmd::GoLive,
        Cmd::StopLive,
    ];
    for c in ALL {
        let k = match c {
            _ if shows.contains(&c) => Kind::Shows,
            Cmd::Place(_) | Cmd::Recent(..) => Kind::Shows,
            Cmd::Highlight => Kind::Device,
            Cmd::Quit => Kind::Always,
            _ => Kind::Content,
        };
        assert_eq!(kind(c), k, "{c:?}");
    }
    for c in [
        Cmd::Undo,
        Cmd::Redo,
        Cmd::Cut,
        Cmd::Copy,
        Cmd::Paste,
        Cmd::SelectAll,
        Cmd::FullScreen,
        Cmd::Close,
    ] {
        assert_eq!(kind(c), Kind::Content, "{c:?}");
    }
    // an Open Recent item whatever its file
    assert_eq!(kind(Cmd::Recent(7, 1234)), Kind::Shows);
}

/// The published state reads back as it was, every value of every field.
#[test]
fn state_bits() {
    use crate::Tab;
    let rt = |s: State| assert_eq!(State::unpack(s.pack()), s, "{s:?}");
    for tab in TABS {
        rt(on(tab))
    }
    for view in VIEWS {
        rt(State {
            view,
            ..Default::default()
        })
    }
    for conn in CONNS {
        rt(State {
            conn,
            ..Default::default()
        })
    }
    for c in 0..16 {
        rt(State {
            shutter: Shutter::of(c),
            ..Default::default()
        })
    }
    let flags: [fn(&mut State) -> &mut bool; 20] = [
        |s| &mut s.modal,
        |s| &mut s.text,
        |s| &mut s.copy,
        |s| &mut s.full,
        |s| &mut s.export,
        |s| &mut s.main,
        |s| &mut s.playing,
        |s| &mut s.clips,
        |s| &mut s.sel,
        |s| &mut s.first,
        |s| &mut s.last,
        |s| &mut s.undo,
        |s| &mut s.redo,
        |s| &mut s.modified,
        |s| &mut s.plug,
        |s| &mut s.card,
        |s| &mut s.rec,
        |s| &mut s.recent,
        |s| &mut s.live,
        |s| &mut s.can_live,
    ];
    let mut all = State {
        tab: Tab::Help,
        view: View::Photo,
        conn: Conn::On,
        shutter: Some(Shutter::Stop(Run::Star)),
        ..Default::default()
    };
    for f in flags {
        let mut s = State::default();
        *f(&mut s) = true;
        rt(s);
        *f(&mut all) = true;
    }
    rt(all);
    publish(all);
    assert_eq!(state(), all);
    publish(State::default());
}

/// The keymap in egui passes with injected events, on Linux's keys and macOS's.
#[test]
fn keymap() {
    use crate::Tab;
    let l = Os::Linux;
    let c = cmd(l);
    let sh = Modifiers::SHIFT;
    let ed = State {
        clips: true,
        modified: true,
        undo: true,
        redo: true,
        ..on(Tab::Editor)
    };
    let lib = State {
        conn: Conn::On,
        ..on(Tab::Library)
    };
    let took = |os, s: &State, e: Event| {
        let (k, left) = keyed(os, s, vec![e]);
        assert!(left.is_empty(), "{left:?}");
        k.cmds
    };
    let left = |os, s: &State, e: Event| {
        let (k, left) = keyed(os, s, vec![e.clone()]);
        assert_eq!(left, [e], "left in place");
        k
    };
    // the shortcuts, exact: Ctrl+Shift+S is Save As alone, Ctrl+S Save alone
    assert_eq!(took(l, &ed, us(K::S, c | sh)), [Cmd::SaveAs]);
    assert_eq!(took(l, &ed, us(K::S, c)), [Cmd::Save]);
    // second keys
    assert_eq!(took(l, &ed, us(K::Y, c)), [Cmd::Redo]);
    assert_eq!(took(l, &ed, us(K::Equals, c)), [Cmd::ZoomIn]);
    assert_eq!(took(l, &lib, us(K::F5, Modifiers::NONE)), [Cmd::Refresh]);
    assert_eq!(took(l, &lib, us(K::R, c)), [Cmd::Refresh]);
    // a disabled Redo swallows Ctrl+Shift+Z: no Undo for it
    let undo1 = State { redo: false, ..ed };
    assert_eq!(took(l, &undo1, us(K::Z, c | sh)), []);
    assert_eq!(took(l, &undo1, us(K::Z, c)), [Cmd::Undo]);
    // a disabled command's key is taken too, and runs nothing
    assert_eq!(took(l, &lib, us(K::E, c)), []);
    // Ctrl+Alt (AltGr on Windows) and Shift+F10 are none of the table's
    for e in [
        us(K::S, c | Modifiers::ALT),
        us(K::Q, c | Modifiers::ALT),
        us(K::F10, sh),
    ] {
        assert_eq!(left(l, &ed, e), Keymap::default());
    }
    assert_eq!(took(l, &ed, us(K::Plus, c | sh)), [Cmd::ZoomIn]);
    // the digits: by position first, then every key by its logical key
    let d = |k, p, m| press(k, Some(p), m);
    assert_eq!(
        took(l, &ed, d(K::Quote, K::Num4, c)),
        [Cmd::Place(3)],
        "French Ctrl+4"
    );
    assert_eq!(
        took(l, &ed, d(K::Plus, K::Num1, c)),
        [Cmd::Place(0)],
        "Czech Ctrl+1"
    );
    assert_eq!(
        took(l, &ed, d(K::Plus, K::Num1, c | sh)),
        [Cmd::ZoomIn],
        "Swiss Ctrl+Shift+1"
    );
    assert_eq!(
        took(l, &ed, d(K::Equals, K::Num0, c | sh)),
        [Cmd::ZoomIn],
        "German Ctrl+Shift+0"
    );
    assert_eq!(
        took(l, &ed, d(K::Minus, K::Num6, c)),
        [Cmd::ZoomOut],
        "French Ctrl+-"
    );
    assert_eq!(took(l, &ed, d(K::Num0, K::Num0, c)), [Cmd::ActualSize]);
    assert_eq!(
        took(l, &ed, press(K::Num2, None, c)),
        [Cmd::Place(1)],
        "no position"
    );
    let us1 = d(K::Exclamationmark, K::Num1, c | sh);
    assert_eq!(left(l, &ed, us1), Keymap::default(), "US Ctrl+Shift+1");
    // the keypad with Num Lock off: its 0 to 5 are Insert, End, ↓, PageDown, ← and Clear, no place nor Actual Size
    for (k, p) in [
        (K::Insert, K::Num0),
        (K::End, K::Num1),
        (K::ArrowDown, K::Num2),
        (K::PageDown, K::Num3),
        (K::ArrowLeft, K::Num4),
        (K::Clear, K::Num5),
        (K::ArrowUp, K::Num8),
    ] {
        assert_eq!(left(l, &ed, d(k, p, c)), Keymap::default(), "keypad {p:?}");
    }
    assert_eq!(
        took(l, &ed, d(K::Num4, K::Num4, c)),
        [Cmd::Place(3)],
        "Num Lock on"
    );
    // Quit and full screen off macOS; on macOS ⌘Q, ⌘H and ⌥⌘H are winit's menu's, ⌃⌘F the keymap's
    assert_eq!(took(l, &ed, us(K::Q, c)), [Cmd::Quit]);
    assert_eq!(took(l, &ed, us(K::F11, Modifiers::NONE)), [Cmd::FullScreen]);
    assert_eq!(took(l, &ed, us(K::F1, Modifiers::NONE)), [Cmd::Help]);
    let m = Os::Mac;
    let mc = cmd(m);
    for e in [
        us(K::Q, mc),
        us(K::H, mc),
        us(K::H, mc | Modifiers::ALT),
        us(K::M, mc),
    ] {
        assert_eq!(left(m, &ed, e), Keymap::default());
    }
    assert_eq!(
        took(m, &ed, us(K::F, mc | Modifiers::CTRL)),
        [Cmd::FullScreen]
    );
    assert_eq!(left(m, &ed, us(K::F11, Modifiers::NONE)), Keymap::default());
    assert_eq!(
        took(m, &ed, us(K::Questionmark, mc | sh)),
        [Cmd::Help],
        "⌘? (Shift+/)"
    );
    assert_eq!(took(m, &ed, us(K::Num2, mc)), [Cmd::Place(1)]);
    // Close Window: Ctrl+W a field's off macOS (it deletes a word), ⌘W the window's even in a field
    let typing = State { text: true, ..ed };
    // Find…: Cmd/Ctrl+F, in a text field too (none of TextEdit's off macOS); macOS's Control+F stays TextEdit's
    // (a character on), Control-Cmd-F full screen's
    for s in [ed, typing] {
        assert_eq!(took(l, &s, us(K::F, c)), [Cmd::Find]);
        assert_eq!(took(m, &s, us(K::F, mc)), [Cmd::Find]);
        assert_eq!(left(m, &s, us(K::F, Modifiers::CTRL)), Keymap::default());
        assert_eq!(left(l, &s, us(K::F, c | sh)), Keymap::default());
    }
    assert_eq!(
        took(m, &typing, us(K::F, mc | Modifiers::CTRL)),
        [Cmd::FullScreen]
    );
    assert_eq!(took(l, &State { modal: true, ..ed }, us(K::F, c)), []);
    assert_eq!(left(l, &typing, us(K::W, c)), Keymap::default());
    assert_eq!(took(l, &ed, us(K::W, c)), [Cmd::Close]);
    assert_eq!(took(m, &typing, us(K::W, mc)), [Cmd::Close]);
    assert_eq!(
        left(m, &typing, us(K::Z, mc)),
        Keymap::default(),
        "a field's ⌘Z"
    );
    // egui's own: Cmd/Ctrl+A, X, C, V never the keymap's, a field or not; an injected Select All neither
    for os in [l, m] {
        for s in [ed, typing] {
            for k in [K::A, K::X, K::C, K::V] {
                assert_eq!(
                    left(os, &s, us(k, cmd(os))),
                    Keymap::default(),
                    "{os:?} {k:?}"
                );
            }
            let pair = pair(K::A, false, os).to_vec();
            let (k, rest) = keyed(os, &s, pair.clone());
            assert_eq!((k, rest), (Keymap::default(), pair));
        }
    }
    // plain keys are the screens'
    for e in [
        us(K::Space, Modifiers::NONE),
        us(K::S, Modifiers::NONE),
        us(K::K, Modifiers::NONE),
        us(K::Delete, Modifiers::NONE),
        us(K::Backspace, Modifiers::NONE),
        us(K::ArrowLeft, Modifiers::NONE),
        us(K::ArrowRight, sh),
    ] {
        for os in [l, m] {
            assert_eq!(left(os, &ed, e.clone()), Keymap::default(), "{e:?}");
        }
    }
    // F10 alone is taken; it opens the menu only with no modal state; with any modifier it is left
    for os in [l, m] {
        let (k, rest) = keyed(os, &ed, vec![us(K::F10, Modifiers::NONE)]);
        assert!(k.f10 && k.cmds.is_empty() && rest.is_empty());
        let modal = State { modal: true, ..ed };
        let (k, rest) = keyed(os, &modal, vec![us(K::F10, Modifiers::NONE)]);
        assert!(!k.f10 && rest.is_empty());
        for m in [sh, cmd(os), Modifiers::ALT, Modifiers::CTRL] {
            assert_eq!(
                left(os, &ed, us(K::F10, m)),
                Keymap::default(),
                "{os:?} {m:?}"
            );
        }
    }
    // a modal state: the place and content keys taken, nothing run
    let modal = State { modal: true, ..ed };
    assert_eq!(took(l, &modal, us(K::Num1, c)), []);
    assert_eq!(took(l, &modal, us(K::S, c)), []);
    assert_eq!(took(l, &modal, us(K::Plus, c)), [Cmd::ZoomIn]);
    // a menu bar of ours (macOS's): nothing taken, nothing found, on either OS's keys. A disabled item's key reaches
    // egui on macOS 27 (real presses), Undo's with no step, Redo's second key with nothing to redo, Shift-Cmd-0
    // (German "="): they stay egui's, no table command runs of them
    for os in [l, Os::Mac] {
        let c = cmd(os);
        let ctx = egui::Context::default();
        let e = vec![
            us(K::S, c),
            us(K::Z, c),
            us(K::Y, c),
            press(K::Equals, Some(K::Num0), c | sh),
            us(K::F10, Modifiers::NONE),
        ];
        let none = State {
            undo: false,
            redo: false,
            ..ed
        };
        let (k, rest) = pass(
            &ctx,
            e.clone(),
            0.0,
            |x| super::keymap(x, &none, true, os, vec![]),
            |_| {},
        );
        assert_eq!((k, rest), (Keymap::default(), e), "{os:?}");
    }
    // several keys in a pass, in order
    let (k, _) = keyed(l, &ed, vec![us(K::Num1, c), us(K::Z, c)]);
    assert_eq!(k.cmds, [Cmd::Place(0), Cmd::Undo]);
    // keys injected for a text field (a menu's Undo, Redo) are never the keymap's, the field's focus lost since or not;
    // a real key beside them is
    for os in [l, m] {
        for redo in [false, true] {
            let z = pair(K::Z, redo, os).to_vec();
            let ctx = egui::Context::default();
            let inj = |x: &egui::Context| super::keymap(x, &ed, false, os, z.clone());
            let (k, rest) = pass(&ctx, z.clone(), 0.0, inj, |_| {});
            assert_eq!((k, rest), (Keymap::default(), z.clone()), "{os:?}");
            let mut e = z.clone();
            e.push(us(K::Num2, cmd(os)));
            let (k, rest) = pass(&ctx, e, 0.1, inj, |_| {});
            assert_eq!((k.cmds, rest), (vec![Cmd::Place(1)], z), "{os:?}");
        }
    }
}

/// A focused text field keeps its keys from the keymap: Cmd/Ctrl+Z undoes the typing, Ctrl+W (Linux, Windows) deletes
/// the previous word, Ctrl+← (Linux, Windows) on the keypad with Num Lock off moves a word back, Cmd/Ctrl+A selects
/// all.
#[test]
fn field_keys() {
    for os in [Os::Linux, Os::Mac] {
        let ctx = egui::Context::default();
        // TextEdit's own keys as on that OS (macOS's Control+← is no word back)
        ctx.set_os(match os {
            Os::Mac => egui::os::OperatingSystem::Mac,
            _ => egui::os::OperatingSystem::Nix,
        });
        let id = Id::unique("field");
        let mut text = String::new();
        let typing = State {
            text: true,
            ..on(crate::Tab::Library)
        };
        let step = |events: Vec<Event>, t: f64, text: &mut String| {
            let (k, _) = pass(
                &ctx,
                events,
                t,
                |x| super::keymap(x, &typing, false, os, vec![]),
                |ui| {
                    ui.add(egui::TextEdit::singleline(text).id(id));
                    ui.memory_mut(|m| m.request_focus(id))
                },
            );
            k
        };
        step(vec![], 0.0, &mut text);
        step(vec![], 0.1, &mut text);
        step(vec![Event::Text("ab cd".into())], 0.2, &mut text);
        // stable for a second: an undo point
        step(vec![], 1.5, &mut text);
        step(vec![], 2.0, &mut text);
        assert_eq!(text, "ab cd");
        let k = step(vec![us(K::Z, cmd(os))], 2.1, &mut text);
        assert_eq!(
            (k, text.as_str()),
            (Keymap::default(), ""),
            "{os:?}: undone"
        );
        step(vec![Event::Text("ab cd".into())], 2.2, &mut text);
        if os != Os::Mac {
            let k = step(vec![us(K::W, cmd(os))], 2.3, &mut text);
            assert_eq!(
                (k, text.as_str()),
                (Keymap::default(), "ab "),
                "a word deleted"
            );
            // the keypad's 4 with Num Lock off: ←, a word back with Ctrl, no place
            step(vec![Event::Text("cd".into())], 2.31, &mut text);
            let left = press(K::ArrowLeft, Some(K::Num4), cmd(os));
            let k = step(vec![left], 2.32, &mut text);
            step(vec![Event::Text("x".into())], 2.33, &mut text);
            assert_eq!(
                (k, text.as_str()),
                (Keymap::default(), "ab xcd"),
                "a word back"
            );
        }
        // Select All, then a letter: the field's text replaced
        let k = step(vec![us(K::A, cmd(os))], 2.4, &mut text);
        assert_eq!(k, Keymap::default());
        step(vec![Event::Text("x".into())], 2.5, &mut text);
        assert_eq!(text, "x", "{os:?}: all selected");
    }
}

/// The test hook's key specs: modifiers as egui-winit sends them on each OS, a press and its release; `text:` types
/// the rest of its line a character at a time.
#[test]
fn key_specs() {
    let pr = |k, m, p| Event::Key {
        key: k,
        physical_key: Some(k),
        pressed: p,
        repeat: false,
        modifiers: m,
    };
    let m = Modifiers::MAC_CMD | Modifiers::COMMAND | Modifiers::SHIFT;
    assert_eq!(
        spec("cmd+shift+z", Os::Mac),
        Some(vec![pr(K::Z, m, true), pr(K::Z, m, false)])
    );
    let l = Modifiers::CTRL | Modifiers::COMMAND;
    assert_eq!(
        spec("cmd+w", Os::Linux),
        Some(vec![pr(K::W, l, true), pr(K::W, l, false)])
    );
    assert_eq!(spec("ctrl+w", Os::Linux), spec("cmd+w", Os::Linux));
    let c = Modifiers::CTRL;
    assert_eq!(
        spec("ctrl+w", Os::Mac),
        Some(vec![pr(K::W, c, true), pr(K::W, c, false)])
    );
    let n = Modifiers::NONE;
    for (s, k) in [
        ("f10", K::F10),
        ("left", K::ArrowLeft),
        ("space", K::Space),
        ("s", K::S),
        ("2", K::Num2),
    ] {
        assert_eq!(
            spec(s, Os::Mac),
            Some(vec![pr(k, n, true), pr(k, n, false)]),
            "{s}"
        );
    }
    let t = spec("text:a b", Os::Linux).unwrap();
    let want = [
        pr(K::A, n, true),
        Event::Text("a".into()),
        pr(K::A, n, false),
        pr(K::Space, n, true),
        Event::Text(" ".into()),
        pr(K::Space, n, false),
        pr(K::B, n, true),
        Event::Text("b".into()),
        pr(K::B, n, false),
    ];
    assert_eq!(t, want);
    assert_eq!(spec("hyper+a", Os::Mac), None);
    assert_eq!(spec("cmd+nokey", Os::Mac), None);
    // two keys in one pass
    let two = [spec("cmd+1", Os::Linux), spec("cmd+e", Os::Linux)].map(Option::unwrap);
    assert_eq!(spec("cmd+1 cmd+e", Os::Linux), Some(two.concat()));
    assert_eq!(spec("cmd+1 nokey", Os::Linux), None);
}

/// What is injected reaches the next pass's input whole; the hook's specs one a UI pass: the next only once a UI pass
/// saw the last (a logic-only pass's input waits in eframe for the next UI pass), each said, the input saying from the
/// first on that the window has the focus. The popup's ↓ comes in a pass of its own, before the next spec, and is no
/// field's key.
#[test]
fn injected() {
    let _q = (crate::press::TESTS.lock()).unwrap_or_else(std::sync::PoisonError::into_inner);
    let ctx = egui::Context::default();
    let raw = || {
        let mut r = RawInput::default();
        drain(&mut r);
        r.events
    };
    while !raw().is_empty() | seen() {}
    fresh();
    inject(&ctx, pair(K::A, false, Os::Mac));
    keys(&ctx, ["s", "nokey", "left"].map(String::from));
    let s = spec("s", OS).unwrap();
    let mut a = pair(K::A, false, Os::Mac).to_vec();
    a.extend(s);
    assert_eq!(raw(), a, "the injected pair and the first spec");
    // the pair (not the hook's spec, a key as typed) for the next UI pass's keymap to leave, once
    assert_eq!(fresh(), pair(K::A, false, Os::Mac), "injected");
    assert!(fresh().is_empty());
    assert!(raw().is_empty(), "no UI pass saw it yet");
    assert!(seen(), "more wait");
    assert_eq!(
        raw(),
        spec("left", OS).unwrap(),
        "an unknown spec said and dropped"
    );
    assert!(!seen());
    assert!(raw().is_empty());
    let mut r = RawInput {
        focused: false,
        ..Default::default()
    };
    drain(&mut r);
    assert!(r.focused, "keys come to a window with the focus");
    keys(&ctx, ["right".to_string()]);
    down(&ctx, true);
    assert!(seen(), "the ↓ waits for a pass");
    assert_eq!(raw(), spec("down", OS).unwrap(), "alone in its pass");
    assert!(fresh().is_empty());
    assert!(seen());
    assert_eq!(raw(), spec("right", OS).unwrap());
    assert!(!seen());
}

/// The state a queued command runs against: the fresh one; a popup's pick's with the text state the popup found, the
/// field's focus lost to it since, or come in another field.
#[test]
fn due() {
    let fresh = State {
        undo: true,
        ..on(crate::Tab::Editor)
    };
    let due = |found| Due {
        cmd: Cmd::Cut,
        found,
    };
    assert_eq!(due(None).state(fresh), fresh);
    let field = Found {
        focus: Some(Id::unique("field")),
        text: true,
        copy: true,
    };
    let s = due(Some(field)).state(fresh);
    let want = State {
        text: true,
        copy: true,
        ..fresh
    };
    assert_eq!(s, want);
    assert!(enabled(Cmd::Cut, &s) && !enabled(Cmd::Cut, &fresh));
    let none = Found {
        focus: None,
        text: false,
        copy: false,
    };
    assert_eq!(due(Some(none)).state(want), fresh);
}

/// What `logic` does with the bar's asks: Mark Highlight at once, whatever the window; a command on the content dropped
/// while the window is hidden, queued while it shows; one that shows something restores a minimised window, and focuses
/// it once shown then and when the bar's `run:` showed it already; Quit waits for no window.
#[test]
fn asks() {
    let q = |restore, focus| Taken::Queued { restore, focus };
    for hid in [false, true] {
        for min in [false, true] {
            for fronted in [false, true] {
                let t = |k| taken(k, hid, min, fronted);
                let at = (hid, min, fronted);
                assert_eq!(t(Kind::Device), Taken::Now, "{at:?}");
                let c = if hid { Taken::Dropped } else { q(false, false) };
                assert_eq!(t(Kind::Content), c, "{at:?}");
                assert_eq!(t(Kind::Shows), q(min, min || fronted), "{at:?}");
                assert_eq!(t(Kind::Always), q(false, false), "{at:?}");
            }
        }
    }
}

/// Open Recent's ids and Find's, Go Live's and Stop Streaming's: formatted for the files' items, static for the rest.
#[test]
fn ids() {
    assert_eq!(id(Cmd::Recent(0, 5)), "file.recent.0");
    assert_eq!(id(Cmd::Recent(19, 0)), "file.recent.19");
    assert!(matches!(id(Cmd::Recent(3, 0)), Cow::Owned(_)));
    assert!(matches!(id(Cmd::Find), Cow::Borrowed("edit.find")));
    let s = [Cmd::ClearRecents, Cmd::GoLive, Cmd::StopLive].map(id);
    assert_eq!(s, ["file.recent.clear", "stream.go", "stream.stop"]);
    for c in ALL {
        assert!(
            find(&id(c)).is_some() || id(c).starts_with("file.recent."),
            "{c:?}"
        );
    }
}

/// Open Recent's entries: each file by its name, two of one name told apart by their folders' (and by the folders'
/// paths where those are one name too); an item opens the file it showed, wherever the list has it when it runs, and
/// none once it left the list (never another); the entries published once are what is read back.
#[test]
fn recent() {
    let e = |p: &str| Recent {
        path: PathBuf::from(p),
        there: true,
    };
    let list = [
        e("/v/a/VID_1.insv"),
        e("/v/b/VID_1.insv"),
        e("/v/c/photo.jpg"),
        e("/w/a/VID_1.insv"),
        e("/v/d/clip.mp4"),
    ];
    assert_eq!(
        recent_titles(&list),
        [
            "VID_1.insv — /v/a",
            "VID_1.insv — b",
            "photo.jpg",
            "VID_1.insv — /w/a",
            "clip.mp4"
        ]
    );
    assert_eq!(
        recent_titles(&list[..2]),
        ["VID_1.insv — a", "VID_1.insv — b"]
    );
    assert!(recent_titles(&[]).is_empty());
    // a pick by the file shown: the list grew at its head, lost the file, or was cleared since
    let paths: Vec<PathBuf> = list.iter().map(|r| r.path.clone()).collect();
    let m = mark(&paths[1]);
    assert_ne!(m, mark(&paths[0]));
    assert_eq!(pick(&paths, m), Some(&paths[1]));
    let mut moved = paths.clone();
    moved.insert(0, PathBuf::from("/v/new.insv"));
    assert_eq!(
        pick(&moved, m),
        Some(&paths[1]),
        "the list changed: the file shown"
    );
    moved.retain(|p| *p != paths[1]);
    assert_eq!(moved[1], paths[0]);
    assert_eq!(
        pick(&moved, m),
        None,
        "gone from the list: none, not the next"
    );
    assert_eq!(pick(&[], m), None);
    // published, read back as they were
    let _q = (crate::press::TESTS.lock()).unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut gone = list.to_vec();
    gone[2].there = false;
    publish_recents(&gone);
    assert_eq!(recents(), gone);
    publish_recents(&[]);
    assert!(recents().is_empty());
}

/// The dump's side of Open Recent: its line (a submenu, always on), then a line per file (ours, no key, titled as the
/// menus title it, off while the file is gone), then Clear Menu (off with no file); with no file Clear Menu alone,
/// off; the files' lines between Add Recording… and Close Window.
#[test]
fn recent_dump() {
    let files = [
        Recent {
            path: PathBuf::from("/v/a/one.insv"),
            there: true,
        },
        Recent {
            path: PathBuf::from("/v/b/one.insv"),
            there: false,
        },
    ];
    let s = State {
        recent: true,
        ..Default::default()
    };
    let lines = dump(&s, Os::Linux, &files);
    let at = lines
        .iter()
        .position(|l| l.starts_with("menu: file.recent |"))
        .unwrap();
    assert!(lines[at - 1].starts_with("menu: file.addrec |"));
    assert_eq!(
        &lines[at..at + 5],
        [
            "menu: file.recent | want \"Open Recent\" recent - 0x0 on - shown",
            "menu: file.recent.0 | want \"one.insv — a\" run: - 0x0 on - shown",
            "menu: file.recent.1 | want \"one.insv — b\" run: - 0x0 off - shown",
            "menu: file.recent.clear | want \"Clear Menu\" run: - 0x0 on - shown",
            "menu: file.close | want \"Close Window\" run: \"w\" 0x100000 on - shown",
        ]
    );
    let lines = dump(&State::default(), Os::Mac, &[]);
    let r: Vec<&String> = lines.iter().filter(|l| l.contains("file.recent")).collect();
    assert_eq!(
        r,
        [
            "menu: file.recent | want \"Open Recent\" recent - 0x0 on - shown",
            "menu: file.recent.clear | want \"Clear Menu\" run: - 0x0 off - shown",
        ]
    );
    // a modal state: the files and Clear Menu off, the submenu still opens
    let m = State { modal: true, ..s };
    let lines = dump(&m, Os::Linux, &files[..1]);
    let off = |id: &str| {
        lines
            .iter()
            .any(|l| l.starts_with(&format!("menu: {id} |")) && l.contains(" off "))
    };
    assert!(off("file.recent.0") && off("file.recent.clear") && !off("file.recent"));
}
