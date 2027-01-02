//! The test hook's `press=<file>`: buttons of the window's agents' parts pressed by name, as a click on them would
//! (Activity's Agents header, its Stop confirmation, Settings' AI agents line, the Camera place's Connect, Disconnect
//! and its question, its settings' Sync time…, `sync-time`, the Library's Back to the camera; the rail's places,
//! `rail-<name>`; the quit question's answers, `quit-<answer>`; the Edit place's Project popup, `project`, its New,
//! `project-new`, and its Open…, `project-open`; the unsaved project's question's answers, `unsaved-<answer>`; the
//! Library's search field, `search`, which gets the focus; the menus' popup, `logo`, `menu-<menu id>`, `menu-<item
//! id>`, which the hook's `menu=` queues too, `menu/popup.rs`). A thread queues the names; each UI pass takes the next
//! one ([`begin`]), a button drawn in that pass takes it if it is its name ([`hit`]: `x5desk: press: <name>` on
//! stderr), and one no button took is said and dropped at the pass's end ([`end`]: `x5desk: press: <name>: not shown`).
//! With nothing queued (every run without the hook) [`hit`] is a lock and a compare.

use eframe::egui;
use std::{collections::VecDeque, sync::Mutex};

/// The names queued, and the one this pass offers.
static Q: Mutex<(VecDeque<String>, Option<String>)> = Mutex::new((VecDeque::new(), None));

/// Held by the unit tests that queue names: the queue is the process's, one such test at a time.
#[cfg(test)]
pub static TESTS: Mutex<()> = Mutex::new(());

/// Queues `names`, in order, and wakes the window.
pub fn push(ctx: &egui::Context, names: impl IntoIterator<Item = String>) {
    Q.lock().unwrap().0.extend(names);
    ctx.request_repaint()
}

/// A UI pass begins: it offers the next name queued, if it offers none; another pass follows while more wait.
pub fn begin(ctx: &egui::Context) {
    let mut q = Q.lock().unwrap();
    if q.1.is_none() {
        q.1 = q.0.pop_front()
    }
    if q.1.is_some() || !q.0.is_empty() {
        ctx.request_repaint()
    }
}

/// Whether this pass offers `name`: the button drawn takes it, said on stderr.
pub fn hit(name: &str) -> bool {
    let mut q = Q.lock().unwrap();
    if q.1.as_deref() != Some(name) {
        return false;
    }
    q.1 = None;
    eprintln!("x5desk: press: {name}");
    true
}

/// The pass ends: a name no button took is said and dropped.
pub fn end() {
    if let Some(n) = Q.lock().unwrap().1.take() {
        eprintln!("x5desk: press: {n}: not shown")
    }
}

#[cfg(test)]
mod tests {
    /// One name a pass, taken by its button only, in order; one nobody took dropped at the pass's end. (Names of its
    /// own: the queue is the process's, and other tests draw the real buttons.)
    #[test]
    fn passes() {
        let _q = super::TESTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let ctx = super::egui::Context::default();
        super::push(&ctx, ["t-take", "t-stop", "t-yes"].map(String::from));
        super::begin(&ctx);
        assert!(!super::hit("t-stop") && super::hit("t-take") && !super::hit("t-take"));
        super::end();
        super::begin(&ctx);
        super::end();
        super::begin(&ctx);
        assert!(super::hit("t-yes"));
        super::end();
        super::begin(&ctx);
        assert!(!super::hit("t-yes"));
        super::end();
    }
}
