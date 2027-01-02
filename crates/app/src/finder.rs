//! What macOS asks of the app through Apple events and the app menu (macOS only): files to open, and its Quit.
//!
//! Files: a double-click or Open With in Finder, a drop on the Dock icon, `open <file>`. They come as kAEOpenDocuments
//! Apple events, which winit 0.30 leaves to AppKit's own handler, and that has nobody to give them to (winit's
//! application delegate has no `application:openURLs:`, the app no NSDocument). [`watch`], from main() before eframe
//! runs, puts a handler of ours in its place at the one point that works: `-[NSApplication finishLaunching]` installs
//! AppKit's handlers, posts NSApplicationWillFinishLaunchingNotification, dispatches the launch's event (`oapp`, or
//! `odoc` with the files) and only then sends `applicationDidFinishLaunching:`, where winit starts and eframe calls the
//! app creator. One installed before is replaced by AppKit's, one installed in the app creator misses the launch's
//! files (both tried). The handler queues the paths and wakes the UI, which takes them each frame ([`take`]) and opens
//! them in the Library, never as a drop onto the Edit place's timeline; the launch's wait for its first frame.
//!
//! Quit: a plain Quit becomes the window's close, which the questions may hold up (an unsaved project's, `unsaved.rs`,
//! and the quit question, `quit.rs`), instead of AppKit's `terminate:`, whose end no question can stop. The app menu's
//! Quit (Cmd-Q), built as `terminate:` (the menu bar of the table's, `menu/mac.rs`; winit's one-menu bar under the
//! hook's `menubar=off`), is retargeted at the app's start ([`reroute`]); kAEQuitApplication (the Dock's Quit, a
//! script's `quit`, the session's end) gets a handler of ours beside `odoc`'s. The menu's Quit and a plain quit event
//! both ask for the close through the window's inbox (`inbox.rs`), having made the window able to draw first while a
//! close would ask ([`close`], through [`front`]: the app unhidden if it was hidden, Cmd-H, which the Dock's Quit
//! leaves so; minimised windows restored; the app activated), so the question shows at once; with nothing to ask
//! about the window is left as it is and closes unseen. The menus' commands that show something call [`front`] alone,
//! with no such gate. A quit whose reason (kAEQuitReason) says the
//! session ends (log out, restart, shut down, quit all: [`ends`]) goes on to `terminate:` at once instead, with no
//! question, no inbox and nothing shown, unsaved changes to the project lost: its applicationWillTerminate reaches
//! eframe's `on_exit`, whose end is bounded (the agents' hand-back too), then AppKit exits.
//!
//! Safe: Apple events and menu actions arrive on the main thread from the event loop, between winit's callbacks, not
//! inside an egui pass (the test hooks' presses and events too: [`press_quit`], [`send_quit`], [`send_open`], [`hide`],
//! [`minimise`] and [`restore`] perform on the main thread's run loop, as a key press or another process's event
//! comes); the handlers touch AppKit's app and windows there, take a queue's lock to push, read agents' unfinished work
//! under the hosting's and its host's locks (the pass takes the same ones; each let go within the read, none held
//! into AppKit), then ask egui's context (thread safe) for a repaint. A panic in that read (a lock poisoned by a host's
//! task that panicked) is caught and counted as work unfinished ([`caught`]): nothing unwinds into AppKit's dispatch
//! (objc2's methods are `extern "C-unwind"`). Launching and reopening (a click on the Dock icon) stay AppKit's, and
//! AppKit still sends `applicationDidFinishLaunching:` after a launch `odoc` of ours (tried). NSAppleEventManager's
//! `setEventHandler:…` is the documented way to override an AppKit handler (from `applicationWillFinishLaunching:`,
//! which winit's delegate lacks: its notification is the same point), and winit's own classes stay untouched (the
//! Quit item, ours or winit's, only gets another target and action).

use crate::inbox::{self, Ask};
use eframe::egui;
use objc2::{
    ClassType, MainThreadMarker, MainThreadOnly, define_class, msg_send,
    rc::Retained,
    runtime::{AnyObject, Bool, NSObject},
    sel,
};
use objc2_app_kit::{NSApplication, NSApplicationWillFinishLaunchingNotification, NSMenuItem};
use objc2_foundation::{
    NSAppleEventDescriptor, NSAppleEventManager, NSNotification, NSNotificationCenter,
};
use std::{
    path::PathBuf,
    sync::{
        Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
};

/// Under the test hook (main sets it): a plain Quit's close says on stderr what it did to show the window ([`close`]).
pub static HOOK: AtomicBool = AtomicBool::new(false);

/// A close would ask by the window's pass's side of the work, as the pass saw it last (`App::logic`, from
/// `quit::pass_would_ask`): the user's exports run or wait (they begin in a pass), a live output runs, or the project
/// has changes neither saved nor dropped. With agents' unfinished work ([`AGENTS`], never part of this word) what a
/// close would ask about, and a plain Quit's handler shows the window first only then ([`close`]).
pub static ASKS: AtomicBool = AtomicBool::new(false);

/// The window's hosting of agents, once it hosts ([`agents`]): their unfinished work read at the quit itself, as an
/// agent may begin or end some while the window runs no pass.
static AGENTS: OnceLock<mcp::window::Local> = OnceLock::new();

/// The window hosts agents through `h` (its app creator).
pub fn agents(h: mcp::window::Local) {
    _ = AGENTS.set(h)
}

/// The files asked for that the UI has not taken yet, and its context once it is up.
static Q: Mutex<(Vec<PathBuf>, Option<egui::Context>)> = Mutex::new((Vec::new(), None));

fn q() -> MutexGuard<'static, (Vec<PathBuf>, Option<egui::Context>)> {
    Q.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A FourCharCode (event class, event id, keyword).
const fn code(c: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*c)
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and Handler implements no Drop
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "X5deskAppleEvents"]
    struct Handler;

    impl Handler {
        /// NSApplicationWillFinishLaunchingNotification: AppKit's handlers are in, the launch's event comes next.
        #[unsafe(method(launching:))]
        fn launching(&self, _: &NSNotification) {
            let m = NSAppleEventManager::sharedAppleEventManager();
            // SAFETY: `open:reply:` and `quitEvent:reply:` are ours, with the arguments the manager passes; the
            // handler lives for good
            unsafe {
                let _: () = msg_send![&m, setEventHandler: self, andSelector: sel!(open:reply:),
                    forEventClass: code(b"aevt"), andEventID: code(b"odoc")];
                let _: () = msg_send![&m, setEventHandler: self, andSelector: sel!(quitEvent:reply:),
                    forEventClass: code(b"aevt"), andEventID: code(b"quit")];
            }
        }

        /// kAEOpenDocuments
        #[unsafe(method(open:reply:))]
        fn open(&self, ev: &NSAppleEventDescriptor, _reply: &NSAppleEventDescriptor) {
            push(files(ev))
        }

        /// kAEQuitApplication: the session ends ([`ends`]): AppKit's own quit at once, else the window's close, shown
        /// first while the close would ask ([`close`]). Only an event this process sent itself from another thread,
        /// which nothing does ([`send_quit`] sends from the main thread's run loop), comes off the main thread, where
        /// nothing of AppKit's may be touched: the window's close alone.
        #[unsafe(method(quitEvent:reply:))]
        fn quit_event(&self, ev: &NSAppleEventDescriptor, _reply: &NSAppleEventDescriptor) {
            let r = reason(ev);
            let Some(m) = MainThreadMarker::new() else {
                return inbox::push(Ask::Close);
            };
            if !ends(r) {
                return close(m);
            }
            let w = r.map_or(String::new(), |c| String::from_utf8_lossy(&c.to_be_bytes()).into_owned());
            eprintln!("x5desk: quit: the session ends ({w}): x5desk quits without asking");
            NSApplication::sharedApplication(m).terminate(None)
        }

        /// The test hooks' events ([`send_quit`], [`send_open`]), sent from the main thread's run loop: an Apple event
        /// a process sends itself is handled at once, on the thread that sends it, so here it is handled between
        /// winit's callbacks, as AppKit hands on one from another process.
        #[unsafe(method(sendEvent:))]
        fn send_now(ev: &NSAppleEventDescriptor) {
            let none: *mut *mut AnyObject = std::ptr::null_mut();
            // SAFETY: the send with its options (kAENoReply), a timeout in seconds and no error out-parameter
            let r: Option<Retained<NSAppleEventDescriptor>> =
                unsafe { msg_send![ev, sendEventWithOptions: 1usize, timeout: 10.0f64, error: none] };
            if r.is_none() {
                eprintln!("x5desk: the test hook's Apple event was not sent")
            }
        }

        /// The test hook's press of the app menu's Quit ([`press_quit`]), on the main thread's run loop as Cmd-Q's.
        #[unsafe(method(pressQuit:))]
        fn press_quit_now(_: Option<&AnyObject>) {
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            match quit_items(mtm).into_iter().next() {
                Some((m, n, _)) => m.performActionForItemAtIndex(n),
                None => eprintln!("x5desk: askquit: the app menu has no Quit"),
            }
        }

        /// The test hook's Hide ([`hide`]), on the main thread's run loop as Cmd-H's (AppKit hides the app soon after).
        #[unsafe(method(hideApp:))]
        fn hide_now(_: Option<&AnyObject>) {
            if let Some(mtm) = MainThreadMarker::new() {
                NSApplication::sharedApplication(mtm).hide(None)
            }
        }

        /// The test hook's minimise ([`minimise`]), on the main thread's run loop: the windows on screen minimised as
        /// by their yellow buttons, then with `away` (not nil) another app in front, as after a click on its window:
        /// the app hidden a moment later, which activates another app (`deactivate` left it active here), and
        /// unhidden without being activated. What came of it is said from the run loop, which runs whether or not
        /// eframe runs a pass ([`Handler::minimised`]).
        #[unsafe(method(minimiseApp:))]
        fn minimise_now(away: Option<&AnyObject>) {
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            let app = NSApplication::sharedApplication(mtm);
            for w in app.windows().iter().filter(|w| w.isVisible() && !w.isMiniaturized()) {
                w.miniaturize(None)
            }
            match away {
                Some(_) => later(sel!(hideAway:), 0.5),
                None => later(sel!(minimised:), 1.0),
            }
        }

        /// The minimise's `away`: the app hidden, then unhidden without being activated.
        #[unsafe(method(hideAway:))]
        fn hide_away(_: Option<&AnyObject>) {
            if let Some(mtm) = MainThreadMarker::new() {
                NSApplication::sharedApplication(mtm).hide(None);
                later(sel!(unhideAway:), 1.0)
            }
        }

        /// The test hook's restore as from the Dock ([`restore`]), on the main thread's run loop: the minimised
        /// windows restored (`deminiaturize:`, which egui does not hear of) and the app activated, as a click on the
        /// window's Dock tile does; what came of it said a second later ([`Handler::minimised`]).
        #[unsafe(method(restoreApp:))]
        fn restore_now(_: Option<&AnyObject>) {
            let Some(mtm) = MainThreadMarker::new() else {
                return;
            };
            let app = NSApplication::sharedApplication(mtm);
            for w in app.windows().iter().filter(|w| w.isMiniaturized()) {
                w.deminiaturize(None)
            }
            #[allow(deprecated)]
            app.activateIgnoringOtherApps(true);
            later(sel!(minimised:), 1.0)
        }

        /// Its unhide, a second after the hide.
        #[unsafe(method(unhideAway:))]
        fn unhide_away(_: Option<&AnyObject>) {
            if let Some(mtm) = MainThreadMarker::new() {
                NSApplication::sharedApplication(mtm).unhideWithoutActivation();
                later(sel!(minimised:), 1.0)
            }
        }

        /// What came of the test hook's minimise or restore, on stderr: `x5desk: minfile: windows miniaturized: <n>;
        /// the app active|inactive`.
        #[unsafe(method(minimised:))]
        fn minimised(_: Option<&AnyObject>) {
            if let Some(mtm) = MainThreadMarker::new() {
                eprintln!("x5desk: minfile: {}", state(mtm))
            }
        }

        /// The app menu's Quit (Cmd-Q), retargeted here ([`reroute`]): the window's close, shown first while the close
        /// would ask ([`close`]).
        #[unsafe(method(quit:))]
        fn quit(&self, _sender: Option<&AnyObject>) {
            close(MainThreadMarker::from(self))
        }
    }
);

/// A plain Quit's close (the menu's, a quit event's but the session's end), from the handler on the main thread, asked
/// through the window's inbox. While the close would ask (by the pass's side, [`ASKS`]: the user's exports, a live
/// output, an unsaved project; or agents' renders or recording, [`AGENTS`], a panic in that read counted so:
/// [`caught`]) the window is made able to draw first ([`front`]), so the question shows at once: the pass that takes
/// the close would restore the window too (`App::logic`, which asks AppKit: egui never hears of a minimise the user
/// made), but a hidden window's pass runs on eframe's timer, which App Nap may stretch. With nothing to ask about the
/// window is left as it is, and the pass closes it unseen. Under the hook ([`HOOK`]) what it did is said before the
/// close is asked: `x5desk: finder: quit: unhidden <bool>, restored <n>, the app activated`, or `… nothing
/// unfinished, the window left as it is`.
fn close(mtm: MainThreadMarker) {
    let agents = || AGENTS.get().is_some_and(|h| !h.unfinished().is_empty());
    let busy = ASKS.load(Relaxed) || caught(agents);
    if !busy {
        if HOOK.load(Relaxed) {
            eprintln!("x5desk: finder: quit: nothing unfinished, the window left as it is")
        }
        return inbox::push(Ask::Close);
    }
    let (hidden, n) = front(mtm);
    if HOOK.load(Relaxed) {
        eprintln!("x5desk: finder: quit: unhidden {hidden}, restored {n}, the app activated")
    }
    inbox::push(Ask::Close)
}

/// Makes the window able to draw, on the main thread, with no gate: the app unhidden if it was hidden (Cmd-H),
/// minimised windows restored, the app activated (a plain Quit's [`close`] while it would ask; the menus' commands
/// that show something, `menu/mac.rs`); whether it unhid the app, and how many windows it restored.
pub(crate) fn front(mtm: MainThreadMarker) -> (bool, usize) {
    let app = NSApplication::sharedApplication(mtm);
    let hidden = app.isHidden();
    if hidden {
        app.unhide(None)
    }
    let mut n = 0;
    for w in app.windows().iter().filter(|w| w.isMiniaturized()) {
        w.deminiaturize(None);
        n += 1
    }
    // (`activate` is macOS 14's; winit's `Focus` calls this one too)
    #[allow(deprecated)]
    app.activateIgnoringOtherApps(true);
    (hidden, n)
}

/// Whether `busy` says work is unfinished, a panic in it counted so (the window then shown, and the pass decides):
/// caught here, so it never unwinds into AppKit's dispatch of a handler.
fn caught(busy: impl FnOnce() -> bool) -> bool {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(busy)).unwrap_or(true)
}

/// AppKit's state as the hook's minimise says it: `windows miniaturized: <n>; the app active|inactive`.
fn state(mtm: MainThreadMarker) -> String {
    let app = NSApplication::sharedApplication(mtm);
    let n = app.windows().iter().filter(|w| w.isMiniaturized()).count();
    let a = if app.isActive() { "active" } else { "inactive" };
    format!("windows miniaturized: {n}; the app {a}")
}

/// kAEQuitReason, the reason a kAEQuitApplication may carry.
const WHY: u32 = code(b"why?");

/// Reasons that say the session ends (AERegistry.h): kAELogOut, kAEReallyLogOut, kAEShowRestartDialog,
/// kAEShowShutdownDialog, kAERestart, kAEShutDown, and kAEQuitAll, which the header lists with the last three as
/// kAEQuitReason's values.
const ENDS: [&[u8; 4]; 7] = [
    b"logo", b"rlgo", b"rrst", b"rsdn", b"rest", b"shut", b"quia",
];

/// Whether a quit with reason `r` comes from the session's end (log out, restart, shut down, quit all): it goes on to
/// AppKit's `terminate:` with no question; none (a plain Quit: the Dock's, a script's) or any other: the window's
/// close.
pub fn ends(r: Option<u32>) -> bool {
    r.is_some_and(|r| ENDS.iter().any(|c| code(c) == r))
}

/// A quit event's reason, as a parameter or an attribute (either is seen), a type or an enumerated code.
fn reason(ev: &NSAppleEventDescriptor) -> Option<u32> {
    // SAFETY: paramDescriptorForKeyword: and attributeDescriptorForKeyword: take an AEKeyword, return a descriptor or
    // nil
    let (p, a): (
        Option<Retained<NSAppleEventDescriptor>>,
        Option<Retained<NSAppleEventDescriptor>>,
    ) = unsafe {
        (
            msg_send![ev, paramDescriptorForKeyword: WHY],
            msg_send![ev, attributeDescriptorForKeyword: WHY],
        )
    };
    let d = p.or(a)?;
    Some(d.typeCodeValue())
        .filter(|&c| c != 0)
        .or(Some(d.enumCodeValue()).filter(|&c| c != 0))
}

/// The app menu's Quit item: as built (`terminate:`: the table's, `menu/mac.rs`, or winit's under `menubar=off`), or
/// ours once [`reroute`]d.
fn quit_items(
    mtm: MainThreadMarker,
) -> Vec<(Retained<objc2_app_kit::NSMenu>, isize, Retained<NSMenuItem>)> {
    let Some(bar) = NSApplication::sharedApplication(mtm).mainMenu() else {
        return vec![];
    };
    let quit = |i: &NSMenuItem| {
        i.action()
            .is_some_and(|a| a == sel!(terminate:) || a == sel!(quit:))
    };
    let mut v = vec![];
    for top in bar.itemArray().iter() {
        let Some(m) = top.submenu() else { continue };
        for (n, i) in m.itemArray().iter().enumerate() {
            if quit(&i) {
                v.push((m.clone(), n as isize, i.clone()))
            }
        }
    }
    v
}

/// Retargets the app menu's Quit (`terminate:`: the table's bar's, or winit's under the hook's `menubar=off`) at the
/// window's close; main thread, once the bar is up (the app creator). Said on stderr when there is none.
pub fn reroute() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    let v = quit_items(mtm);
    if v.is_empty() {
        return eprintln!(
            "x5desk: the app menu has no Quit to reroute: Cmd-Q quits without asking"
        );
    }
    // SAFETY: NSObject's init
    let h: Retained<Handler> = unsafe { msg_send![Handler::alloc(mtm), init] };
    for (_, _, i) in v {
        // SAFETY: the target is a Handler, which implements `quit:` (a menu item's action, taking the sender)
        unsafe {
            i.setTarget(Some(&h));
            i.setAction(Some(sel!(quit:)));
        }
    }
    // a menu item keeps no hold on its target
    std::mem::forget(h);
}

/// An Apple event of class `aevt`, id `id`, to this process by its pid, its parameter `param` under `key`.
fn to_me(
    id: &[u8; 4],
    param: Option<(u32, &NSAppleEventDescriptor)>,
) -> Retained<NSAppleEventDescriptor> {
    let pid = std::process::id() as i32;
    // SAFETY: the class methods and setter with their argument types (pid_t; AEEventClass, AEEventID, the target,
    // AEReturnID, AETransactionID; a descriptor and an AEKeyword)
    unsafe {
        let to: Retained<NSAppleEventDescriptor> =
            msg_send![NSAppleEventDescriptor::class(), descriptorWithProcessIdentifier: pid];
        let e: Retained<NSAppleEventDescriptor> = msg_send![
            NSAppleEventDescriptor::class(),
            appleEventWithEventClass: code(b"aevt"), eventID: code(id),
            targetDescriptor: &*to, returnID: -1i16, transactionID: 0i32
        ];
        if let Some((k, d)) = param {
            let _: () = msg_send![&e, setParamDescriptor: d, forKeyword: k];
        }
        e
    }
}

/// Sends event `e` from the main thread's run loop, no reply waited for; any thread.
fn send(e: &NSAppleEventDescriptor) {
    // SAFETY: NSObject's perform on the main thread: a selector of the class's, which takes the event; an object; a
    // BOOL
    unsafe {
        let _: () = msg_send![Handler::class(), performSelectorOnMainThread: sel!(sendEvent:),
            withObject: e, waitUntilDone: Bool::NO];
    }
}

/// Sends this process a kAEQuitApplication by its pid, through the Apple event manager as the Dock or the session's end
/// does, its reason `why` (the test hook's `aequit=`); any thread: sent from the main thread's run loop, no reply
/// waited for.
pub fn send_quit(why: Option<u32>) {
    let r = why.map(NSAppleEventDescriptor::descriptorWithTypeCode);
    send(&to_me(b"quit", r.as_deref().map(|r| (WHY, r))))
}

/// Sends this process a kAEOpenDocuments with file `p` by its pid, as Finder's Open does (the test hook's `aeopen=`);
/// any thread, as [`send_quit`].
pub fn send_open(p: &std::path::Path) {
    let Some(u) = objc2_foundation::NSURL::from_file_path(p) else {
        return eprintln!("x5desk: aeopen: no file URL for {}", p.display());
    };
    let l = NSAppleEventDescriptor::listDescriptor();
    l.insertDescriptor_atIndex(&NSAppleEventDescriptor::descriptorWithFileURL(&u), 0);
    send(&to_me(b"odoc", Some((code(b"----"), &l))))
}

/// Presses the app menu's Quit as Cmd-Q does, through its target and action, from the main thread's run loop between
/// winit's callbacks (the test hook's `askquit=`); any thread.
pub fn press_quit() {
    perform(sel!(pressQuit:), None)
}

/// Hides the app as Cmd-H does (the test hook's `hide=`), from the main thread's run loop; any thread.
pub fn hide() {
    perform(sel!(hideApp:), None)
}

/// Minimises the windows on screen as their yellow buttons do, with `away` then makes the app inactive, another app
/// in front as after a click on its window (the test hook's `minfile=`), from the main thread's run loop; any thread.
pub fn minimise(away: bool) {
    let s = away.then(|| objc2_foundation::NSString::from_str("away"));
    let o: Option<&AnyObject> = s.as_deref().map(AsRef::as_ref);
    perform(sel!(minimiseApp:), o)
}

/// Restores the minimised windows and activates the app as a click on the window's Dock tile does (the test hook's
/// `minfile=` with `restore`), from the main thread's run loop; any thread.
pub fn restore() {
    perform(sel!(restoreApp:), None)
}

/// The handler's class method `s` (taking nil) on this thread's run loop `secs` seconds from now (the main thread's:
/// the hooks' steps).
fn later(s: objc2::runtime::Sel, secs: f64) {
    let none: Option<&AnyObject> = None;
    // SAFETY: NSObject's delayed perform: a selector of the class's that takes an object (nil), the delay in seconds
    unsafe {
        let _: () =
            msg_send![Handler::class(), performSelector: s, withObject: none, afterDelay: secs];
    }
}

/// The handler's class method `s` (taking `o`, else nil) on the main thread's run loop, not waited for.
fn perform(s: objc2::runtime::Sel, o: Option<&AnyObject>) {
    // SAFETY: NSObject's perform on the main thread: a selector of the class's that takes an object (or nil), which
    // the perform retains until it ran; a BOOL
    unsafe {
        let _: () = msg_send![Handler::class(), performSelectorOnMainThread: s, withObject: o,
            waitUntilDone: Bool::NO];
    }
}

/// Watches for the open-documents and quit requests; main thread, before eframe runs.
pub fn watch() {
    let Some(mtm) = MainThreadMarker::new() else {
        return;
    };
    // SAFETY: NSObject's init
    let h: Retained<Handler> = unsafe { msg_send![Handler::alloc(mtm), init] };
    // SAFETY: `launching:` is the handler's, taking the notification; the name is AppKit's constant
    unsafe {
        NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
            &h,
            sel!(launching:),
            Some(NSApplicationWillFinishLaunchingNotification),
            None,
        )
    };
    // neither the center nor the event manager keeps it
    std::mem::forget(h);
}

/// The UI's context, woken when a request comes.
pub fn wake(ctx: &egui::Context) {
    q().1 = Some(ctx.clone());
}

/// The files asked for since the last call.
pub fn take() -> Vec<PathBuf> {
    std::mem::take(&mut q().0)
}

/// The event's direct object: a list of file URLs, or one.
fn files(ev: &NSAppleEventDescriptor) -> Vec<PathBuf> {
    // SAFETY: paramDescriptorForKeyword: takes an AEKeyword, returns a descriptor or nil
    let d: Option<Retained<NSAppleEventDescriptor>> =
        unsafe { msg_send![ev, paramDescriptorForKeyword: code(b"----")] };
    let Some(d) = d else { return vec![] };
    let v = match d.numberOfItems() {
        // not a list
        0 => vec![d],
        n => (1..=n).filter_map(|i| d.descriptorAtIndex(i)).collect(),
    };
    // the URL's path as sent (its file system representation decomposes "ä"; the Library and the editor canonicalise
    // either way, which gives the name as stored)
    v.iter()
        .filter_map(|d| Some(PathBuf::from(d.fileURLValue()?.path()?.to_string())))
        .collect()
}

fn push(v: Vec<PathBuf>) {
    if v.is_empty() {
        return;
    }
    let ctx = {
        let mut g = q();
        g.0.extend(v);
        g.1.clone()
    };
    if let Some(c) = ctx {
        // a minimised window runs no UI to take them: back, as a document app shows what it opens
        c.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        c.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use objc2_foundation::NSURL;
    use std::path::Path;

    /// An `odoc` event with that direct object.
    fn odoc(d: &NSAppleEventDescriptor) -> Retained<NSAppleEventDescriptor> {
        let none: Option<&NSAppleEventDescriptor> = None;
        // SAFETY: the class method and setter with their argument types (AEEventClass, AEEventID, the target,
        // AEReturnID, AETransactionID; the descriptor and its AEKeyword)
        unsafe {
            let e: Retained<NSAppleEventDescriptor> = msg_send![
                NSAppleEventDescriptor::class(),
                appleEventWithEventClass: code(b"aevt"), eventID: code(b"odoc"),
                targetDescriptor: none, returnID: -1i16, transactionID: 0i32
            ];
            let _: () = msg_send![&e, setParamDescriptor: d, forKeyword: code(b"----")];
            e
        }
    }

    fn url(p: &str) -> Retained<NSAppleEventDescriptor> {
        NSAppleEventDescriptor::descriptorWithFileURL(&NSURL::from_file_path(p).unwrap())
    }

    /// A list of files (LaunchServices), one file (AppleScript's `open`), nothing that is a file; queued until taken.
    #[test]
    fn odoc_files() {
        let l = NSAppleEventDescriptor::listDescriptor();
        for p in ["/v/VID_1_00_001.insv", "/v/ä b.mp4"] {
            l.insertDescriptor_atIndex(&url(p), 0);
        }
        let two = files(&odoc(&l));
        assert_eq!(
            two,
            [Path::new("/v/VID_1_00_001.insv"), Path::new("/v/ä b.mp4")]
        );
        assert_eq!(
            files(&odoc(&url("/v/IMG.insp"))),
            [Path::new("/v/IMG.insp")]
        );
        assert!(files(&odoc(&NSAppleEventDescriptor::nullDescriptor())).is_empty());
        push(two.clone());
        assert_eq!(take(), two);
        assert!(take().is_empty());
    }

    /// A kAEQuitApplication event, its reason `why` (a type code, or with `en` an enumerated one) as a parameter or
    /// (`attr`) an attribute.
    fn quit(why: Option<&[u8; 4]>, en: bool, attr: bool) -> Retained<NSAppleEventDescriptor> {
        let none: Option<&NSAppleEventDescriptor> = None;
        // SAFETY: as `odoc`'s; the setters take a descriptor and an AEKeyword
        unsafe {
            let e: Retained<NSAppleEventDescriptor> = msg_send![
                NSAppleEventDescriptor::class(),
                appleEventWithEventClass: code(b"aevt"), eventID: code(b"quit"),
                targetDescriptor: none, returnID: -1i16, transactionID: 0i32
            ];
            if let Some(w) = why {
                let d = match en {
                    true => NSAppleEventDescriptor::descriptorWithEnumCode(code(w)),
                    false => NSAppleEventDescriptor::descriptorWithTypeCode(code(w)),
                };
                match attr {
                    true => {
                        let _: () = msg_send![&e, setAttributeDescriptor: &*d, forKeyword: WHY];
                    }
                    false => {
                        let _: () = msg_send![&e, setParamDescriptor: &*d, forKeyword: WHY];
                    }
                }
            }
            e
        }
    }

    /// The reroute's decision: a plain quit (no reason, the Dock's or a script's) and one of another reason become the
    /// window's close, which may ask; one whose reason says the session ends (log out, restart, shut down, quit all;
    /// a type or an enumerated code, a parameter or an attribute) goes on to AppKit's quit without asking.
    #[test]
    fn quit_reasons() {
        assert_eq!(reason(&quit(None, false, false)), None);
        assert!(
            !ends(reason(&quit(None, false, false))),
            "a plain quit asks"
        );
        for c in ENDS {
            for (en, attr) in [(false, false), (true, false), (false, true)] {
                let r = reason(&quit(Some(c), en, attr));
                assert_eq!(r, Some(code(c)), "{c:?} en {en} attr {attr}");
                assert!(ends(r), "{c:?}");
            }
        }
        for c in [b"quit", b"slep", b"xxxx"] {
            assert!(!ends(reason(&quit(Some(c), false, false))), "{c:?} asks");
        }
        assert!(!ends(None) && ends(Some(code(b"rlgo"))));
    }

    /// A plain Quit's read of agents' work through a lock that a host's task poisoned (it panicked holding it): the
    /// panic is caught, counted as work unfinished, not unwound into the handler's caller; a read that works is taken.
    #[test]
    fn poisoned_read() {
        let m = std::sync::Arc::new(Mutex::new(false));
        let m2 = m.clone();
        let j = std::thread::spawn(move || {
            let _g = m2.lock().unwrap();
            panic!("a host's task, holding its lock")
        });
        assert!(j.join().is_err() && m.is_poisoned());
        assert!(caught(|| *m.lock().unwrap()), "counted as unfinished");
        assert!(caught(|| true) && !caught(|| false));
    }
}
