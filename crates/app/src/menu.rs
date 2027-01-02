//! The menus' command table, built on every OS: each command (`Cmd`) with its id, its US English title, what runs it
//! and its keys per OS (`BAR`), when it is enabled (`enabled`, over the published `State`) and what kind it is
//! (`kind`). Keys have one owner each: on Linux and Windows the keymap (`keymap`, at the start of each UI pass) takes
//! the table's Ctrl keys, matching their modifiers exactly, the digits by their position first; on macOS the menu bar
//! built from the table (`mac.rs`) takes the Cmd keys, the keymap none (before the bar is up, or under the hook's
//! `menubar=off`, winit's menu takes Cmd-Q, Cmd-H and Option-Cmd-H, and the keymap the rest with Cmd). Where no bar is
//! up the rail's logo opens the table as a popup (`popup.rs`), F10 too. Where the keymap runs, a focused text field
//! keeps its own keys (`Key.field`: Undo, Redo, Ctrl+W off macOS) and Cut, Copy, Paste and Select All are egui's
//! (`Key.egui`); macOS's bar takes those keys while its Edit items are enabled and hands them to egui (a field's Undo,
//! Redo and Select All injected, Cut, Copy and Paste as egui's `Request…` commands), egui-winit getting the key itself
//! only while the item is off. The plain keys (Space, S, K, Delete, the arrows) are the screens', which act only with
//! no widget focused, no popup open and no question up (`busy`; the macOS bar only shows them, while their menu is
//! open). Every command runs in `App::ui`, before the screens draw (`run.rs`): the keymap's at once, the popup's picks
//! in the next pass, the asks of the bar's items through the inbox (`inbox::Ask::Menu`), their Mark Highlight in
//! `logic`, as it needs no window. Keys injected for egui (`INJECT`: Undo, Redo and Select All for a text field, the
//! popup's ↓ after F10, the test hook's `keys=`) reach it in the next pass, through `App::raw_input_hook`; the keymap
//! never takes those for a text field (`fresh`).

#[cfg(target_os = "macos")]
pub mod mac;
pub mod popup;
pub mod run;
#[cfg(test)]
mod tests;

use crate::Tab;
use crate::camera::Conn;
use eframe::egui::{self, Event, Key as K, Modifiers};
use std::{
    borrow::Cow,
    collections::VecDeque,
    ffi::CStr,
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, AtomicU64, Ordering::Relaxed},
    },
};

/// A command of the menus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd {
    About,
    Settings,
    Quit,
    NewProject,
    Open,
    OpenProject,
    AddRecording,
    Close,
    Save,
    SaveAs,
    Export,
    Grab,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    Delete,
    SelectAll,
    /// a place of the rail, 0 (Library) to 4 (Activity)
    Place(u8),
    Browser,
    Refresh,
    ZoomIn,
    ZoomOut,
    ActualSize,
    FullScreen,
    PlayPause,
    /// a frame back (-1) or on (1)
    Frame(i8),
    /// a second back (-1) or on (1)
    Second(i8),
    Split,
    Key,
    Freeze,
    Duplicate,
    Earlier,
    Later,
    AddToTimeline,
    AutoEdit,
    Connect,
    Disconnect,
    /// the shutter, with the state its item showed ([`Shutter::code`]): it presses only while the shutter still is so
    /// (the table holds 0, which whoever sends it fills in)
    Shutter(u8),
    Highlight,
    Help,
    Keys,
    /// the Library's search field focused
    Find,
    /// Open Recent's n-th item, with the [`mark`] of the file it showed: it opens that file, wherever the list has it
    /// now, or nothing (the table holds no such item: the submenu is built from the recent list)
    Recent(u8, u64),
    ClearRecents,
    GoLive,
    StopLive,
}

/// The command's item id (the test hook's `menu=` names, the hook's lines): Open Recent's items are formatted
/// (`file.recent.<n>`), every other id static.
pub fn id(c: Cmd) -> Cow<'static, str> {
    let s = match c {
        Cmd::About => "app.about",
        Cmd::Settings => "app.settings",
        Cmd::Quit => "app.quit",
        Cmd::NewProject => "file.new",
        Cmd::Open => "file.open",
        Cmd::OpenProject => "file.openproject",
        Cmd::AddRecording => "file.addrec",
        Cmd::Close => "file.close",
        Cmd::Save => "file.save",
        Cmd::SaveAs => "file.saveas",
        Cmd::Export => "file.export",
        Cmd::Grab => "file.grab",
        Cmd::Undo => "edit.undo",
        Cmd::Redo => "edit.redo",
        Cmd::Cut => "edit.cut",
        Cmd::Copy => "edit.copy",
        Cmd::Paste => "edit.paste",
        Cmd::Delete => "edit.delete",
        Cmd::SelectAll => "edit.selectall",
        Cmd::Place(0) => "view.library",
        Cmd::Place(1) => "view.edit",
        Cmd::Place(2) => "view.camera",
        Cmd::Place(3) => "view.stream",
        Cmd::Place(_) => "view.activity",
        Cmd::Browser => "view.browser",
        Cmd::Refresh => "view.refresh",
        Cmd::ZoomIn => "view.zoomin",
        Cmd::ZoomOut => "view.zoomout",
        Cmd::ActualSize => "view.actual",
        Cmd::FullScreen => "view.full",
        Cmd::PlayPause => "play.play",
        Cmd::Frame(d) if d < 0 => "play.prev",
        Cmd::Frame(_) => "play.next",
        Cmd::Second(d) if d < 0 => "play.back",
        Cmd::Second(_) => "play.fwd",
        Cmd::Split => "clip.split",
        Cmd::Key => "clip.key",
        Cmd::Freeze => "clip.freeze",
        Cmd::Duplicate => "clip.dup",
        Cmd::Earlier => "clip.earlier",
        Cmd::Later => "clip.later",
        Cmd::AddToTimeline => "clip.add",
        Cmd::AutoEdit => "clip.auto",
        Cmd::Connect => "camera.connect",
        Cmd::Disconnect => "camera.disconnect",
        Cmd::Shutter(_) => "camera.shutter",
        Cmd::Highlight => "camera.highlight",
        Cmd::Help => "help.help",
        Cmd::Keys => "help.keys",
        Cmd::Find => "edit.find",
        Cmd::Recent(n, _) => return format!("{RECENT}.{n}").into(),
        Cmd::ClearRecents => "file.recent.clear",
        Cmd::GoLive => "stream.go",
        Cmd::StopLive => "stream.stop",
    };
    s.into()
}

/// File › Open Recent's id; its items' are `file.recent.<n>` and `file.recent.clear`.
pub const RECENT: &str = "file.recent";

/// An entry of File › Open Recent: a file of the Library's recent list (the user's opens, never an agent's), and
/// whether it is there (the Library greys one that is not, a card's while it is not mounted: its item is disabled).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recent {
    pub path: PathBuf,
    pub there: bool,
}

/// What an Open Recent item carries of its file ([`Cmd::Recent`]): its path's hash, so the file the item showed is the
/// one it opens, the list changed since or not ([`pick`]).
pub fn mark(p: &Path) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::hash::DefaultHasher::new();
    p.hash(&mut h);
    h.finish()
}

/// The file of `list` (the recent list as it is when the command runs) that an Open Recent item showed, by its mark
/// ([`mark`]): none once it left the list (Clear Menu, or pushed out), never another.
pub fn pick(list: &[PathBuf], mark: u64) -> Option<&PathBuf> {
    list.iter().find(|p| self::mark(p) == mark)
}

/// Open Recent's titles for `list`: each file's name, as macOS's apps show it; where two have the same name, " — " and
/// its folder's name, and where those are the same too, the folder's whole path.
pub fn recent_titles(list: &[Recent]) -> Vec<String> {
    let name = |p: &Path| p.file_name().map(|n| n.to_string_lossy().into_owned());
    let name = |p: &Path| name(p).unwrap_or_else(|| p.display().to_string());
    let dir = |p: &Path| p.parent().map(|d| d.to_path_buf()).unwrap_or_default();
    let short = |p: &Path| name(&dir(p));
    (list.iter())
        .map(|r| {
            let n = name(&r.path);
            let same: Vec<&Recent> = list.iter().filter(|x| name(&x.path) == n).collect();
            if same.len() < 2 {
                return n;
            }
            let d = short(&r.path);
            match same.iter().filter(|x| short(&x.path) == d).count() {
                1 => format!("{n} — {d}"),
                _ => format!("{n} — {}", dir(&r.path).display()),
            }
        })
        .collect()
}

/// Open Recent's entries as the last UI pass published them, when they changed ([`publish_recents`]): macOS's bar
/// builds its submenu from them as it opens (`menuNeedsUpdate:`), the test hook's dump reads them. The main thread
/// writes them, and reads them for the bar: the lock never waits there.
static RECENTS: Mutex<Vec<Recent>> = Mutex::new(Vec::new());

fn recents_lock() -> std::sync::MutexGuard<'static, Vec<Recent>> {
    RECENTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Open Recent's entries now (`App::ui`, once they changed).
pub fn publish_recents(v: &[Recent]) {
    *recents_lock() = v.to_vec()
}

/// Open Recent's entries as published last.
pub fn recents() -> Vec<Recent> {
    recents_lock().clone()
}

/// What the logo's popup found as it opened (`popup.rs`): the focused widget, which gets the focus back once it closed,
/// and the text state, which its items and a pick of one follow (opening it takes the focus from a text field).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Found {
    pub focus: Option<egui::Id>,
    pub text: bool,
    pub copy: bool,
}

impl Found {
    /// `s` with the text state found.
    pub fn over(&self, s: State) -> State {
        State {
            text: self.text,
            copy: self.copy,
            ..s
        }
    }
}

/// A queued command (`App.due`), run by the next `ui` pass; a popup's pick with what the popup had found.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Due {
    pub cmd: Cmd,
    pub found: Option<Found>,
}

impl Due {
    /// The state it runs against: `fresh`, a popup's pick's with the text state its item was shown with.
    pub fn state(&self, fresh: State) -> State {
        self.found.map_or(fresh, |f| f.over(fresh))
    }
}

/// The OS whose keys apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Os {
    Mac,
    Linux,
    Windows,
}

/// This build's.
pub const OS: Os = if cfg!(target_os = "macos") {
    Os::Mac
} else if cfg!(windows) {
    Os::Windows
} else {
    Os::Linux
};

/// A key: `cmd` is egui's COMMAND (Cmd on macOS, Ctrl elsewhere); `ctrl` macOS's Control. `field`: a focused text
/// field keeps it (the keymap leaves it then). `egui`: egui's own (Cut, Copy, Paste, Select All), shown and never
/// matched by the keymap.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    pub cmd: bool,
    pub shift: bool,
    pub alt: bool,
    pub ctrl: bool,
    pub key: K,
    pub field: bool,
    pub egui: bool,
}

/// How [`Key::matches`] reads an event: its key's position (`physical_key`) or its logical key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum By {
    Physical,
    Logical,
}

/// NSEventModifierFlags' bits (AppKit's key equivalent masks).
pub const SHIFT: u64 = 1 << 17;
pub const CONTROL: u64 = 1 << 18;
pub const OPTION: u64 = 1 << 19;
pub const COMMAND: u64 = 1 << 20;

/// The function keys.
fn fkey(k: K) -> Option<u8> {
    let f = [
        K::F1,
        K::F2,
        K::F3,
        K::F4,
        K::F5,
        K::F6,
        K::F7,
        K::F8,
        K::F9,
        K::F10,
        K::F11,
        K::F12,
    ];
    f.iter().position(|x| *x == k).map(|i| i as u8 + 1)
}

impl Key {
    /// `k` alone: a plain key, or a function key.
    pub const fn plain(k: K) -> Key {
        Key {
            cmd: false,
            shift: false,
            alt: false,
            ctrl: false,
            key: k,
            field: false,
            egui: false,
        }
    }

    /// Cmd (Ctrl off macOS) with `k`.
    pub const fn cmd(k: K) -> Key {
        Key {
            cmd: true,
            ..Key::plain(k)
        }
    }

    pub const fn shift(self) -> Key {
        Key {
            shift: true,
            ..self
        }
    }

    pub const fn alt(self) -> Key {
        Key { alt: true, ..self }
    }

    /// macOS's Control too.
    pub const fn ctrl(self) -> Key {
        Key { ctrl: true, ..self }
    }

    /// A focused text field keeps it.
    pub const fn field(self) -> Key {
        Key {
            field: true,
            ..self
        }
    }

    /// egui's own: never matched by the keymap.
    pub const fn egui(self) -> Key {
        Key { egui: true, ..self }
    }

    /// No Cmd, Ctrl, Control or Alt, and no function key: the screens' (shown in the menus, never matched).
    pub fn bare(&self) -> bool {
        !self.cmd && !self.ctrl && !self.alt && fkey(self.key).is_none()
    }

    /// Whether `e` presses this key as AppKit matches a key equivalent, on `os`, by one key of the event (`by`): Cmd
    /// (Ctrl off macOS) and on macOS Control as the key's, Alt exactly, Shift exactly but for the keys some layouts
    /// type with Shift (Plus, Equals, Minus, Comma, Questionmark; by the logical key only). Never an `egui` key. The
    /// order across keys (the digits by position first) is [`keymap`]'s.
    pub fn matches(&self, e: &Event, os: Os, by: By) -> bool {
        let Event::Key {
            key,
            physical_key,
            pressed: true,
            modifiers: m,
            ..
        } = e
        else {
            return false;
        };
        if self.egui {
            return false;
        }
        let hit = match by {
            By::Physical => *physical_key == Some(self.key),
            By::Logical => *key == self.key,
        };
        let cmd = match os {
            Os::Mac => m.command == self.cmd && m.ctrl == self.ctrl,
            _ => (m.command || m.ctrl) == (self.cmd || self.ctrl),
        };
        let loose = by == By::Logical
            && matches!(
                self.key,
                K::Plus | K::Equals | K::Minus | K::Comma | K::Questionmark
            );
        let shift = m.shift == self.shift || (loose && m.shift && !self.shift);
        hit && cmd && m.alt == self.alt && shift
    }

    /// The key as Help and the menus write it on `os`: macOS "Control+", "Option+", "Cmd+", "Shift+", elsewhere
    /// "Ctrl+", "Alt+", "Shift+"; "Plus", "Minus", "Space", "Delete" (⌫ on macOS), arrows, letters as capitals.
    pub fn text(&self, os: Os) -> String {
        let mac = os == Os::Mac;
        let mut s = String::new();
        if mac && self.ctrl {
            s += "Control+";
        }
        if !mac && (self.cmd || self.ctrl) {
            s += "Ctrl+";
        }
        if self.alt {
            s += if mac { "Option+" } else { "Alt+" };
        }
        if mac && self.cmd {
            s += "Cmd+";
        }
        if self.shift {
            s += "Shift+";
        }
        s += match self.key {
            K::Plus => "Plus",
            K::Minus => "Minus",
            K::Equals => "=",
            K::Comma => ",",
            K::Questionmark => "?",
            K::Space => "Space",
            K::Delete => "Delete",
            K::Backspace if mac => "⌫",
            K::ArrowLeft => "←",
            K::ArrowRight => "→",
            k => k.name(),
        };
        s
    }

    /// The key as an AppKit key equivalent: its characters and modifier mask (`SHIFT`, `CONTROL`, `OPTION`,
    /// `COMMAND`), e.g. Control-Cmd-F `("f", CONTROL | COMMAND)`, ← `("\u{F702}", 0)`.
    pub fn appkit(&self) -> (String, u64) {
        let c = match self.key {
            K::Plus => "+".into(),
            K::Minus => "-".into(),
            K::Equals => "=".into(),
            K::Comma => ",".into(),
            K::Questionmark => "?".into(),
            K::Space => " ".into(),
            K::Backspace => "\u{8}".into(),
            K::Delete => "\u{F728}".into(),
            K::ArrowLeft => "\u{F702}".into(),
            K::ArrowRight => "\u{F703}".into(),
            k => match fkey(k) {
                // NSF1FunctionKey and on
                Some(n) => char::from_u32(0xF703 + n as u32).unwrap().to_string(),
                None => k.name().to_lowercase(),
            },
        };
        let mask = [
            (self.shift, SHIFT),
            (self.ctrl, CONTROL),
            (self.alt, OPTION),
            (self.cmd, COMMAND),
        ];
        (c, mask.iter().filter(|m| m.0).map(|m| m.1).sum())
    }
}

/// An item's keys: none, the same on every OS, or macOS's and the others'.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Keys {
    None,
    All(Key),
    Os {
        mac: Option<Key>,
        other: Option<Key>,
    },
}

impl Keys {
    /// The key on `os`.
    pub fn on(&self, os: Os) -> Option<Key> {
        match *self {
            Keys::None => None,
            Keys::All(k) => Some(k),
            Keys::Os { mac, other } => match os {
                Os::Mac => mac,
                _ => other,
            },
        }
    }
}

/// What an item does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Do {
    /// ours: `run`
    App(Cmd),
    /// macOS: a nil-target action, AppKit's (or our responder's); elsewhere the command, or nothing (macOS only)
    Nil(&'static CStr, Option<Cmd>),
    /// macOS: `terminate:`, rerouted to the window's close (`finder.rs`); elsewhere the window's close
    Quit,
    /// macOS: the Services submenu
    Services,
    /// File › Open Recent: a submenu of the recent list's files ([`Cmd::Recent`]) and Clear Menu
    /// ([`Cmd::ClearRecents`]), built as it opens (macOS's `menuNeedsUpdate:`; the popup as it draws) from the entries
    /// published last
    Recent,
    Sep,
}

/// A menu item. `also`: its second keys, per OS (Redo's Cmd+Y, Zoom In's Cmd+=, Refresh's F5 off macOS).
#[derive(Clone, Copy, Debug)]
pub struct Item {
    pub id: &'static str,
    pub title: &'static str,
    pub run: Do,
    pub keys: Keys,
    pub also: &'static [Keys],
    pub mac_only: bool,
}

impl Item {
    /// The command it runs, if one of ours.
    pub fn cmd(&self) -> Option<Cmd> {
        match self.run {
            Do::App(c) | Do::Nil(_, Some(c)) => Some(c),
            Do::Quit => Some(Cmd::Quit),
            _ => None,
        }
    }
}

/// A menu of the bar.
#[derive(Clone, Copy, Debug)]
pub struct Menu {
    pub id: &'static str,
    pub title: &'static str,
    pub items: &'static [Item],
}

const fn item(id: &'static str, title: &'static str, c: Cmd, keys: Keys) -> Item {
    Item {
        id,
        title,
        run: Do::App(c),
        keys,
        also: &[],
        mac_only: false,
    }
}

const fn nil(id: &'static str, title: &'static str, s: &'static CStr, c: Cmd, keys: Keys) -> Item {
    Item {
        run: Do::Nil(s, Some(c)),
        ..item(id, title, c, keys)
    }
}

/// macOS's own item: a nil-target action, no command of ours.
const fn appkit(id: &'static str, title: &'static str, s: &'static CStr, keys: Keys) -> Item {
    Item {
        id,
        title,
        run: Do::Nil(s, None),
        keys,
        also: &[],
        mac_only: true,
    }
}

const SEP: Item = Item {
    id: "-",
    title: "",
    run: Do::Sep,
    keys: Keys::None,
    also: &[],
    mac_only: false,
};

const fn all(k: Key) -> Keys {
    Keys::All(k)
}

/// macOS's key, none elsewhere.
const fn mac(k: Key) -> Keys {
    Keys::Os {
        mac: Some(k),
        other: None,
    }
}

const fn os(m: Key, o: Key) -> Keys {
    Keys::Os {
        mac: Some(m),
        other: Some(o),
    }
}

/// The bar, in order: x5desk, File, Edit, View, Playback, Clip, Camera, Stream, Window, Help.
pub static BAR: [Menu; 10] = [
    Menu {
        id: "app",
        title: "x5desk",
        items: &[
            item("app.about", "About x5desk", Cmd::About, Keys::None),
            SEP,
            item(
                "app.settings",
                "Settings…",
                Cmd::Settings,
                all(Key::cmd(K::Comma)),
            ),
            SEP,
            Item {
                id: "app.services",
                title: "Services",
                run: Do::Services,
                keys: Keys::None,
                also: &[],
                mac_only: true,
            },
            SEP,
            appkit("app.hide", "Hide x5desk", c"hide:", mac(Key::cmd(K::H))),
            appkit(
                "app.hideothers",
                "Hide Others",
                c"hideOtherApplications:",
                mac(Key::cmd(K::H).alt()),
            ),
            appkit(
                "app.showall",
                "Show All",
                c"unhideAllApplications:",
                Keys::None,
            ),
            SEP,
            Item {
                id: "app.quit",
                title: "Quit x5desk",
                run: Do::Quit,
                keys: all(Key::cmd(K::Q)),
                also: &[],
                mac_only: false,
            },
        ],
    },
    Menu {
        id: "file",
        title: "File",
        items: &[
            item(
                "file.new",
                "New Project",
                Cmd::NewProject,
                all(Key::cmd(K::N)),
            ),
            item("file.open", "Open…", Cmd::Open, all(Key::cmd(K::O))),
            item(
                "file.openproject",
                "Open Project…",
                Cmd::OpenProject,
                Keys::None,
            ),
            item(
                "file.addrec",
                "Add Recording…",
                Cmd::AddRecording,
                Keys::None,
            ),
            Item {
                id: RECENT,
                title: "Open Recent",
                run: Do::Recent,
                keys: Keys::None,
                also: &[],
                mac_only: false,
            },
            SEP,
            // Ctrl+W deletes a word in a focused text field off macOS
            item(
                "file.close",
                "Close Window",
                Cmd::Close,
                os(Key::cmd(K::W), Key::cmd(K::W).field()),
            ),
            item("file.save", "Save Project", Cmd::Save, all(Key::cmd(K::S))),
            item(
                "file.saveas",
                "Save Project As…",
                Cmd::SaveAs,
                all(Key::cmd(K::S).shift()),
            ),
            SEP,
            item("file.export", "Export…", Cmd::Export, all(Key::cmd(K::E))),
            item("file.grab", "Grab Still", Cmd::Grab, Keys::None),
        ],
    },
    Menu {
        id: "edit",
        title: "Edit",
        items: &[
            nil(
                "edit.undo",
                "Undo",
                c"undo:",
                Cmd::Undo,
                all(Key::cmd(K::Z).field()),
            ),
            Item {
                also: &[all(Key::cmd(K::Y).field())],
                ..nil(
                    "edit.redo",
                    "Redo",
                    c"redo:",
                    Cmd::Redo,
                    all(Key::cmd(K::Z).shift().field()),
                )
            },
            SEP,
            nil(
                "edit.cut",
                "Cut",
                c"cut:",
                Cmd::Cut,
                all(Key::cmd(K::X).egui()),
            ),
            nil(
                "edit.copy",
                "Copy",
                c"copy:",
                Cmd::Copy,
                all(Key::cmd(K::C).egui()),
            ),
            nil(
                "edit.paste",
                "Paste",
                c"paste:",
                Cmd::Paste,
                all(Key::cmd(K::V).egui()),
            ),
            item(
                "edit.delete",
                "Delete",
                Cmd::Delete,
                os(Key::plain(K::Backspace), Key::plain(K::Delete)),
            ),
            nil(
                "edit.selectall",
                "Select All",
                c"selectAll:",
                Cmd::SelectAll,
                all(Key::cmd(K::A).egui()),
            ),
            SEP,
            item("edit.find", "Find…", Cmd::Find, all(Key::cmd(K::F))),
        ],
    },
    Menu {
        id: "view",
        title: "View",
        items: &[
            item(
                "view.library",
                "Library",
                Cmd::Place(0),
                all(Key::cmd(K::Num1)),
            ),
            item("view.edit", "Edit", Cmd::Place(1), all(Key::cmd(K::Num2))),
            item(
                "view.camera",
                "Camera",
                Cmd::Place(2),
                all(Key::cmd(K::Num3)),
            ),
            item(
                "view.stream",
                "Stream",
                Cmd::Place(3),
                all(Key::cmd(K::Num4)),
            ),
            item(
                "view.activity",
                "Activity",
                Cmd::Place(4),
                all(Key::cmd(K::Num5)),
            ),
            item("view.browser", "Back to Browser", Cmd::Browser, Keys::None),
            Item {
                also: &[Keys::Os {
                    mac: None,
                    other: Some(Key::plain(K::F5)),
                }],
                ..item("view.refresh", "Refresh", Cmd::Refresh, all(Key::cmd(K::R)))
            },
            SEP,
            Item {
                also: &[all(Key::cmd(K::Equals))],
                ..item(
                    "view.zoomin",
                    "Zoom In",
                    Cmd::ZoomIn,
                    all(Key::cmd(K::Plus)),
                )
            },
            item(
                "view.zoomout",
                "Zoom Out",
                Cmd::ZoomOut,
                all(Key::cmd(K::Minus)),
            ),
            item(
                "view.actual",
                "Actual Size",
                Cmd::ActualSize,
                all(Key::cmd(K::Num0)),
            ),
            SEP,
            // not AppKit's `toggleFullScreen:`, whose item it makes show Fn-F, a key not every keyboard has
            item(
                "view.full",
                "Enter Full Screen",
                Cmd::FullScreen,
                os(Key::cmd(K::F).ctrl(), Key::plain(K::F11)),
            ),
        ],
    },
    Menu {
        id: "play",
        title: "Playback",
        items: &[
            item(
                "play.play",
                "Play",
                Cmd::PlayPause,
                all(Key::plain(K::Space)),
            ),
            SEP,
            item(
                "play.prev",
                "Previous Frame",
                Cmd::Frame(-1),
                all(Key::plain(K::ArrowLeft)),
            ),
            item(
                "play.next",
                "Next Frame",
                Cmd::Frame(1),
                all(Key::plain(K::ArrowRight)),
            ),
            item(
                "play.back",
                "Back One Second",
                Cmd::Second(-1),
                all(Key::plain(K::ArrowLeft).shift()),
            ),
            item(
                "play.fwd",
                "Forward One Second",
                Cmd::Second(1),
                all(Key::plain(K::ArrowRight).shift()),
            ),
        ],
    },
    Menu {
        id: "clip",
        title: "Clip",
        items: &[
            item(
                "clip.split",
                "Split Clip",
                Cmd::Split,
                all(Key::plain(K::S)),
            ),
            item(
                "clip.key",
                "Add Reframing Key",
                Cmd::Key,
                all(Key::plain(K::K)),
            ),
            item("clip.freeze", "Add Freeze Frame", Cmd::Freeze, Keys::None),
            SEP,
            item("clip.dup", "Duplicate Clip", Cmd::Duplicate, Keys::None),
            item(
                "clip.earlier",
                "Move Clip Earlier",
                Cmd::Earlier,
                Keys::None,
            ),
            item("clip.later", "Move Clip Later", Cmd::Later, Keys::None),
            SEP,
            item(
                "clip.add",
                "Add to Timeline",
                Cmd::AddToTimeline,
                Keys::None,
            ),
            item("clip.auto", "Auto Edit", Cmd::AutoEdit, Keys::None),
        ],
    },
    Menu {
        id: "camera",
        title: "Camera",
        items: &[
            item("camera.connect", "Connect", Cmd::Connect, Keys::None),
            item(
                "camera.disconnect",
                "Disconnect",
                Cmd::Disconnect,
                Keys::None,
            ),
            SEP,
            item(
                "camera.shutter",
                "Take Photo",
                Cmd::Shutter(0),
                all(Key::plain(K::Space)),
            ),
            item(
                "camera.highlight",
                "Mark Highlight",
                Cmd::Highlight,
                Keys::None,
            ),
        ],
    },
    Menu {
        id: "stream",
        title: "Stream",
        items: &[
            item("stream.go", "Go Live", Cmd::GoLive, Keys::None),
            item("stream.stop", "Stop Streaming", Cmd::StopLive, Keys::None),
        ],
    },
    Menu {
        id: "window",
        title: "Window",
        items: &[
            appkit(
                "window.min",
                "Minimize",
                c"performMiniaturize:",
                mac(Key::cmd(K::M)),
            ),
            appkit("window.zoom", "Zoom", c"performZoom:", Keys::None),
            SEP,
            appkit(
                "window.front",
                "Bring All to Front",
                c"arrangeInFront:",
                Keys::None,
            ),
        ],
    },
    Menu {
        id: "help",
        title: "Help",
        items: &[
            item(
                "help.help",
                "x5desk Help",
                Cmd::Help,
                os(Key::cmd(K::Questionmark), Key::plain(K::F1)),
            ),
            item("help.keys", "Keyboard Shortcuts", Cmd::Keys, Keys::None),
        ],
    },
];

/// Every item of the bar, separators included, in order.
pub fn items() -> impl Iterator<Item = &'static Item> {
    BAR.iter().flat_map(|m| m.items)
}

/// The item of id `id`.
pub fn find(id: &str) -> Option<&'static Item> {
    items().find(|i| i.id == id && i.run != Do::Sep)
}

/// What a command is to a window that is minimised or hidden: macOS's bar's alone, as the keymap and the popup act only
/// in a window that shows.
#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// it shows something: the window is brought back first
    Shows,
    /// it acts on the window's content: dropped while the window is hidden
    Content,
    /// it needs no window: run in `logic`
    Device,
    /// Quit
    Always,
}

#[cfg(any(target_os = "macos", test))]
pub fn kind(c: Cmd) -> Kind {
    match c {
        Cmd::About
        | Cmd::Settings
        | Cmd::Help
        | Cmd::Keys
        | Cmd::Place(_)
        | Cmd::NewProject
        | Cmd::Open
        | Cmd::OpenProject
        | Cmd::AddRecording
        | Cmd::Save
        | Cmd::SaveAs
        | Cmd::Find
        | Cmd::Recent(..)
        | Cmd::ClearRecents
        | Cmd::Connect
        | Cmd::Disconnect
        | Cmd::GoLive
        | Cmd::StopLive => Kind::Shows,
        Cmd::Highlight => Kind::Device,
        Cmd::Quit => Kind::Always,
        _ => Kind::Content,
    }
}

/// What `logic` does with an ask for a command ([`taken`]).
#[cfg(any(target_os = "macos", test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Taken {
    /// run at once, against the state the last UI pass published
    Now,
    /// dropped: on the content of a window that is hidden
    Dropped,
    /// for the next UI pass; a minimised window restored first, focused once it shows
    Queued { restore: bool, focus: bool },
}

/// What `logic` does with an ask for a command of kind `k` through the inbox (macOS's bar), the window hidden (`hid`),
/// minimised (`min`), shown for it already (`fronted`, the bar's `run:`).
#[cfg(any(target_os = "macos", test))]
pub fn taken(k: Kind, hid: bool, min: bool, fronted: bool) -> Taken {
    let shows = k == Kind::Shows;
    match k {
        Kind::Device => Taken::Now,
        Kind::Content if hid => Taken::Dropped,
        _ => Taken::Queued {
            restore: shows && min,
            focus: shows && (min || fronted),
        },
    }
}

/// What the shutter says it does: its item's title, a press's `want` ([`Cmd::Shutter`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shutter {
    Photo,
    Start(Run),
    Stop(Run),
    /// the self-timer runs
    Cancel,
}

/// What a recording mode's shutter starts or stops.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Run {
    Rec,
    Lapse,
    Interval,
    Star,
}

const RUNS: [Run; 4] = [Run::Rec, Run::Lapse, Run::Interval, Run::Star];

impl Shutter {
    /// As one byte, never 0 (a command's placeholder).
    pub fn code(self) -> u8 {
        match self {
            Shutter::Photo => 1,
            Shutter::Cancel => 2,
            Shutter::Start(r) => 4 + r as u8,
            Shutter::Stop(r) => 8 + r as u8,
        }
    }

    pub fn of(c: u8) -> Option<Shutter> {
        match c {
            1 => Some(Shutter::Photo),
            2 => Some(Shutter::Cancel),
            4..=7 => Some(Shutter::Start(RUNS[c as usize - 4])),
            8..=11 => Some(Shutter::Stop(RUNS[c as usize - 8])),
            _ => None,
        }
    }

    fn title(self) -> &'static str {
        match self {
            Shutter::Photo => "Take Photo",
            Shutter::Cancel => "Cancel Self-Timer",
            Shutter::Start(Run::Rec) => "Start Recording",
            Shutter::Start(Run::Lapse) => "Start Timelapse",
            Shutter::Start(Run::Interval) => "Start Interval",
            Shutter::Start(Run::Star) => "Start Starlapse",
            Shutter::Stop(Run::Rec) => "Stop Recording",
            Shutter::Stop(Run::Lapse) => "Stop Timelapse",
            Shutter::Stop(Run::Interval) => "Stop Interval",
            Shutter::Stop(Run::Star) => "Stop Starlapse",
        }
    }
}

/// What the Library's Viewer shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    /// the browser
    #[default]
    None,
    Player,
    Movie,
    Photo,
}

/// What the enabled rules, the titles and the checkmarks read: published by each UI pass at its end ([`publish`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct State {
    pub tab: Tab,
    /// the Export sheet or a question shows (the quit question, the unsaved project's, Stop agents' jobs, Disconnect,
    /// the camera's and Bluetooth's as drawn, a start's alert on the GPU while it asks)
    pub modal: bool,
    /// a text field has the focus; text to copy is selected (in it, or in a label)
    pub text: bool,
    pub copy: bool,
    pub full: bool,
    /// the Viewer: what it shows, whether it exports, whether its player has its main file; playing (Viewer or Edit)
    pub view: View,
    pub export: bool,
    pub main: bool,
    pub playing: bool,
    /// the editor: clips on the timeline, one selected (the first, the last), undo and redo, changes not saved
    pub clips: bool,
    pub sel: bool,
    pub first: bool,
    pub last: bool,
    pub undo: bool,
    pub redo: bool,
    pub modified: bool,
    /// the camera: its connection, on USB in app mode, a card's album shows
    pub conn: Conn,
    pub plug: bool,
    pub card: bool,
    /// the shutter as drawn in the last pass, usable; recording in a mode that marks highlights
    pub shutter: Option<Shutter>,
    pub rec: bool,
    /// the Library's recent list has a file (Open Recent's Clear Menu)
    pub recent: bool,
    /// the Stream place: live (Go live on), an output ready for Go live (its button's condition)
    pub live: bool,
    pub can_live: bool,
}

impl Default for State {
    fn default() -> State {
        State {
            tab: Tab::Library,
            modal: false,
            text: false,
            copy: false,
            full: false,
            view: View::None,
            export: false,
            main: false,
            playing: false,
            clips: false,
            sel: false,
            first: false,
            last: false,
            undo: false,
            redo: false,
            modified: false,
            conn: Conn::Off,
            plug: false,
            card: false,
            shutter: None,
            rec: false,
            recent: false,
            live: false,
            can_live: false,
        }
    }
}

/// Whether the screens' plain keys wait: a widget has the focus (a text field, a button reached by Tab), a popup is
/// open (a menu, a combo box) or a question showed in the last pass (an `egui::Modal`: the camera's and Bluetooth's are
/// drawn in the screen itself), whose keys they are then.
pub fn busy(ctx: &egui::Context) -> bool {
    ctx.memory(|m| m.focused().is_some() || m.top_modal_layer().is_some())
        || egui::Popup::is_any_open(ctx)
}

/// Whether text is selected in a label (a press anywhere else takes it away).
pub fn selected(ctx: &egui::Context) -> bool {
    use egui::text_selection::LabelSelectionState;
    ctx.with_plugin(|s: &mut LabelSelectionState| s.has_selection()) == Some(true)
}

/// Whether a key with `m` held is a plain one on `os`: no Cmd (Ctrl off macOS; macOS's Control alone leaves it plain,
/// as before the table, whose keys with Control have Cmd too), and off macOS no Alt, whose Space opens the window's own
/// menu there.
fn plain(m: &Modifiers, os: Os) -> bool {
    !m.command && (os == Os::Mac || !m.alt)
}

/// Whether plain key `k` was pressed in input `i` (repeats too; [`plain`]): with Shift or not.
pub fn bare(i: &egui::InputState, k: K) -> Option<bool> {
    i.events.iter().find_map(|e| match e {
        Event::Key {
            key,
            pressed: true,
            modifiers: m,
            ..
        } if *key == k && plain(m, OS) => Some(m.shift),
        _ => None,
    })
}

/// The rail's screens in [`Tab`]'s order.
const TABS: [Tab; 7] = [
    Tab::Library,
    Tab::Editor,
    Tab::Camera,
    Tab::Live,
    Tab::Activity,
    Tab::Settings,
    Tab::Help,
];
const VIEWS: [View; 4] = [View::None, View::Player, View::Movie, View::Photo];
const CONNS: [Conn; 3] = [Conn::Off, Conn::Connecting, Conn::On];

impl State {
    pub fn pack(&self) -> u64 {
        let f = [
            self.modal,
            self.text,
            self.copy,
            self.full,
            self.export,
            self.main,
            self.playing,
            self.clips,
            self.sel,
            self.first,
            self.last,
            self.undo,
            self.redo,
            self.modified,
            self.plug,
            self.card,
            self.rec,
            self.recent,
            self.live,
            self.can_live,
        ];
        let tab = TABS.iter().position(|t| *t == self.tab).unwrap_or(0) as u64;
        let view = VIEWS.iter().position(|v| *v == self.view).unwrap_or(0) as u64;
        let conn = CONNS.iter().position(|c| *c == self.conn).unwrap_or(0) as u64;
        let shutter = self.shutter.map_or(0, Shutter::code) as u64;
        let flags = (f.iter().enumerate()).fold(0, |a, (i, b)| a | (*b as u64) << i);
        flags | tab << 20 | view << 23 | conn << 25 | shutter << 27
    }

    pub fn unpack(b: u64) -> State {
        let f = |i: u32| b >> i & 1 == 1;
        State {
            modal: f(0),
            text: f(1),
            copy: f(2),
            full: f(3),
            export: f(4),
            main: f(5),
            playing: f(6),
            clips: f(7),
            sel: f(8),
            first: f(9),
            last: f(10),
            undo: f(11),
            redo: f(12),
            modified: f(13),
            plug: f(14),
            card: f(15),
            rec: f(16),
            recent: f(17),
            live: f(18),
            can_live: f(19),
            tab: TABS[(b >> 20 & 7) as usize % TABS.len()],
            view: VIEWS[(b >> 23 & 3) as usize],
            conn: CONNS[(b >> 25 & 3) as usize % CONNS.len()],
            shutter: Shutter::of((b >> 27 & 15) as u8),
        }
    }
}

/// The state as the last UI pass published it.
static STATE: AtomicU64 = AtomicU64::new(0);

/// A UI pass's state, for validation and the test hooks' threads.
pub fn publish(s: State) {
    STATE.store(s.pack(), Relaxed)
}

/// The state the last UI pass published.
pub fn state() -> State {
    State::unpack(STATE.load(Relaxed))
}

/// macOS: the menu bar of the table's is up with the egui window found ([`mac::install`]), which takes the keys: the
/// keymap takes none then.
static NATIVE: AtomicBool = AtomicBool::new(false);

pub fn native() -> bool {
    NATIVE.load(Relaxed)
}

/// Whether command `c` may run in state `s`. A modal state leaves Quit, zoom, full screen and text editing.
pub fn enabled(c: Cmd, s: &State) -> bool {
    let m = !s.modal;
    let (lib, ed) = (s.tab == Tab::Library, s.tab == Tab::Editor);
    let played = (lib && matches!(s.view, View::Player | View::Movie)) || (ed && s.clips);
    match c {
        Cmd::Quit | Cmd::ZoomIn | Cmd::ZoomOut | Cmd::ActualSize | Cmd::FullScreen => true,
        Cmd::Cut | Cmd::Paste | Cmd::SelectAll => s.text,
        Cmd::Copy => s.copy,
        Cmd::Undo => s.text || (m && ed && s.undo),
        Cmd::Redo => s.text || (m && ed && s.redo),
        _ if s.modal => false,
        Cmd::Save => s.modified,
        Cmd::SaveAs => s.clips || s.modified,
        Cmd::Export => (lib && s.export) || (ed && s.clips),
        Cmd::Grab => lib && s.view == View::Player && s.export,
        Cmd::Delete => ed && s.sel && !s.text,
        Cmd::Browser => lib && s.view != View::None,
        Cmd::Refresh => lib && (s.conn != Conn::Off || s.card),
        Cmd::PlayPause | Cmd::Frame(_) => played,
        Cmd::Second(_) => (lib && s.view == View::Player) || (ed && s.clips),
        Cmd::Split | Cmd::Key | Cmd::Freeze => ed && s.clips,
        Cmd::Duplicate => ed && s.sel,
        Cmd::Earlier => ed && s.sel && !s.first,
        Cmd::Later => ed && s.sel && !s.last,
        Cmd::AddToTimeline | Cmd::AutoEdit => lib && s.view == View::Player && s.main,
        Cmd::Connect => s.conn == Conn::Off && s.plug,
        Cmd::Disconnect => s.conn != Conn::Off,
        Cmd::Shutter(_) => s.tab == Tab::Camera && s.shutter.is_some(),
        Cmd::Highlight => s.rec,
        // the item of a file gone is off too: its entry says so (`Recent::there`), which the menus read
        Cmd::Recent(..) => true,
        Cmd::ClearRecents => s.recent,
        Cmd::GoLive => !s.live && s.can_live,
        Cmd::StopLive => s.live,
        _ => true,
    }
}

/// An item's title (source text) in state `s`: Play or Pause, the shutter's words, Enter or Exit Full Screen.
pub fn title(i: &Item, s: &State) -> &'static str {
    match i.run {
        Do::App(Cmd::PlayPause) if s.playing => "Pause",
        Do::App(Cmd::Shutter(_)) => s.shutter.map_or(i.title, Shutter::title),
        Do::App(Cmd::FullScreen) if s.full => "Exit Full Screen",
        _ => i.title,
    }
}

/// Whether the item carries a checkmark: the current place.
pub fn checked(i: &Item, s: &State) -> bool {
    matches!(i.run, Do::App(Cmd::Place(p)) if p as usize == crate::place(s.tab))
}

/// The table's keys the keymap takes on `os`, with their command, most modifiers first: those of our commands that are
/// no plain key and not egui's; on macOS (without the bar: before it is up, `menubar=off`) not Quit's, which winit's
/// menu takes (with Cmd-H and Option-Cmd-H). Built once per OS.
fn owned(os: Os) -> &'static [(Key, Cmd)] {
    static OWNED: [OnceLock<Vec<(Key, Cmd)>>; 3] = [const { OnceLock::new() }; 3];
    OWNED[os as usize].get_or_init(|| build(os))
}

fn build(os: Os) -> Vec<(Key, Cmd)> {
    let mut v: Vec<(Key, Cmd)> = items()
        .filter_map(|i| match i.run {
            Do::Quit if os == Os::Mac => None,
            _ => Some((i, i.cmd()?)),
        })
        .flat_map(|(i, c)| {
            let keys = std::iter::once(&i.keys).chain(i.also);
            keys.filter_map(move |k| k.on(os).map(|k| (k, c)))
        })
        .filter(|(k, _)| !k.bare() && !k.egui)
        .collect();
    v.sort_by_key(|(k, _)| {
        std::cmp::Reverse(k.cmd as u8 + k.shift as u8 + k.alt as u8 + k.ctrl as u8)
    });
    v
}

/// What the keymap found in a pass's events: the commands to run (enabled ones), and F10 alone (no modifier) with no
/// modal state (the logo's menu).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Keymap {
    pub cmds: Vec<Cmd>,
    pub f10: bool,
}

/// The keymap: the table's keys in `ctx`'s events on `os`, matched as AppKit matches key equivalents (exact
/// modifiers), each taken from the events whether its command is enabled in `s` or not (a disabled one runs nothing,
/// and nothing else acts on it; macOS's bar, with which the keymap is off, leaves a disabled item's key to the view
/// instead, `mac.rs`): the digit keys (the places, Actual Size) by their position first (not a
/// keypad's with Num Lock off, whose logical key is an arrow or the like), then every key by its logical key
/// ([`Key::matches`]). A field key is left to a focused text field (`s.text`), egui's own keys, plain keys and the
/// keys injected for egui (`inj`, [`fresh`]) always. F10 alone (no modifier) is taken too, its repeats with no effect.
/// With a menu bar of ours up (`native`) it takes nothing.
pub fn keymap(ctx: &egui::Context, s: &State, native: bool, os: Os, mut inj: Vec<Event>) -> Keymap {
    let mut k = Keymap::default();
    if native {
        return k;
    }
    let keys = owned(os);
    let digit = |c: &Cmd| matches!(c, Cmd::Place(_) | Cmd::ActualSize);
    ctx.input_mut(|i| {
        i.events.retain(|e| {
            // a key a menu handed to a text field, whether that still has the focus or not
            if let Some(j) = inj.iter().position(|x| x == e) {
                inj.swap_remove(j);
                return true;
            }
            let Event::Key {
                key,
                pressed: true,
                modifiers,
                repeat,
                ..
            } = e
            else {
                return true;
            };
            if *key == K::F10 && modifiers.is_none() {
                // held, it opens the popup once
                k.f10 |= !s.modal && !repeat;
                return false;
            }
            // the digits by position only while the key is no other: Num Lock off, the keypad's 0 to 5 keep their
            // position (egui-winit's `Num0`–`Num5`) but are Insert, End, ↓, PageDown, ← and Windows' Clear (Linux's
            // Begin, no egui key, comes as the digit itself)
            let pos = !matches!(
                key,
                K::ArrowLeft
                    | K::ArrowRight
                    | K::ArrowUp
                    | K::ArrowDown
                    | K::Home
                    | K::End
                    | K::PageUp
                    | K::PageDown
                    | K::Insert
                    | K::Delete
                    | K::Clear
            );
            let by = |b: By| {
                keys.iter()
                    .find(|(x, c)| (b == By::Logical || digit(c)) && x.matches(e, os, b))
            };
            match (pos.then(|| by(By::Physical)).flatten()).or_else(|| by(By::Logical)) {
                Some((x, _)) if x.field && s.text => true,
                Some((_, c)) => {
                    if enabled(*c, s) {
                        k.cmds.push(*c)
                    }
                    false
                }
                None => true,
            }
        })
    });
    k
}

/// One row of Help's keys cards: its item's id, a place (Undo and Redo: Edit) or none (the Keys page's Menu commands
/// card), the keys as written on that OS (aliases after ", "), the item's title (source text).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: &'static str,
    pub tag: Option<&'static str>,
    pub keys: String,
    pub title: &'static str,
}

/// macOS's row of x5desk Help: on a US layout the system's own Show Help menu takes Shift-Cmd-/ (Cmd-?) and opens
/// the Help menu's search, AppKit then blanking the item's key; other layouts' Cmd-? runs x5desk Help (seen by hand).
pub const HELP_MAC: &str = "x5desk Help; on a US layout the Help menu's search";

/// Help's row of F10, which opens the logo's popup and is no item's key: its id (no item's), its title.
pub const F10: (&str, &str) = ("f10", "Open the menu");

/// Help's rows of the table on `os`: each item whose key there has Cmd, Ctrl, Control or Alt, or is a function key
/// (Shift alone does not count), with its second keys; on macOS AppKit's own items of the bar too (Hide, Minimize),
/// and x5desk Help's row says what Cmd-? does there ([`HELP_MAC`]); elsewhere F10's, the logo's popup ([`F10`]).
pub fn help_rows(os: Os) -> Vec<Row> {
    let f10 = (os != Os::Mac).then(|| Row {
        id: F10.0,
        tag: None,
        keys: Key::plain(K::F10).text(os),
        title: F10.1,
    });
    items()
        .filter(|i| (!i.mac_only || os == Os::Mac) && i.run != Do::Sep)
        .filter_map(|i| {
            let k = i.keys.on(os).filter(|k| !k.bare())?;
            let also = i.also.iter().filter_map(|a| a.on(os)).filter(|k| !k.bare());
            let keys: Vec<String> = std::iter::once(k).chain(also).map(|k| k.text(os)).collect();
            let tag = matches!(i.cmd(), Some(Cmd::Undo | Cmd::Redo)).then_some("Edit");
            let title = match i.cmd() {
                Some(Cmd::Help) if os == Os::Mac => HELP_MAC,
                _ => title(i, &State::default()),
            };
            Some(Row {
                id: i.id,
                tag,
                keys: keys.join(", "),
                title,
            })
        })
        .chain(f10)
        .collect()
}

/// An AppKit key equivalent as Help writes keys on macOS ([`Key::text`]): characters `c` with mask `mask` (`SHIFT`,
/// `CONTROL`, `OPTION`, `COMMAND`), e.g. a French layout's Cmd-1 as AppKit shows it, `("&", COMMAND)`: "Cmd+&".
#[cfg(any(target_os = "macos", test))]
pub fn appkit_text(c: &str, mask: u64) -> String {
    let mut s = String::new();
    for (bit, m) in [
        (CONTROL, "Control+"),
        (OPTION, "Option+"),
        (COMMAND, "Cmd+"),
        (SHIFT, "Shift+"),
    ] {
        if mask & bit != 0 {
            s += m
        }
    }
    s += match c {
        "+" => "Plus",
        "-" => "Minus",
        " " => "Space",
        "\u{8}" => "⌫",
        "\u{F702}" => "←",
        "\u{F703}" => "→",
        c => return s + &c.to_uppercase(),
    };
    s
}

/// The key the table wants and the one AppKit holds (characters and mask, [`Key::appkit`]).
#[cfg(any(target_os = "macos", test))]
pub type Held<'a> = ((&'a str, u64), (&'a str, u64));

/// Help's keys `keys` of an item (its first key, then its second keys, ", " between) as the bar holds them, `held`
/// giving each key's pair in that order (none: as written): a key AppKit's where the layout's localisation changed its
/// characters alone (a French layout's Cmd-& for Cmd-1, an Austrian one's hidden Cmd-* for Zoom In's Cmd-=), else the
/// table's: where nothing changed, AppKit blanked the key (x5desk Help's on a US layout) or the mask differs
/// (localisation keeps the modifiers: such a key is AppKit's own); none where every key is the table's.
#[cfg(any(target_os = "macos", test))]
pub fn relabel_keys(held: &[Option<Held>], keys: &str) -> Option<String> {
    let moved = |(want, got): &Held| {
        let same = got.0.to_lowercase() == want.0.to_lowercase();
        (!got.0.is_empty() && got.1 == want.1 && !same).then(|| appkit_text(got.0, got.1))
    };
    let parts: Vec<(&str, Option<String>)> = (keys.split(", ").enumerate())
        .map(|(n, k)| (k, held.get(n).copied().flatten().as_ref().and_then(moved)))
        .collect();
    (parts.iter().any(|p| p.1.is_some())).then(|| {
        (parts.iter())
            .map(|(k, m)| m.as_deref().unwrap_or(k))
            .collect::<Vec<_>>()
            .join(", ")
    })
}

/// A line of the test hook's `menudump=` ([`wants`]), as the table wants it: a menu (`k` None) or one of item `id`'s
/// keys (`k`: 0 its own, n its `also[n - 1]`, a hidden item), its title through l10n, its action (`run:` for ours,
/// AppKit's selector, `terminate:` for Quit, `services` and `recent` for those submenus), its key equivalent and mask
/// (`key` None: none; empty: a plain key, which the menus only show), enabled (None: an item with no command of ours;
/// Open Recent's submenu always), its checkmark. Open Recent's items follow its line (`file.recent.<n>`,
/// `file.recent.clear`).
pub struct Want {
    pub id: Cow<'static, str>,
    pub k: Option<usize>,
    pub title: String,
    pub act: String,
    pub key: Option<String>,
    pub mask: u64,
    pub on: Option<bool>,
    pub check: bool,
}

impl Want {
    /// The line after `want `: `"<title>" menu`, or `"<title>" <action> "<key>" <mask> <on|off|appkit> <✓|->
    /// <shown|hidden>`, `"-"` for a plain key, `-` for none.
    pub fn text(&self) -> String {
        let Some(k) = self.k else {
            return format!("{:?} menu", self.title);
        };
        let c = match self.key.as_deref() {
            None => "-".to_string(),
            Some("") => format!("{:?}", "-"),
            Some(c) => format!("{c:?}"),
        };
        format!(
            "{:?} {} {c} {:#x} {} {} {}",
            self.title,
            self.act,
            self.mask,
            self.on.map_or("appkit", |o| ["off", "on"][o as usize]),
            if self.check { "✓" } else { "-" },
            ["shown", "hidden"][(k > 0) as usize]
        )
    }
}

/// The table's side of the test hook's `menudump=`, as the table wants the menus in state `s` on `os`: a line per menu
/// and per item and second key ([`Want`]), Open Recent's items for its entries `recents` ([`recent_wants`]); off macOS
/// without macOS's own items.
pub fn wants(s: &State, os: Os, recents: &[Recent]) -> Vec<Want> {
    let mut v = vec![];
    for m in &BAR {
        v.push(Want {
            id: m.id.into(),
            k: None,
            title: crate::l10n::t(m.title).to_string(),
            act: "menu".into(),
            key: None,
            mask: 0,
            on: None,
            check: false,
        });
        for i in m
            .items
            .iter()
            .filter(|i| i.run != Do::Sep && (os == Os::Mac || !i.mac_only))
        {
            let act = match i.run {
                Do::App(_) => "run:".to_string(),
                Do::Nil(sel, _) => sel.to_string_lossy().into_owned(),
                Do::Quit => "terminate:".into(),
                Do::Services => "services".into(),
                Do::Recent => "recent".into(),
                Do::Sep => continue,
            };
            let keys = std::iter::once(&i.keys).chain(i.also);
            let mut keys: Vec<(usize, Option<Key>)> = (keys.enumerate())
                .filter_map(|(k, x)| Some((k, Some(x.on(os)?))))
                .collect();
            if keys.is_empty() {
                keys.push((0, None))
            }
            for (k, x) in keys {
                let (key, mask) = match x {
                    None => (None, 0),
                    Some(x) if x.bare() => (Some(String::new()), 0),
                    Some(x) => {
                        let (c, mask) = x.appkit();
                        (Some(c), mask)
                    }
                };
                let on = match i.run {
                    Do::Recent => Some(true),
                    _ => i.cmd().map(|c| enabled(c, s)),
                };
                v.push(Want {
                    id: i.id.into(),
                    k: Some(k),
                    title: crate::l10n::t(title(i, s)).to_string(),
                    act: act.clone(),
                    key,
                    mask,
                    on,
                    check: checked(i, s),
                });
            }
            if i.run == Do::Recent {
                v.extend(recent_wants(s, recents))
            }
        }
    }
    v
}

/// Open Recent's items as the table wants them in state `s` for entries `recents`: one per file (`file.recent.<n>`,
/// titled by [`recent_titles`], ours, no key, off where the file is gone), then Clear Menu (`file.recent.clear`, off
/// with no file).
pub fn recent_wants(s: &State, recents: &[Recent]) -> Vec<Want> {
    let titles = recent_titles(recents);
    let item = |c: Cmd, title: String, on: bool| Want {
        id: id(c),
        k: Some(0),
        title,
        act: "run:".into(),
        key: None,
        mask: 0,
        on: Some(enabled(c, s) && on),
        check: false,
    };
    let files = (recents.iter().zip(titles).enumerate())
        .map(|(n, (r, t))| item(Cmd::Recent(n as u8, mark(&r.path)), t, r.there));
    let clear = item(Cmd::ClearRecents, crate::l10n::t("Clear Menu").into(), true);
    files.chain([clear]).collect()
}

/// The test hook's `menudump=` without a bar of ours (off macOS, or under `menubar=off`): the table's side alone
/// ([`wants`]) for Open Recent's entries `recents`, a line each, `menu: <id> | want <…>`.
pub fn dump(s: &State, os: Os, recents: &[Recent]) -> Vec<String> {
    (wants(s, os, recents).into_iter())
        .map(|w| format!("menu: {} | want {}", w.id, w.text()))
        .collect()
}

/// Keys for egui (the next pass gets them, through `App::raw_input_hook`): Undo, Redo and Select All's for a text
/// field (`run`), the popup's ↓ after F10 ([`down`]), and the test hook's `keys=` lines, one a UI pass (`x5desk: keys:
/// <line>` once delivered).
struct Inject {
    events: Vec<Event>,
    /// ↓ for the popup F10 opened, said under the hook (true)
    down: Option<bool>,
    specs: VecDeque<String>,
    /// a spec delivered that no UI pass has seen yet
    wait: bool,
    /// a spec was delivered: the input says from then on that the window has the focus, as it has when a real key comes
    /// (egui's menus and focus marks ask), whatever app is in front
    typed: bool,
    /// `events` given to egui that no UI pass's keymap has seen yet ([`fresh`]): they are the widgets' alone
    fresh: Vec<Event>,
}

static INJECT: Mutex<Inject> = Mutex::new(Inject {
    events: Vec::new(),
    down: None,
    specs: VecDeque::new(),
    wait: false,
    typed: false,
    fresh: Vec::new(),
});

fn inj() -> std::sync::MutexGuard<'static, Inject> {
    INJECT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// `k` with Cmd (Ctrl off macOS) and maybe Shift pressed and released, as a menu or a key hands it to a text field.
pub fn pair(k: K, shift: bool, os: Os) -> [Event; 2] {
    let m = Modifiers {
        shift,
        mac_cmd: os == Os::Mac,
        ctrl: os != Os::Mac,
        ..Modifiers::COMMAND
    };
    presses(k, m)
}

/// `k` with `m` pressed and released, at its own position.
fn presses(k: K, m: Modifiers) -> [Event; 2] {
    [true, false].map(|pressed| Event::Key {
        key: k,
        physical_key: Some(k),
        pressed,
        repeat: false,
        modifiers: m,
    })
}

/// Hands `events` to egui in the next pass.
pub fn inject(ctx: &egui::Context, events: impl IntoIterator<Item = Event>) {
    inj().events.extend(events);
    ctx.request_repaint()
}

/// ↓ to egui in the next pass, in which no spec of the hook's goes (egui keeps a pass's last arrow alone): the popup
/// F10 opened highlights its first entry, as GTK's and Windows' menus do (Enter on the logo would close it again). Said
/// under the hook (`hook`) once delivered: `x5desk: keys: down (f10)`.
pub fn down(ctx: &egui::Context, hook: bool) {
    inj().down = Some(hook);
    ctx.request_repaint()
}

/// The test hook's `keys=`: `specs` queued, delivered one a UI pass.
pub fn keys(ctx: &egui::Context, specs: impl IntoIterator<Item = String>) {
    inj().specs.extend(specs);
    ctx.request_repaint()
}

/// Before each pass (`App::raw_input_hook`, logic-only passes too, whose input eframe keeps for the next UI pass): what
/// was injected goes into `raw`'s events (and to [`fresh`]), then the popup's ↓ ([`down`]), else the next `keys=` spec
/// once a UI pass saw the last one (said on stderr; one that reads as no key is said and dropped).
pub fn drain(raw: &mut egui::RawInput) {
    let mut g = inj();
    let q = &mut *g;
    raw.focused |= q.typed;
    q.fresh.extend(q.events.iter().cloned());
    raw.events.append(&mut q.events);
    if let Some(hook) = q.down.take() {
        if hook {
            eprintln!("x5desk: keys: down (f10)")
        }
        return raw.events.extend(presses(K::ArrowDown, Modifiers::NONE));
    }
    if q.wait {
        return;
    }
    while let Some(s) = q.specs.pop_front() {
        match spec(&s, OS) {
            Some(e) => {
                eprintln!("x5desk: keys: {s}");
                raw.events.extend(e);
                (q.wait, q.typed, raw.focused) = (true, true, true);
                return;
            }
            None => eprintln!("x5desk: keys: {s}: no such key"),
        }
    }
}

/// The keys injected for egui's widgets that reached the input since the last call: a UI pass's, for its keymap, which
/// leaves them (a menu's Undo for a text field is never the editor's, the field's focus lost meanwhile or not).
pub fn fresh() -> Vec<Event> {
    std::mem::take(&mut inj().fresh)
}

/// UI passes begun ([`seen`]): the macOS bar's `keys=` waits for one after each key it sends (`mac::keys`).
static PASSES: AtomicU64 = AtomicU64::new(0);

/// A UI pass begins: what was delivered is seen; whether more specs wait (the pass then asks for another).
pub fn seen() -> bool {
    PASSES.fetch_add(1, Relaxed);
    let mut q = inj();
    q.wait = false;
    !q.specs.is_empty() || !q.events.is_empty() || q.down.is_some()
}

/// The UI passes begun so far.
#[cfg(target_os = "macos")]
pub fn passes() -> u64 {
    PASSES.load(Relaxed)
}

/// Whether the test hook's `keys=` specs wait to be delivered, or one delivered waits for a UI pass to see it.
#[cfg(target_os = "macos")]
pub fn pending() -> bool {
    let q = inj();
    q.wait || !q.specs.is_empty()
}

/// The test hook's key spec as egui-winit sends it on `os`: modifiers `cmd` (egui's COMMAND: Cmd on macOS, Ctrl
/// elsewhere), `ctrl` (Control; off macOS the same key as `cmd`), `alt`, `shift`, joined with `+` before a key name
/// (`space`, `enter`, `escape`, `backspace`, `delete`, `left`, `right`, `up`, `down`, `tab`, `f1`…, `plus`, `minus`,
/// `equals`, `comma`, a letter or a digit), pressed and released, several in one pass separated by spaces (`cmd+1
/// cmd+e`); `text:<s>` types `s`, a character at a time (its key, when it has one, and its text).
pub fn spec(s: &str, os: Os) -> Option<Vec<Event>> {
    let Some(t) = s.strip_prefix("text:") else {
        let v: Option<Vec<_>> = s.split(' ').map(|k| chord(k, os)).collect();
        return Some(v?.concat());
    };
    let mut v = vec![];
    for c in t.chars() {
        let m = Modifiers {
            shift: c.is_uppercase(),
            ..Modifiers::NONE
        };
        let k = name(&c.to_string()).map(|k| presses(k, m));
        v.extend(k.iter().map(|k| k[0].clone()));
        v.push(Event::Text(c.to_string()));
        v.extend(k.iter().map(|k| k[1].clone()));
    }
    Some(v)
}

/// One key of [`spec`]'s with its modifiers.
fn chord(s: &str, os: Os) -> Option<[Event; 2]> {
    let mut parts: Vec<&str> = s.split('+').collect();
    let key = name(parts.pop()?)?;
    let mut m = Modifiers::NONE;
    for p in parts {
        match p {
            "cmd" if os == Os::Mac => (m.mac_cmd, m.command) = (true, true),
            "cmd" | "ctrl" if os != Os::Mac => (m.ctrl, m.command) = (true, true),
            "ctrl" => m.ctrl = true,
            "alt" => m.alt = true,
            "shift" => m.shift = true,
            _ => return None,
        }
    }
    Some(presses(key, m))
}

/// A key by its spec name (`left`, `f10`, `a`, `1`, `space`).
fn name(s: &str) -> Option<K> {
    let mut c = s.chars();
    K::from_name(&c.next()?.to_uppercase().chain(c).collect::<String>())
}
