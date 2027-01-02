//! The macOS menu bar, built from the table (`BAR`) in the app creator in place of winit's one-menu bar ([`install`]):
//! x5desk, File, Edit, View, Playback, Clip, Camera, Stream, Window (`NSApp.windowsMenu`), Help (`NSApp.helpMenu`,
//! which gets AppKit's search field); the app menu's Services (`NSApp.servicesMenu`). Our items target one `X5deskMenu`
//! (`run:`, the tag the item's place among the table's items, [`real`]), which asks for the command through the
//! window's inbox (`inbox::Ask::Menu`; a command that shows something brings a minimised or hidden window back first,
//! `finder::front`, and says so: `fronted`); its `validateMenuItem:` reads the state the last UI pass published
//! (`menu::state`), a command on the window's content only while the egui window is key. Undo, Redo, Cut, Copy, Paste
//! and Select All are nil-target (`undo:` …): a native panel keeps its own, and our `X5deskEdit` responder takes them
//! for egui, between winit's view and the window (NSWindow answers `undo:` from its own undo manager, so after the
//! window it would never get it; the slot re-asserted each pass, [`rechain`]). The second keys (Cmd-Y, Cmd-=) are
//! hidden items AppKit still matches. Plain keys (Space, S, K, ⌫, the arrows) show only while their menu is open
//! (`menuWillOpen:`, cleared in `menuDidClose:`; not `menuNeedsUpdate:`, which AppKit's key-equivalent search calls
//! too), so AppKit never matches them and they stay the screens'. A disabled item does not take its key (real presses,
//! macOS 27): winit's view, so egui, gets it, where no table command runs (the keymap is off with the bar). Quit is
//! built as `terminate:`, which `finder::reroute` retargets. File › Open Recent is built as it opens
//! (`menuNeedsUpdate:`, [`recent`]) from the entries the last UI pass published (`menu::recents`), its items' tags
//! above the table's. Key-equivalent localisation stays AppKit's (a French layout shows Cmd-& for Cmd-1 and takes the
//! digit row unshifted; Help's cards read the installed keys, [`relabel`]). Everything here runs on the main thread:
//! AppKit's calls between winit's callbacks; the test hooks' through the main thread's run loop ([`on_main`]), never
//! inside a pass; at a pass's end the retitle (`setTitle:` only) and the unsaved dot (`setDocumentEdited:`).

use super::{BAR, Cmd, Do, Item, Kind, Menu, Os, State, enabled, id, kind};
use crate::{
    finder,
    inbox::{self, Ask},
    l10n::t,
};
use objc2::{
    ClassType, MainThreadMarker, MainThreadOnly, define_class,
    encode::{Encoding, RefEncode},
    msg_send,
    rc::Retained,
    runtime::{AnyObject, Bool, NSObject, NSObjectProtocol, ProtocolObject, Sel},
    sel,
};
use objc2_app_kit::{
    NSApplication, NSControlStateValueOff, NSControlStateValueOn, NSEvent, NSEventModifierFlags,
    NSEventType, NSMenu, NSMenuDelegate, NSMenuItem, NSResponder,
    NSUserInterfaceItemIdentification, NSView, NSWindow,
};
use objc2_foundation::{NSDictionary, NSNumber, NSString, NSUserDefaults};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    ffi::c_void,
    sync::{
        Mutex,
        atomic::{AtomicU8, Ordering::Relaxed},
        mpsc,
    },
    time::{Duration, Instant},
};

/// The shutter's state its item showed when last validated ([`super::Shutter::code`]): the `run:` action reads it at
/// the click, so the press is for the title the user saw (AppKit validates the menus it searches on every Cmd key).
static SHUTTER: AtomicU8 = AtomicU8::new(0);

/// The table's items, separators left out: an item's tag is its place here.
fn real() -> impl Iterator<Item = &'static Item> {
    super::items().filter(|i| i.run != Do::Sep)
}

/// The tags of File › Open Recent's items, which its `menuNeedsUpdate:` builds ([`recent`]), above every table item's
/// ([`real`]): the n-th file's `RECENT_TAG + n`, Clear Menu's `CLEAR_TAG`. `run:` and `validateMenuItem:` read them
/// first.
const RECENT_TAG: isize = 1000;
const CLEAR_TAG: isize = 999;

/// The bar as installed, on the main thread: leaked ([`install`]), as finder.rs leaks its handler. AppKit holds none of
/// `target` (each item's target, the menus' delegate) nor `edit` (winit's view's next responder), and a thread-local's
/// value would drop at `exit`, inside AppKit's `terminate:`, while AppKit still points at them.
struct Bar {
    target: Retained<Target>,
    edit: Retained<Edit>,
    /// the egui window and winit's view, its content view (the responder's slot)
    win: Option<(Retained<NSWindow>, Retained<NSView>)>,
    /// each menu of the table, its item in the bar, the menu (a menu holds its items, an item neither its target nor
    /// a menu its delegate: `target` and `edit` live here, for good)
    menus: Vec<(&'static Menu, Retained<NSMenuItem>, Retained<NSMenu>)>,
    /// each item's key: the table's item, the key's place (0: its own, n: `also[n - 1]`, hidden), its menu's place in
    /// `menus`, the item installed
    items: Vec<(&'static Item, usize, usize, Retained<NSMenuItem>)>,
    services: Retained<NSMenu>,
    /// File › Open Recent's submenu, the entries its items were built from ([`recent`]), and whether to build them
    /// again all the same (the language changed: Clear Menu's title)
    recent: Retained<NSMenu>,
    built: RefCell<Vec<super::Recent>>,
    stale: Cell<bool>,
    /// the menus open now, a bit each by its place in `menus` (their plain keys shown, [`plain`])
    open: Cell<u16>,
}

thread_local! {
    /// the bar, leaked: no destructor of a thread-local's runs for it at exit
    static BAR_UP: Cell<Option<&'static Bar>> = const { Cell::new(None) };
}

/// `f` of the bar, when it is up and this is the main thread.
fn with<R>(f: impl FnOnce(&Bar) -> R) -> Option<R> {
    BAR_UP.get().map(f)
}

/// Under the test hook (`finder::HOOK`, which main sets).
fn hook() -> bool {
    finder::HOOK.load(Relaxed)
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and Target implements no Drop
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "X5deskMenu"]
    struct Target;

    impl Target {
        /// One of our items chosen (a click, its key, the test hook's `menu=`): its command asked for through the
        /// inbox, a window that shows something brought back first (said under the hook), the shutter's for the state
        /// its title showed.
        #[unsafe(method(run:))]
        fn run(&self, sender: Option<&NSMenuItem>) {
            let Some(c) = sender.and_then(|i| cmd(i.tag())) else {
                return;
            };
            let c = match c {
                Cmd::Shutter(_) => Cmd::Shutter(SHUTTER.load(Relaxed)),
                c => c,
            };
            // the window's own toggle: a press while it moves to or from its Space finds the item off (the window not
            // key), where egui's command would wait and undo the first once that is over; a held key's repeats
            // toggle nothing either
            if c == Cmd::FullScreen {
                let app = NSApplication::sharedApplication(MainThreadMarker::from(self));
                let e = app.currentEvent();
                if e.is_some_and(|e| e.r#type() == NSEventType::KeyDown && e.isARepeat()) {
                    if hook() {
                        eprintln!("x5desk: menu: {}: a repeat, dropped", id(c))
                    }
                    return;
                }
                with(|b| b.win.iter().for_each(|(w, _)| w.toggleFullScreen(None)));
                if hook() {
                    eprintln!("x5desk: menu: ran {}", id(c))
                }
                return;
            }
            let fronted = kind(c) == Kind::Shows && {
                let (unhid, n) = finder::front(MainThreadMarker::from(self));
                unhid || n > 0
            };
            if fronted && hook() {
                eprintln!("x5desk: menu: {}: window shown first", id(c))
            }
            inbox::push(Ask::Menu { cmd: c, fronted })
        }

        /// Our item's state by the rules over the state the last UI pass published, a command on the window's content
        /// only while the egui window is key; its title (Play or Pause, the shutter's words) and checkmark (the place
        /// shown); the shutter's state as titled kept for `run:`.
        #[unsafe(method(validateMenuItem:))]
        fn validate(&self, i: &NSMenuItem) -> bool {
            validate(i, MainThreadMarker::from(self))
        }

        /// The test hooks' work queued for the main thread ([`on_main`]), between winit's callbacks.
        #[unsafe(method(hooks:))]
        fn hooks(_: Option<&AnyObject>) {
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            loop {
                let f = TODO.lock().unwrap_or_else(std::sync::PoisonError::into_inner).pop_front();
                match f {
                    Some(f) => f(mtm),
                    None => break,
                }
            }
        }
    }

    unsafe impl NSObjectProtocol for Target {}

    unsafe impl NSMenuDelegate for Target {
        /// A menu opens: its plain keys shown. (Apple's header asks for no item changed here; it works on macOS 27 by
        /// hand: shown at once, the arrows still move between menus, Space and Return pick the highlighted item,
        /// letters type-select, a closed menu matches none. TODO.md keeps a by-hand check for later macOS.)
        #[unsafe(method(menuWillOpen:))]
        fn will_open(&self, menu: &NSMenu) {
            plain(menu, true)
        }

        /// The menu closed: its plain keys cleared, so no key matches them.
        #[unsafe(method(menuDidClose:))]
        fn did_close(&self, menu: &NSMenu) {
            plain(menu, false)
        }

        /// A menu is about to show, or AppKit searches its keys: File › Open Recent's items built from the entries the
        /// last UI pass published, when they changed ([`recent`]); nothing for the others.
        #[unsafe(method(menuNeedsUpdate:))]
        fn needs_update(&self, menu: &NSMenu) {
            recent(menu, MainThreadMarker::from(self))
        }
    }
);

define_class!(
    // SAFETY: NSResponder has no subclassing requirements, and Edit implements no Drop
    #[unsafe(super(NSResponder))]
    #[thread_kind = MainThreadOnly]
    #[name = "X5deskEdit"]
    struct Edit;

    impl Edit {
        #[unsafe(method(undo:))]
        fn undo(&self, _: Option<&AnyObject>) {
            ask(Cmd::Undo)
        }

        #[unsafe(method(redo:))]
        fn redo(&self, _: Option<&AnyObject>) {
            ask(Cmd::Redo)
        }

        #[unsafe(method(cut:))]
        fn cut(&self, _: Option<&AnyObject>) {
            ask(Cmd::Cut)
        }

        #[unsafe(method(copy:))]
        fn copy(&self, _: Option<&AnyObject>) {
            ask(Cmd::Copy)
        }

        #[unsafe(method(paste:))]
        fn paste(&self, _: Option<&AnyObject>) {
            ask(Cmd::Paste)
        }

        #[unsafe(method(selectAll:))]
        fn select_all(&self, _: Option<&AnyObject>) {
            ask(Cmd::SelectAll)
        }

        /// The Edit items' state ([`validate_edit`]).
        #[unsafe(method(validateMenuItem:))]
        fn validate(&self, i: &NSMenuItem) -> bool {
            validate_edit(i, MainThreadMarker::from(self))
        }
    }
);

/// Our item `i`'s state ([`Target`]'s `validateMenuItem:`): by the rules over the state the last UI pass published,
/// a command on the window's content only while the egui window is key; its title and checkmark set, the shutter's
/// state as titled kept for `run:`.
fn validate(i: &NSMenuItem, mtm: MainThreadMarker) -> bool {
    let s = super::state();
    // Open Recent's: a file's item off while the file is gone
    if let Some(c @ (Cmd::Recent(..) | Cmd::ClearRecents)) = cmd(i.tag()) {
        let there = match i.tag() - RECENT_TAG {
            n @ 0.. => with(|b| entry(b, n as usize).is_some_and(|r| r.there)) == Some(true),
            _ => true,
        };
        return there && allowed(c, &s, mtm);
    }
    let Some(item) = real().nth(i.tag() as usize) else {
        return false;
    };
    let Some(c) = item.cmd() else { return true };
    let title = t(super::title(item, &s));
    if i.title().to_string() != title {
        i.setTitle(&NSString::from_str(title))
    }
    if let Cmd::Shutter(_) = c {
        SHUTTER.store(s.shutter.map_or(0, super::Shutter::code), Relaxed)
    }
    i.setState(match super::checked(item, &s) {
        true => NSControlStateValueOn,
        false => NSControlStateValueOff,
    });
    allowed(c, &s, mtm)
}

/// An Edit item's state for the responder ([`Edit`]'s `validateMenuItem:`): by the rules, while the egui window is key
/// (it is: the responder is in its chain); its title ours again (a native panel's window, key before, titles Undo and
/// Redo from its own undo manager: "Undo Typing", or in the system's language).
fn validate_edit(i: &NSMenuItem, mtm: MainThreadMarker) -> bool {
    let Some(item) = i.action().and_then(edit_item) else {
        return false;
    };
    let title = t(item.title);
    if i.title().to_string() != title {
        i.setTitle(&NSString::from_str(title))
    }
    item.cmd().is_some_and(|c| allowed(c, &super::state(), mtm))
}

/// The table's Edit item of a nil-target action (`undo:` …), which the responder takes for egui.
fn edit_item(s: Sel) -> Option<&'static Item> {
    real().find(|i| match i.run {
        Do::Nil(
            n,
            Some(Cmd::Undo | Cmd::Redo | Cmd::Cut | Cmd::Copy | Cmd::Paste | Cmd::SelectAll),
        ) => Sel::register(n) == s,
        _ => false,
    })
}

/// The command of our item of tag `tag`: a table item's (its place among them, [`real`]), Open Recent's file's with the
/// mark of the file its item was built for (`Cmd::Recent`), or Clear Menu.
fn cmd(tag: isize) -> Option<Cmd> {
    match tag {
        CLEAR_TAG => Some(Cmd::ClearRecents),
        t if t >= RECENT_TAG => {
            let n = (t - RECENT_TAG) as usize;
            with(|b| Some(Cmd::Recent(n as u8, super::mark(&entry(b, n)?.path)))).flatten()
        }
        t => real().nth(t as usize).and_then(Item::cmd),
    }
}

/// Open Recent's n-th entry as its items were built.
fn entry(b: &Bar, n: usize) -> Option<super::Recent> {
    b.built.borrow().get(n).cloned()
}

/// File › Open Recent (`menu`, else nothing) built from the entries the last UI pass published, unless its items are
/// those already: a file's item each (its title [`super::recent_titles`], ours, `run:`, tag `RECENT_TAG + n`,
/// identifier `x5.file.recent.<n>`), a separator, then Clear Menu (`CLEAR_TAG`, `x5.file.recent.clear`); with no file
/// Clear Menu alone. Help's search and VoiceOver find them as any item.
fn recent(menu: &NSMenu, mtm: MainThreadMarker) {
    with(|b| {
        if !std::ptr::eq(&*b.recent, menu) {
            return;
        }
        let now = super::recents();
        if !b.stale.replace(false) && *b.built.borrow() == now {
            return;
        }
        menu.removeAllItems();
        let add = |title: &str, tag: isize, c: Cmd| {
            let i = new_item(mtm, title, Some(sel!(run:)));
            i.setIdentifier(Some(&NSString::from_str(&format!("x5.{}", id(c)))));
            i.setTag(tag);
            // SAFETY: the target implements `run:` (a menu item's action, taking the sender); it lives for good
            unsafe { i.setTarget(Some(&b.target)) }
            menu.addItem(&i)
        };
        let titles = super::recent_titles(&now);
        for (n, (r, t)) in now.iter().zip(titles).enumerate() {
            add(
                &t,
                RECENT_TAG + n as isize,
                Cmd::Recent(n as u8, super::mark(&r.path)),
            )
        }
        if !now.is_empty() {
            menu.addItem(&NSMenuItem::separatorItem(mtm))
        }
        add(t("Clear Menu"), CLEAR_TAG, Cmd::ClearRecents);
        *b.built.borrow_mut() = now;
    });
}

/// The responder's command asked for (the egui window is key: no window to bring back).
fn ask(c: Cmd) {
    inbox::push(Ask::Menu {
        cmd: c,
        fronted: false,
    })
}

/// Whether command `c` may run from the bar in state `s`: the rules, and for one on the window's content the egui
/// window key (a minimised window, a native panel or another app in front leave it not key).
fn allowed(c: Cmd, s: &State, mtm: MainThreadMarker) -> bool {
    enabled(c, s) && (kind(c) != Kind::Content || key(mtm))
}

/// Whether the egui window is the key window.
fn key(mtm: MainThreadMarker) -> bool {
    let k = NSApplication::sharedApplication(mtm).keyWindow();
    with(|b| {
        (b.win.as_ref()).is_some_and(|(w, _)| k.as_deref().is_some_and(|k| std::ptr::eq(k, &**w)))
    })
    .unwrap_or(false)
}

/// The plain keys of `menu`'s items set (`on`: its menu opens) or cleared, the mask always set too (an item with no
/// key would take Cmd's).
fn plain(menu: &NSMenu, on: bool) {
    with(|b| {
        let Some(m) = b.menus.iter().position(|m| std::ptr::eq(&*m.2, menu)) else {
            return;
        };
        b.open.set(match on {
            true => b.open.get() | 1 << m,
            false => b.open.get() & !(1 << m),
        });
        for (item, _, _, i) in b.items.iter().filter(|x| x.1 == 0 && x.2 == m) {
            let Some(key) = item.keys.on(Os::Mac).filter(super::Key::bare) else {
                continue;
            };
            let (c, mask) = if on { key.appkit() } else { (String::new(), 0) };
            i.setKeyEquivalent(&NSString::from_str(&c));
            i.setKeyEquivalentModifierMask(NSEventModifierFlags(mask as usize));
        }
    });
}

/// Before AppKit starts (main): the Edit menu's system extras off, in the registration domain only (never stored, seen
/// by x5desk alone): Emoji & Symbols and Start Dictation… (their picks reach no egui field: winit's `insertText:` takes
/// text only while composing), AutoFill (undocumented, as found in AppKit) and Writing Tools; automatic window tabbing
/// off (no tab items in View and Window).
pub fn prepare() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let keys = [
        ("NSDisabledCharacterPaletteMenuItem", true),
        ("NSDisabledDictationMenuItem", true),
        ("NSAutoFillSystemInsertMenuEnabled", false),
        ("NSMenuDoesNotAutomaticallyInsertWritingToolsItems", true),
    ];
    let k: Vec<Retained<NSString>> = keys.iter().map(|k| NSString::from_str(k.0)).collect();
    let v: Vec<Retained<NSNumber>> = keys.iter().map(|k| NSNumber::new_bool(k.1)).collect();
    let k: Vec<&NSString> = k.iter().map(|k| &**k).collect();
    let v: Vec<&AnyObject> = v.iter().map(|v| v.as_ref()).collect();
    let d = NSDictionary::from_slices(&k, &v);
    // SAFETY: a dictionary of strings to numbers, as the registration domain takes
    unsafe { NSUserDefaults::standardUserDefaults().registerDefaults(&d) };
    NSWindow::setAllowsAutomaticWindowTabbing(false, mtm);
}

/// An item with title `title`, action `act` and no key (its mask none too: AppKit's default is Cmd).
fn new_item(mtm: MainThreadMarker, title: &str, act: Option<Sel>) -> Retained<NSMenuItem> {
    // SAFETY: a title, an action (a selector of the target's or the responder chain's) and an empty key
    let i = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(title),
            act,
            &NSString::new(),
        )
    };
    i.setKeyEquivalentModifierMask(NSEventModifierFlags(0));
    i
}

/// AppKit's own full-screen item, hidden, for Fn-F (Globe-F) on the keyboards that have the key: AppKit takes Fn from
/// any other item's mask, and gives one of `toggleFullScreen:` and Control-Cmd-F Fn-F in its place. Before ours in the
/// menu: AppKit blanks such an item's Control-Cmd-F where another item has the key, so after ours this one would be
/// blanked and get no Fn-F; before it, only the copy with Control-Cmd-F that AppKit adds is (macOS 27). A shortcut the
/// user gave "Enter Full Screen" in System Settings goes to this one, the first of the title: it works, ours then shows
/// no key.
fn fn_f(mtm: MainThreadMarker) -> Retained<NSMenuItem> {
    let i = new_item(mtm, t("Enter Full Screen"), Some(sel!(toggleFullScreen:)));
    i.setIdentifier(Some(&NSString::from_str("x5.fn-f")));
    i.setKeyEquivalent(&NSString::from_str("f"));
    let mask = super::CONTROL | super::COMMAND;
    i.setKeyEquivalentModifierMask(NSEventModifierFlags(mask as usize));
    i.setHidden(true);
    i.setAllowsKeyEquivalentWhenHidden(true);
    i
}

/// Builds the bar from the table and puts it in place of winit's (app creator: winit's menu is up, no key can come in
/// between), the egui window from `cc`; the responder in its chain; the keymap off from now (`menu::native`). Once:
/// setting another main menu and ours again would add AppKit's Edit extras again. Without the egui window (no AppKit
/// handle) the keymap stays on: the window's content items stay disabled (never key), so their keys reach egui and it
/// runs them once; enabled items take theirs in AppKit, which egui then never gets.
pub fn install(cc: &eframe::CreationContext) {
    let Some(mtm) = MainThreadMarker::new() else {
        return eprintln!("x5desk: the menu bar needs the main thread: the keymap takes its keys");
    };
    if with(|_| ()).is_some() {
        return;
    }
    let app = NSApplication::sharedApplication(mtm);
    // SAFETY: NSObject's and NSResponder's init
    let (target, edit): (Retained<Target>, Retained<Edit>) = unsafe {
        (
            msg_send![Target::alloc(mtm), init],
            msg_send![Edit::alloc(mtm), init],
        )
    };
    let bar = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str("x5desk"));
    // AppKit keeps the Services menu it was given first (winit's: `setServicesMenu:` changes nothing after it, macOS
    // 27), and fills only that one: ours takes it over
    let services = app.servicesMenu().unwrap_or_else(|| NSMenu::new(mtm));
    services.setTitle(&NSString::from_str(t("Services")));
    // a menu is one item's submenu at a time: off winit's item first
    // SAFETY: a getter (the menu holding the item whose submenu this is), read on the main thread
    let sup = unsafe { services.supermenu() };
    for i in sup.iter().flat_map(|m| m.itemArray()) {
        if i.submenu().is_some_and(|m| std::ptr::eq(&*m, &*services)) {
            i.setSubmenu(None)
        }
    }
    // File › Open Recent, built as it opens
    let recent = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(t("Open Recent")));
    recent.setDelegate(Some(ProtocolObject::from_ref(&*target)));
    let (mut menus, mut items, mut tag) = (vec![], vec![], 0isize);
    for (mi, m) in BAR.iter().enumerate() {
        let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str(t(m.title)));
        let top = new_item(mtm, t(m.title), None);
        top.setSubmenu(Some(&menu));
        bar.addItem(&top);
        let mut shows = false;
        for i in m.items {
            let (act, ours) = match i.run {
                Do::Sep => {
                    menu.addItem(&NSMenuItem::separatorItem(mtm));
                    continue;
                }
                Do::App(_) => (Some(sel!(run:)), true),
                Do::Nil(s, _) => (Some(Sel::register(s)), false),
                Do::Quit => (Some(sel!(terminate:)), false),
                Do::Services | Do::Recent => (None, false),
            };
            if i.cmd() == Some(Cmd::FullScreen) {
                menu.addItem(&fn_f(mtm))
            }
            let keys = std::iter::once(&i.keys).chain(i.also).enumerate();
            let mut keys: Vec<(usize, Option<super::Key>)> = keys
                .filter_map(|(k, x)| Some((k, Some(x.on(Os::Mac)?))))
                .collect();
            if keys.is_empty() {
                keys.push((0, None))
            }
            for (k, key) in keys {
                let ns = new_item(mtm, t(i.title), act);
                let name = match k {
                    0 => format!("x5.{}", i.id),
                    k => format!("x5.{}.{k}", i.id),
                };
                ns.setIdentifier(Some(&NSString::from_str(&name)));
                ns.setTag(tag);
                if ours {
                    // SAFETY: the target implements `run:` (a menu item's action, taking the sender); it lives for good
                    unsafe { ns.setTarget(Some(&target)) }
                }
                match i.run {
                    Do::Services => ns.setSubmenu(Some(&services)),
                    Do::Recent => ns.setSubmenu(Some(&recent)),
                    _ => {}
                }
                match key {
                    // a plain key shows only while its menu is open
                    Some(x) if x.bare() => shows = true,
                    Some(x) => {
                        let (c, mask) = x.appkit();
                        ns.setKeyEquivalent(&NSString::from_str(&c));
                        ns.setKeyEquivalentModifierMask(NSEventModifierFlags(mask as usize));
                    }
                    None => {}
                }
                if k > 0 {
                    ns.setHidden(true);
                    ns.setAllowsKeyEquivalentWhenHidden(true);
                }
                menu.addItem(&ns);
                items.push((i, k, mi, ns));
            }
            tag += 1;
        }
        if shows {
            menu.setDelegate(Some(ProtocolObject::from_ref(&*target)));
        }
        menus.push((m, top, menu));
    }
    app.setMainMenu(Some(&bar));
    app.setServicesMenu(Some(&services));
    let of = |id: &str| menus.iter().find(|m| m.0.id == id).map(|m| m.2.clone());
    app.setWindowsMenu(of("window").as_deref());
    app.setHelpMenu(of("help").as_deref());
    let win = window(cc);
    let native = win.is_some();
    if !native {
        eprintln!(
            "x5desk: the menu bar found no AppKit window: the keymap takes the keys its disabled items leave"
        )
    }
    let b: &'static Bar = Box::leak(Box::new(Bar {
        target,
        edit,
        win,
        menus,
        items,
        services,
        recent,
        built: RefCell::default(),
        // its Clear Menu not built yet
        stale: Cell::new(true),
        open: Cell::new(0),
    }));
    chain(b);
    BAR_UP.set(Some(b));
    super::NATIVE.store(native, Relaxed);
    if hook() {
        eprintln!(
            "x5desk: menu: layout {}",
            layout().as_deref().unwrap_or("unknown")
        )
    }
}

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    static kTISPropertyInputSourceID: *const c_void;
    fn TISCopyCurrentKeyboardLayoutInputSource() -> *mut c_void;
    fn TISGetInputSourceProperty(source: *mut c_void, key: *const c_void) -> *const c_void;
}

/// The keyboard layout's input source id (e.g. `com.apple.keylayout.US`), read only (main thread: the Text Input
/// Sources want it): the test hook says it, as the window cases' keys are a US layout's ([`cg_key`]).
fn layout() -> Option<String> {
    // SAFETY: the current layout's source (owned, or null; released once) and its id property (a CFString the source
    // owns, toll-free an NSString, or null), read while the source lives
    unsafe {
        let src = TISCopyCurrentKeyboardLayoutInputSource();
        if src.is_null() {
            return None;
        }
        let id = TISGetInputSourceProperty(src, kTISPropertyInputSourceID);
        let s = (!id.is_null()).then(|| (*id.cast::<NSString>()).to_string());
        CFRelease(src);
        s
    }
}

/// The egui window and winit's view, from the creation context's window handle.
fn window(cc: &eframe::CreationContext) -> Option<(Retained<NSWindow>, Retained<NSView>)> {
    use wgpu::rwh::{HasWindowHandle, RawWindowHandle};
    let RawWindowHandle::AppKit(h) = cc.window_handle().ok()?.as_raw() else {
        return None;
    };
    // SAFETY: the handle's view is winit's NSView, alive as long as the window; retained here
    let v: Retained<NSView> = unsafe { Retained::retain(h.ns_view.as_ptr().cast())? };
    Some((v.window()?, v))
}

/// The responder between winit's view and the window: the view's next responder ours, ours the window.
fn chain(b: &Bar) {
    let Some((w, v)) = &b.win else { return };
    let ours: &NSResponder = &b.edit;
    // SAFETY: the responder chain's links: the view's next is ours, ours the window, which outlives neither (all
    // three live as long as the window; ours for good)
    unsafe {
        if v.nextResponder().is_some_and(|n| std::ptr::eq(&*n, ours)) {
            return;
        }
        b.edit.setNextResponder(Some(w));
        v.setNextResponder(Some(ours));
    }
}

/// Whether the responder is in its slot: winit's view's next responder ours, ours the window.
fn chained(b: &Bar) -> bool {
    let Some((w, v)) = &b.win else { return false };
    let (ours, win): (&NSResponder, &NSResponder) = (&b.edit, w);
    // SAFETY: the chain's links read on the main thread; each is alive (the window, ours for good)
    unsafe {
        v.nextResponder().is_some_and(|n| std::ptr::eq(&*n, ours))
            && b.edit
                .nextResponder()
                .is_some_and(|n| std::ptr::eq(&*n, win))
    }
}

/// Each pass (`App::logic`, main thread): the responder's slot again, should winit have put the window back.
pub fn rechain() {
    with(chain);
}

/// The bar's titles in the language now (at the end of a UI pass once it changed: Settings, the hook's `setlang=`):
/// the menus' and the table's items', not AppKit's own additions (the bundle's language); the titles that follow the
/// state come with the next validation, Open Recent's items as it next opens.
pub fn retitle() {
    with(|b| {
        for (m, top, menu) in &b.menus {
            let s = NSString::from_str(t(m.title));
            top.setTitle(&s);
            menu.setTitle(&s);
        }
        for (i, _, _, ns) in &b.items {
            ns.setTitle(&NSString::from_str(t(i.title)))
        }
        b.services.setTitle(&NSString::from_str(t("Services")));
        // Open Recent's Clear Menu as the submenu next opens
        b.recent.setTitle(&NSString::from_str(t("Open Recent")));
        b.stale.set(true);
    });
}

/// The egui window marked as holding changes not saved, or not (the end of a UI pass): the dot in its close button.
pub fn unsaved(on: bool) {
    with(|b| {
        let Some((w, _)) = &b.win else { return };
        if w.isDocumentEdited() != on {
            w.setDocumentEdited(on);
            if hook() {
                let s = ["off", "on"][w.isDocumentEdited() as usize];
                eprintln!("x5desk: window: the unsaved dot {s}")
            }
        }
    });
}

/// Help's keys `keys` of item `id` as the bar holds them (main thread, the bar up): AppKit localises key equivalents
/// by the keyboard layout (a French one shows Cmd-& for Cmd-1, Cmd-À for Cmd-0; an Austrian one makes the hidden
/// Cmd-= Cmd-*, a Swedish one Cmd-`), so each key is the installed item's where only its characters differ from the
/// table's ([`super::relabel_keys`]); else as given: no bar, a key AppKit blanked (x5desk Help's on a US layout).
pub fn relabel(id: &str, keys: &str) -> Option<String> {
    let item = super::find(id)?;
    // Help's keys in order (`help_rows`: none plain), each with its place among the item's (0: its own, n: `also`'s)
    let ks = std::iter::once(&item.keys).chain(item.also).enumerate();
    let ks = ks.filter_map(|(k, x)| Some((k, x.on(Os::Mac).filter(|x| !x.bare())?.appkit())));
    let held: Vec<Option<((String, u64), (String, u64))>> = with(|b| {
        ks.map(|(k, want)| {
            let i = &b.items.iter().find(|x| x.0.id == id && x.1 == k)?.3;
            let got = i.keyEquivalent().to_string();
            Some((want, (got, i.keyEquivalentModifierMask().0 as u64)))
        })
        .collect()
    })?;
    let held: Vec<Option<super::Held>> = (held.iter())
        .map(|h| {
            h.as_ref()
                .map(|(w, g)| ((w.0.as_str(), w.1), (g.0.as_str(), g.1)))
        })
        .collect();
    super::relabel_keys(&held, keys)
}

/// The test hooks' work for the main thread, in order ([`on_main`]).
type Job = Box<dyn FnOnce(MainThreadMarker) + Send>;
static TODO: Mutex<VecDeque<Job>> = Mutex::new(VecDeque::new());

/// Runs `f` on the main thread's run loop, between winit's callbacks (never inside a pass: performing an item there
/// panics), and waits for it; from a hook's thread.
fn on_main(f: impl FnOnce(MainThreadMarker) + Send + 'static) {
    (TODO
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner))
    .push_back(Box::new(f));
    let none: Option<&AnyObject> = None;
    // SAFETY: NSObject's perform on the main thread: a class method of ours taking an object (nil); a BOOL
    unsafe {
        let _: () = msg_send![Target::class(), performSelectorOnMainThread: sel!(hooks:),
            withObject: none, waitUntilDone: Bool::YES];
    }
}

/// `f`'s answer on the main thread ([`on_main`]).
fn ask_main<R: Send + 'static>(
    f: impl FnOnce(MainThreadMarker) -> R + Send + 'static,
) -> Option<R> {
    let (tx, rx) = mpsc::channel();
    on_main(move |m| _ = tx.send(f(m)));
    rx.recv_timeout(Duration::from_secs(10)).ok()
}

/// Whether the egui window is key and, when not, whether the app is active (a refused activation, or a locked screen,
/// leaves it not; the app active without the window key is a failure where nothing covers it).
#[derive(Clone, Copy)]
struct Focus {
    key: bool,
    active: bool,
}

impl Focus {
    fn now(mtm: MainThreadMarker) -> Focus {
        let active = NSApplication::sharedApplication(mtm).isActive();
        Focus {
            key: key(mtm),
            active,
        }
    }

    /// As the hooks' lines say it: `yes`, `no (app active)`, `no (app inactive)`.
    fn said(self) -> &'static str {
        match (self.key, self.active) {
            (true, _) => "yes",
            (false, true) => "no (app active)",
            (false, false) => "no (app inactive)",
        }
    }
}

/// The test hooks' activation, as the user's click would make: the app activated (its windows left as they are, a
/// minimised one too), then up to 2 s for the egui window to be key (another app in front, or a locked screen, keeps
/// it not; none waited for while it is minimised or hidden: it cannot be). The hooks then say the focus as they find
/// it on the main thread when they act ([`Focus::now`]): the window may gain or lose the key after this wait.
fn activate() {
    let shown = ask_main(|m| {
        #[allow(deprecated)]
        NSApplication::sharedApplication(m).activateIgnoringOtherApps(true);
        let w = with(|b| b.win.as_ref().map(|w| w.0.clone())).flatten();
        w.is_some_and(|w| w.isVisible() && !w.isMiniaturized())
    });
    let t = Instant::now();
    while shown == Some(true)
        && !ask_main(key).unwrap_or(true)
        && t.elapsed() < Duration::from_secs(2)
    {
        std::thread::sleep(Duration::from_millis(100))
    }
}

/// The test hook's `menu=` with the bar up (a hook's thread): the app activated as a click would ([`activate`];
/// `x5desk: menu: key yes|no (app active)|no (app inactive)`, whether the egui window is key as the items are
/// validated, and if not the app active), then each item named, found by its identifier (Open Recent's once its submenu
/// was built, [`item`]; a submenu's refused), its menu validated (`update`, as opening it would) and its state said
/// (`x5desk: menu: <id>: enabled|disabled`), then performed as a click performs it (`performActionForItemAtIndex:`, its
/// `run:` action or AppKit's; none when disabled).
pub fn menu(ids: Vec<String>) {
    activate();
    on_main(move |m| {
        eprintln!("x5desk: menu: key {}", Focus::now(m).said());
        for id in ids {
            let Some((i, m, run)) = with(|b| item(b, &id)).flatten() else {
                eprintln!("x5desk: menu: {id}: no such item");
                continue;
            };
            // a submenu's item opens it: menu tracking, which would hold the run loop
            if matches!(run, Some(Do::Services | Do::Recent)) {
                eprintln!("x5desk: menu: {id}: a submenu");
                continue;
            }
            m.update();
            let on = i.isEnabled();
            eprintln!(
                "x5desk: menu: {id}: {}",
                if on { "enabled" } else { "disabled" }
            );
            if on {
                m.performActionForItemAtIndex(m.indexOfItem(&i))
            }
        }
    });
}

/// The bar's item of id `id` (a table item's own key's, or one of File › Open Recent's, the submenu built first as
/// AppKit builds it as it opens, through its delegate's `menuNeedsUpdate:`), its menu, what it does (none: Open
/// Recent's).
fn item(b: &Bar, id: &str) -> Option<(Retained<NSMenuItem>, Retained<NSMenu>, Option<Do>)> {
    if let Some(x) = b.items.iter().find(|x| x.0.id == id && x.1 == 0) {
        return Some((x.3.clone(), b.menus[x.2].2.clone(), Some(x.0.run)));
    }
    id.strip_prefix(super::RECENT)?.strip_prefix('.')?;
    needs_update(&b.recent);
    let name = format!("x5.{id}");
    let i = b
        .recent
        .itemArray()
        .iter()
        .find(|i| i.identifier().is_some_and(|n| n.to_string() == name))?;
    Some((i, b.recent.clone(), None))
}

/// `menu`'s delegate told it is about to show (`menuNeedsUpdate:`), as AppKit tells it.
fn needs_update(menu: &NSMenu) {
    if let Some(d) = menu.delegate() {
        // SAFETY: the delegate's NSMenuDelegate method (ours implements it), with its menu
        unsafe {
            let _: () = msg_send![&*d, menuNeedsUpdate: menu];
        }
    }
}

/// The test hook's `menudump=` with the bar up (a hook's thread): activated as `menu=` is (`x5desk: menu: key …` as the
/// dump validates), Open Recent built as opening it would, the file's steps taken, one a line ([`step`]: a menu opened
/// or closed for its delegate, an item retitled as another window's validation does, the responder taken out of its
/// slot), each menu validated, then the table's lines with what AppKit holds (`… | want <…> | got "<title>" <action>
/// "<key>" <mask> <on|off|appkit-on|appkit-off> <✓|-> <shown|hidden|hidden when-hidden>`: AppKit's own items as AppKit
/// validated them, not counted; a hidden item whose key AppKit still matches; AppKit's own rewrite said, not counted:
/// x5desk Help's key blanked; the plain keys wanted shown while their menu is open), Open Recent's items in order as
/// AppKit holds them (`… dump: file.recent items: <ids, separator>`, ` | want <…> MISMATCH`, counted, where it holds
/// anything else), `x5desk: menu: dump: <n> mismatches`, Fn-F on AppKit's hidden full-screen item ([`fn_f`], `… dump:
/// fn-f on|off`), AppKit's additions to Edit, View and Window (`… dump: <menu id> extras: <titles>|none`, Window's list
/// of windows left out), automatic window tabbing (`… dump: window tabbing on|off`), the Edit responder in its slot (`…
/// dump: responder ours|not ours`) and whether NSApp's Services, Windows and Help menus are ours; written in one piece.
/// After `unchain` a UI pass is asked for, whose `logic` puts the responder back ([`rechain`]).
pub fn dump(ctx: &eframe::egui::Context, steps: String) {
    activate();
    let again = steps.lines().any(|l| l.trim() == "unchain");
    on_main(move |m| {
        // the focus the items are validated with below (no event comes in between)
        let f = Focus::now(m);
        let said: Vec<String> = (steps.lines().map(str::trim).filter(|l| !l.is_empty()))
            .map(|l| with(|b| step(b, l)).unwrap_or_else(|| format!("menu: dump: {l}: no bar")))
            .collect();
        let lines = with(|b| dump_lines(b, f.key, m)).unwrap_or_default();
        let s = (said.iter().chain(&lines))
            .fold(format!("x5desk: menu: key {}\n", f.said()), |s, l| {
                s + "x5desk: " + l + "\n"
            });
        eprint!("{s}")
    });
    if again {
        ctx.request_repaint()
    }
}

/// A step of the test hook's `menudump=` before its dump, said (`menu: dump: <step>: <what it did>`): `open <menu id>`
/// and `close <menu id>` (its delegate told the menu opens or closed, as AppKit tells it: the plain keys shown, then
/// cleared), `title <identifier> <title>` (the installed item retitled, as a native panel's window does Undo's while
/// it is key: the next validation must put ours back), `validate <identifier>` (the item validated by ours, as AppKit
/// asks while the egui window is key: our target for our items, the Edit responder for Undo … Select All; `on`, `off`,
/// or `not ours`), `unchain` (winit's view's next responder the window again, the responder out of its slot, as winit
/// may leave it: the next pass's `logic` must put it back).
fn step(b: &Bar, s: &str) -> String {
    let mut w = s.splitn(3, ' ');
    let (verb, name, rest) = (w.next().unwrap_or(""), w.next().unwrap_or(""), w.next());
    let done = match verb {
        "open" | "close" => match b.menus.iter().find(|m| m.0.id == name) {
            Some((_, _, menu)) => match menu.delegate() {
                // SAFETY: the delegate's NSMenuDelegate methods (ours implements both), with its menu
                Some(d) => unsafe {
                    match verb {
                        "open" => {
                            let _: () = msg_send![&*d, menuWillOpen: &**menu];
                        }
                        _ => {
                            let _: () = msg_send![&*d, menuDidClose: &**menu];
                        }
                    }
                    "done"
                },
                None => "no delegate",
            },
            None => "no such menu",
        },
        "validate" => {
            let mut i = b.items.iter().map(|x| &x.3);
            match i.find(|i| i.identifier().is_some_and(|n| n.to_string() == name)) {
                // SAFETY: `validateMenuItem:` of ours (the target's, the responder's), with an item of the bar's
                Some(i) => unsafe {
                    let ours = i
                        .target()
                        .is_some_and(|t| std::ptr::eq(&*t, b.target.as_ref()));
                    let on: Option<Bool> = match () {
                        _ if ours => Some(msg_send![&*b.target, validateMenuItem: &**i]),
                        _ if i.action().and_then(edit_item).is_some() => {
                            Some(msg_send![&*b.edit, validateMenuItem: &**i])
                        }
                        _ => None,
                    };
                    on.map_or("not ours", |o| ["off", "on"][o.as_bool() as usize])
                },
                None => "no such item",
            }
        }
        "unchain" => match &b.win {
            // SAFETY: the view's next responder the window, alive as long as the view
            Some((w, v)) => unsafe {
                v.setNextResponder(Some(w));
                "done"
            },
            None => "no window",
        },
        "title" => {
            let i = b
                .items
                .iter()
                .map(|x| &x.3)
                .find(|i| i.identifier().is_some_and(|n| n.to_string() == name));
            match (i, rest) {
                (Some(i), Some(t)) => {
                    i.setTitle(&NSString::from_str(t));
                    "done"
                }
                (None, _) => "no such item",
                _ => "no title",
            }
        }
        _ => "no such step",
    };
    format!("menu: dump: {s}: {done}")
}

fn dump_lines(b: &Bar, key: bool, mtm: MainThreadMarker) -> Vec<String> {
    // Open Recent built as opening it would, then each menu validated
    needs_update(&b.recent);
    for m in b.menus.iter().map(|m| &m.2).chain([&b.recent]) {
        m.update()
    }
    let s = super::state();
    let (mut v, mut bad) = (vec![], 0);
    let wants = super::wants(&s, Os::Mac, &super::recents());
    // Open Recent's items in order as wanted (a separator before Clear Menu with a file) and as AppKit holds them
    let mut want: Vec<String> = (wants.iter())
        .filter(|w| {
            w.id.strip_prefix(super::RECENT)
                .is_some_and(|r| r.starts_with('.'))
        })
        .map(|w| w.id.to_string())
        .collect();
    if want.len() > 1 {
        want.insert(want.len() - 1, "separator".into())
    }
    let held: Vec<String> = (b.recent.itemArray().into_iter())
        .map(|i| match i.identifier() {
            _ if i.isSeparatorItem() => "separator".into(),
            Some(n) => (n.to_string().strip_prefix("x5.").map(String::from))
                .unwrap_or_else(|| n.to_string()),
            None => format!("{:?}", i.title().to_string()),
        })
        .collect();
    for w in wants {
        let Some(k) = w.k else {
            let m = b
                .menus
                .iter()
                .find(|m| m.0.id == w.id)
                .map(|m| m.2.title().to_string());
            let got = m.map_or("none".into(), |t| format!("{t:?} menu"));
            bad += (got != w.text()) as usize;
            v.push(format!("menu: {} | want {} | got {got}", w.id, w.text()));
            continue;
        };
        // a table item's key, else one of Open Recent's items (no table item: `item` none)
        let found = (b.items.iter().find(|x| x.0.id == w.id && x.1 == k))
            .map(|x| (Some(x.0), Some(x.2), x.3.clone()))
            .or_else(|| {
                let name = format!("x5.{}", w.id);
                let mut i = b.recent.itemArray().into_iter();
                let i = i.find(|i| i.identifier().is_some_and(|n| n.to_string() == name))?;
                Some((None, None, i))
            });
        let Some((item, mi, ns)) = found else {
            bad += 1;
            v.push(format!("menu: {} | want {} | got none", w.id, w.text()));
            continue;
        };
        let act = ns
            .action()
            .map_or("-".into(), |a| a.name().to_string_lossy().into_owned());
        let to = ns.target();
        let target = to
            .as_ref()
            .map(|t| t.class().name().to_string_lossy().into_owned());
        let ours = to
            .as_deref()
            .is_some_and(|t| std::ptr::eq(t, b.target.as_ref()));
        let c = ns.keyEquivalent().to_string();
        let mask = ns.keyEquivalentModifierMask().0 as u64;
        let on = ns.isEnabled();
        let check = ns.state() == NSControlStateValueOn;
        // a hidden item's key still matched (`allowsKeyEquivalentWhenHidden`)
        let keyed = ns.isHidden() && ns.allowsKeyEquivalentWhenHidden();
        let got = format!(
            "{:?} {act} {} {mask:#x} {} {} {}",
            ns.title().to_string(),
            if c.is_empty() {
                "-".to_string()
            } else {
                format!("{c:?}")
            },
            // AppKit's own items as AppKit validated them, which the table does not decide
            match w.on {
                Some(_) => ["off", "on"][on as usize],
                None => ["appkit-off", "appkit-on"][on as usize],
            },
            if check { "✓" } else { "-" },
            match (ns.isHidden(), keyed) {
                (false, _) => "shown",
                (true, false) => "hidden",
                (true, true) => "hidden when-hidden",
            }
        );
        let mut note = vec![];
        // a plain key is shown while its menu is open (`plain`), else none
        let open = mi.is_some_and(|mi| b.open.get() & 1 << mi != 0);
        let shows = w.key.as_deref() == Some("") && open;
        let (want_key, want_mask) = match (shows, item) {
            (true, Some(item)) => {
                note.push("its menu open: the plain key shown");
                (item.keys.on(Os::Mac).map(|x| x.appkit())).unwrap_or_default()
            }
            _ => (w.key.clone().unwrap_or_default(), w.mask),
        };
        let cmd = item.and_then(Item::cmd);
        let key_ok = match () {
            _ if cmd == Some(Cmd::Help) && c.is_empty() => {
                note.push("AppKit blanked its key (the system's Show Help menu takes Shift-Cmd-/)");
                true
            }
            // exact: AppKit keeps the case installed, and ('Z', Shift-Cmd) would match no real Shift-Cmd-Z
            _ => (c.as_str(), mask) == (want_key.as_str(), want_mask),
        };
        // Quit rerouted (`finder::reroute`): the handler's `quit:`
        let sub = |m: &NSMenu| ns.submenu().is_some_and(|x| std::ptr::eq(&*x, m));
        let act_ok = match item.map(|i| i.run) {
            Some(Do::Quit) => act == "quit:" && target.as_deref() == Some("X5deskAppleEvents"),
            Some(Do::Services) => sub(&b.services),
            Some(Do::Recent) => sub(&b.recent),
            // ours, at our target (Open Recent's items too); AppKit's nil-target
            Some(Do::App(_)) | None => act == w.act && ours,
            _ => act == w.act && to.is_none(),
        };
        // Open Recent's items show something: the window key or not
        let on_ok = match (w.on, cmd) {
            (Some(o), Some(c)) => on == (o && (kind(c) != Kind::Content || key)),
            (Some(o), None) if item.is_none() => on == o,
            _ => true,
        };
        let title_ok = ns.title().to_string() == w.title;
        // a second key: hidden, its key matched all the same
        let hid_ok = ns.isHidden() == (k > 0) && keyed == (k > 0);
        let ok = key_ok && act_ok && on_ok && title_ok && check == w.check && hid_ok;
        bad += !ok as usize;
        let note = match note.is_empty() {
            true => String::new(),
            false => format!(" ({})", note.join("; ")),
        };
        let x = if ok { "" } else { " MISMATCH" };
        v.push(format!(
            "menu: {} | want {} | got {got}{note}{x}",
            w.id,
            w.text()
        ));
    }
    // nothing else in Open Recent: no item left of an older list, no separator without a file
    let x = match held == want {
        true => String::new(),
        false => format!(" | want {} MISMATCH", want.join(", ")),
    };
    bad += !x.is_empty() as usize;
    v.push(format!(
        "menu: dump: file.recent items: {}{x}",
        held.join(", ")
    ));
    v.push(format!("menu: dump: {bad} mismatches"));
    // AppKit's hidden full-screen item beside ours, Fn-F on it
    let f = |i: &NSMenuItem| {
        i.action() == Some(sel!(toggleFullScreen:))
            && i.keyEquivalent().to_string() == "f"
            && i.keyEquivalentModifierMask().0 as u64 == FN
            && i.isHidden()
            && i.allowsKeyEquivalentWhenHidden()
    };
    let view = b.menus.iter().find(|m| m.0.id == "view");
    let on = view.is_some_and(|m| m.2.itemArray().iter().any(|i| f(&i)));
    v.push(format!("menu: dump: fn-f {}", ["off", "on"][on as usize]));
    // AppKit's additions: Edit's extras (the registered defaults), View's and Window's tab items (tabbing off); not
    // Window's list of windows (`makeKeyAndOrderFront:`)
    for id in ["edit", "view", "window"] {
        let m = b.menus.iter().find(|m| m.0.id == id).map(|m| m.2.clone());
        let extras: Vec<String> = (m.iter().flat_map(|m| m.itemArray()))
            .filter(|i| {
                !i.isSeparatorItem()
                    && i.identifier()
                        .is_none_or(|n| !n.to_string().starts_with("x5."))
                    && i.action() != Some(sel!(makeKeyAndOrderFront:))
            })
            .map(|i| format!("{:?}", i.title().to_string()))
            .collect();
        let extras = if extras.is_empty() {
            "none".to_string()
        } else {
            extras.join(", ")
        };
        v.push(format!("menu: dump: {id} extras: {extras}"));
    }
    // AppKit adds no tab items to a bar set after launch with no window key, so the setting itself too
    let tabs = NSWindow::allowsAutomaticWindowTabbing(mtm);
    v.push(format!(
        "menu: dump: window tabbing {}",
        ["off", "on"][tabs as usize]
    ));
    v.push(format!(
        "menu: dump: responder {}",
        ["not ours", "ours"][chained(b) as usize]
    ));
    let app = NSApplication::sharedApplication(mtm);
    let ours = |m: Option<Retained<NSMenu>>, x: Option<&NSMenu>| {
        ["not ours", "ours"][m.as_deref().zip(x).is_some_and(|(m, x)| std::ptr::eq(m, x)) as usize]
    };
    let of = |id: &str| b.menus.iter().find(|m| m.0.id == id).map(|m| &*m.2);
    v.push(format!(
        "menu: dump: services {}, windows {}, help {}",
        ours(app.servicesMenu(), Some(&b.services)),
        ours(app.windowsMenu(), of("window")),
        ours(app.helpMenu(), of("help"))
    ));
    v
}

/// A CGEvent, opaque (CoreGraphics' `CGEventRef`, `^{__CGEvent=}` to the runtime).
#[repr(C)]
struct CgEvent {
    _p: [u8; 0],
}

// SAFETY: the runtime's encoding of a pointer to CoreGraphics' opaque `struct __CGEvent`
unsafe impl RefEncode for CgEvent {
    const ENCODING_REF: Encoding = Encoding::Pointer(&Encoding::Struct("__CGEvent", &[]));
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGEventSourceCreate(state: i32) -> *mut c_void;
    fn CGEventCreateKeyboardEvent(source: *mut c_void, key: u16, down: bool) -> *mut CgEvent;
    fn CGEventSetFlags(event: *mut CgEvent, flags: u64);
    fn CGEventSetIntegerValueField(event: *mut CgEvent, field: u32, value: i64);
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(cf: *const c_void);
}

/// kCGEventSourceStatePrivate
const PRIVATE: i32 = -1;
/// kCGKeyboardEventAutorepeat
const AUTOREPEAT: u32 = 8;
/// CGEventFlags' numeric pad and secondary Fn bits, which arrows and function keys carry
const NUMPAD: u64 = 1 << 21;
const FN: u64 = 1 << 23;

/// A key spec of the test hook's (`menu::spec`'s names: `cmd+shift+z`, `left`, `f10`, `plus`) as a real keyboard sends
/// it on a US layout: the key's code (its position, ANSI) and the event's flags (the modifiers; Plus and
/// Questionmark are Shift's; the arrows carry the numeric pad's and Fn's bits, the function keys Fn's).
pub fn cg_key(spec: &str) -> Option<(u16, u64)> {
    let mut parts: Vec<&str> = spec.split('+').collect();
    let name = parts.pop()?;
    let mut flags = 0;
    for p in parts {
        flags |= match p {
            "cmd" => super::COMMAND,
            "ctrl" => super::CONTROL,
            "alt" => super::OPTION,
            "shift" => super::SHIFT,
            "fn" => FN,
            _ => return None,
        }
    }
    let letters = "asdfhgzxcv_bqweryt";
    let code = match name {
        n if n.len() == 1 && letters.contains(n) && n != "_" => letters.find(n)? as u16,
        "1" => 18,
        "2" => 19,
        "3" => 20,
        "4" => 21,
        "6" => 22,
        "5" => 23,
        "equals" => 24,
        "9" => 25,
        "7" => 26,
        "minus" => 27,
        "8" => 28,
        "0" => 29,
        "o" => 31,
        "u" => 32,
        "i" => 34,
        "p" => 35,
        "enter" => 36,
        "l" => 37,
        "j" => 38,
        "k" => 40,
        "comma" => 43,
        "slash" => 44,
        "n" => 45,
        "m" => 46,
        "tab" => 48,
        "space" => 49,
        "backspace" => 51,
        "escape" => 53,
        "plus" => {
            flags |= super::SHIFT;
            24
        }
        "questionmark" => {
            flags |= super::SHIFT;
            44
        }
        "left" | "right" | "down" | "up" => {
            flags |= NUMPAD | FN;
            123 + ["left", "right", "down", "up"]
                .iter()
                .position(|x| *x == name)? as u16
        }
        "delete" => {
            flags |= FN;
            117
        }
        f if f.starts_with('f') => {
            flags |= FN;
            let n: usize = f[1..].parse().ok()?;
            *[122u16, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111].get(n.checked_sub(1)?)?
        }
        _ => return None,
    };
    Some((code, flags))
}

/// Sends key `code` with `flags` down and up, built the way a real press arrives (a CGEvent created in this process,
/// never posted, wrapped by NSEvent; AppKit derives its characters from the layout), through `NSApp.sendEvent:`: the
/// bar's key-equivalent search with validation, then the key window's view (winit's `keyDown:`), winit's Cmd key-up.
/// `repeat`: a held key's repeat instead, down alone, posted to the app's own queue (never the system's).
fn send(mtm: MainThreadMarker, code: u16, flags: u64, repeat: bool) {
    let app = NSApplication::sharedApplication(mtm);
    // SAFETY: a private event source and two keyboard events created (owned, released once each, never posted); the
    // NSEvent wraps (retains) the CGEvent
    unsafe {
        let src = CGEventSourceCreate(PRIVATE);
        for down in [true, false].into_iter().take(if repeat { 1 } else { 2 }) {
            let e = CGEventCreateKeyboardEvent(src, code, down);
            if e.is_null() {
                continue;
            }
            CGEventSetFlags(e, flags);
            CGEventSetIntegerValueField(e, AUTOREPEAT, repeat as i64);
            let n: Option<Retained<NSEvent>> = msg_send![NSEvent::class(), eventWithCGEvent: e];
            match n {
                // through the queue, as a real key comes: the run loop makes it NSApp's current event, which our
                // full-screen item reads for a repeat
                Some(n) if repeat => app.postEvent_atStart(&n, false),
                Some(n) => app.sendEvent(&n),
                None => {}
            }
            CFRelease(e as *const c_void)
        }
        if !src.is_null() {
            CFRelease(src)
        }
    }
}

/// The test hook's `keys=` with the bar up (a hook's thread), one spec after another: `text:` as egui's events
/// (`menu::keys`: typing, no menu's); a key activated as `menu=` is (`x5desk: keys: key yes|no (…)` as it is sent)
/// and sent as a real press ([`send`]; `repeat:<spec>` a held key's repeat), said once sent (`x5desk: keys: <spec>`),
/// then two UI passes waited for (3 s at most: a minimised window runs none), so each spec lands in a pass of its own.
pub fn keys(ctx: &eframe::egui::Context, specs: Vec<String>) {
    for s in specs {
        if s.starts_with("text:") {
            super::keys(ctx, [s]);
            let t = Instant::now();
            while super::pending() && t.elapsed() < Duration::from_secs(10) {
                std::thread::sleep(Duration::from_millis(20))
            }
            continue;
        }
        let (repeat, key) = match s.strip_prefix("repeat:") {
            Some(k) => (true, k),
            None => (false, s.as_str()),
        };
        let Some((code, flags)) = cg_key(key) else {
            eprintln!("x5desk: keys: {s}: no such key");
            continue;
        };
        activate();
        let n = ask_main(move |m| {
            eprintln!("x5desk: keys: key {}", Focus::now(m).said());
            send(m, code, flags, repeat);
            eprintln!("x5desk: keys: {s}");
            super::passes()
        });
        let t = Instant::now();
        while n.is_some_and(|n| super::passes() < n + 2) && t.elapsed() < Duration::from_secs(3) {
            ctx.request_repaint();
            std::thread::sleep(Duration::from_millis(20))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The test hook's specs as a US ANSI keyboard sends them: the key's position and the flags, Plus and
    /// Questionmark with Shift, the arrows with the numeric pad's and Fn's bits, the function keys with Fn's.
    #[test]
    fn cg_keys() {
        use crate::menu::{COMMAND, CONTROL, OPTION, SHIFT};
        assert_eq!(cg_key("cmd+z"), Some((6, COMMAND)));
        assert_eq!(cg_key("cmd+shift+z"), Some((6, COMMAND | SHIFT)));
        assert_eq!(cg_key("cmd+y"), Some((16, COMMAND)));
        assert_eq!(cg_key("cmd+a"), Some((0, COMMAND)));
        assert_eq!(cg_key("cmd+b"), Some((11, COMMAND)));
        assert_eq!(cg_key("s"), Some((1, 0)));
        assert_eq!(cg_key("cmd+plus"), Some((24, COMMAND | SHIFT)));
        assert_eq!(cg_key("cmd+equals"), Some((24, COMMAND)));
        assert_eq!(cg_key("cmd+minus"), Some((27, COMMAND)));
        assert_eq!(cg_key("cmd+0"), Some((29, COMMAND)));
        assert_eq!(cg_key("cmd+1"), Some((18, COMMAND)));
        assert_eq!(cg_key("cmd+5"), Some((23, COMMAND)));
        assert_eq!(cg_key("cmd+comma"), Some((43, COMMAND)));
        assert_eq!(cg_key("cmd+questionmark"), Some((44, COMMAND | SHIFT)));
        assert_eq!(cg_key("ctrl+cmd+f"), Some((3, CONTROL | COMMAND)));
        assert_eq!(cg_key("fn+f"), Some((3, FN)));
        assert_eq!(cg_key("alt+cmd+h"), Some((4, OPTION | COMMAND)));
        assert_eq!(cg_key("left"), Some((123, NUMPAD | FN)));
        assert_eq!(cg_key("shift+right"), Some((124, SHIFT | NUMPAD | FN)));
        assert_eq!(cg_key("f10"), Some((109, FN)));
        assert_eq!(cg_key("f1"), Some((122, FN)));
        assert_eq!(cg_key("space"), Some((49, 0)));
        assert_eq!(cg_key("backspace"), Some((51, 0)));
        assert_eq!(cg_key("escape"), Some((53, 0)));
        for bad in ["", "hyper+z", "f0", "f13", "_", "cmd+"] {
            assert_eq!(cg_key(bad), None, "{bad}");
        }
    }
}
