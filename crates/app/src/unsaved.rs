//! The unsaved project's question: Save, Don't Save or Cancel, before the editor's New and Open… (its Project popup)
//! and before every close of the window (its close button, Alt-F4, macOS's plain Quit) while the project has changes
//! neither saved nor dropped, the window's own question, drawn by `App::ui` over whatever place shows, in the quit
//! question's look (`quit.rs`). Save saves the project and switches to the Edit place, where a failed save's error
//! shows and cancels (an untitled one through Save As, going on once that saved, cancelled with its dialog); Don't Save
//! goes on (a close's marks the changes dropped, `Editor::dropped`, until a new project replaces them or the close is
//! cancelled); Cancel (Escape, a click outside) leaves the project and the window as they are. A close then goes on to
//! the quit question while work runs ([`first`], `quit::would_ask`), whose own close asks this one first about changes
//! made under it ([`pending`], `App::quit_close`). A close while it is up for New or Open… takes it over ([`ask`]).
//! Open…'s pick asks it too while the project got changes since its dialog opened (Linux and Windows leave the window
//! usable under the dialog: `Editor::pick`), the pick held and loaded once it goes on. Not asked: the session's end
//! (macOS's logout, restart or shutdown, `finder.rs`: the changes are lost) and the lost GPU alert's restart, which
//! shows only at a start, over a new project. The test hook presses its buttons by name (`press.rs`: `unsaved-save`,
//! `unsaved-dont`, `unsaved-cancel`).

use crate::{editor::Editor, l10n::t, press, quit, theme::*};
use eframe::egui::{self, Label, RichText};

/// What the question goes on to after Save or Don't Save: the close asked for, or the editor's New or Open….
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Close,
    New,
    Open,
}

impl Route {
    /// As the test hook says it (`x5desk: unsaved: asked close|new|open`).
    pub fn name(self) -> &'static str {
        match self {
            Route::Close => "close",
            Route::New => "new",
            Route::Open => "open",
        }
    }
}

/// An answer: the question's buttons (Escape and a click outside it: Cancel).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Save,
    Dont,
    Cancel,
}

impl Answer {
    /// As the test hook says it (`x5desk: unsaved: answered save|dont|cancel`); its press names are
    /// `unsaved-<name>`.
    pub fn name(self) -> &'static str {
        match self {
            Answer::Save => "save",
            Answer::Dont => "dont",
            Answer::Cancel => "cancel",
        }
    }
}

/// The question while it is up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ask {
    pub route: Route,
    /// it showed (said under the hook), since it was asked or taken over by a close
    pub shown: bool,
    /// Save's Save As is up: the question hidden, waiting for its pick ([`saved`])
    pub saving: bool,
}

impl Ask {
    pub fn new(route: Route) -> Ask {
        Ask {
            route,
            shown: false,
            saving: false,
        }
    }

    /// A close while it is up: the close takes over New's or Open…'s route (said again under the hook when it next
    /// shows); a Save As it waits for goes on to the close once saved.
    pub fn close(&mut self) {
        if self.route != Route::Close {
            (self.route, self.shown) = (Route::Close, false)
        }
    }
}

/// The question asked for `route` while `cur` is up (`App::ask_unsaved`): a close takes it over ([`Ask::close`]), New
/// and Open… leave it as it is (the Project popup offers neither while it is up).
pub fn ask(cur: Option<Ask>, route: Route) -> Ask {
    match cur {
        Some(mut q) => {
            if route == Route::Close {
                q.close()
            }
            q
        }
        None => Ask::new(route),
    }
}

/// The question a close held up asks (`App::logic`'s trigger, by `quit::would_ask`): this one while the project has
/// changes neither saved nor dropped (`unsaved`), else the quit question; none: the close goes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum First {
    Unsaved,
    Quit,
}

/// Editor `ed`'s project has changes neither saved nor dropped: a close asks about them first, read fresh where a
/// project could be dropped (`App::logic`'s trigger at a close, the quit question's own close, `App::quit_close`).
pub fn pending(ed: &Editor) -> bool {
    ed.modified() && !ed.dropped
}

/// [`First`] for a close with work `w` running.
pub fn first(w: &quit::Work, unsaved: bool) -> Option<First> {
    let q = if unsaved { First::Unsaved } else { First::Quit };
    quit::would_ask(w, unsaved).then_some(q)
}

/// What the window does after an answer or Save As's pick ([`answer`], [`saved`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Then {
    /// the question still up (its Save As picking), else gone
    pub ask: Option<Ask>,
    /// the Edit place shown: Save's error shows there, Save As's dialog opens over it, Open…'s held pick loads there
    pub edit: bool,
    /// a dialog of the editor's to open: Save As (the question waits for its pick), Open Project… (going on to it)
    pub save_as: bool,
    pub open: bool,
    /// the close asked again: the quit question follows while work runs
    pub close: bool,
}

/// Answer `a` to question `q` about editor `ed`'s project: Save saves to its file (an error, in `ed.err`, cancels), an
/// untitled one through Save As; Don't Save goes on, a close's marking the changes dropped first; Cancel ends it.
pub fn answer(ed: &mut Editor, q: Ask, a: Answer) -> Then {
    let edit = Then {
        edit: true,
        ..Default::default()
    };
    match a {
        Answer::Cancel => {
            cancel(ed, q.route);
            Then::default()
        }
        Answer::Dont => {
            if q.route == Route::Close {
                ed.dropped = true
            }
            go(ed, q.route)
        }
        Answer::Save => match ed.path.clone().map(|p| ed.save(&p)) {
            None => Then {
                ask: Some(Ask { saving: true, ..q }),
                save_as: true,
                ..edit
            },
            Some(Ok(())) => Then {
                edit: true,
                ..go(ed, q.route)
            },
            Some(Err(e)) => {
                ed.err = Some(e);
                cancel(ed, q.route);
                edit
            }
        },
    }
}

/// Save As's pick for question `q` (`ok`: it saved; else its dialog was cancelled, or its save failed with `ed.err`
/// set): on as after Save, else cancelled.
pub fn saved(ed: &mut Editor, q: Ask, ok: bool) -> Then {
    match ok {
        true => go(ed, q.route),
        false => {
            cancel(ed, q.route);
            Then::default()
        }
    }
}

/// On to `route`: the close asked again, New's new project, Open Project…'s dialog, or the pick it held for this
/// question loaded (`Editor::opening`; a failed load's error in `ed.err`).
fn go(ed: &mut Editor, route: Route) -> Then {
    let mut t = Then::default();
    match route {
        Route::Close => t.close = true,
        Route::New => ed.blank(),
        Route::Open => match ed.opening.take() {
            Some(p) => {
                if let Err(e) = ed.load(&p) {
                    ed.err = Some(e)
                }
                t.edit = true
            }
            None => t.open = true,
        },
    }
    t
}

/// A cancelled question keeps the project: an Open… pick held for it is dropped; a cancelled close's changes (this
/// question's, its Save As's, the quit question's after Don't Save) are no longer dropped, so the next close asks
/// again.
pub fn cancel(ed: &mut Editor, route: Route) {
    ed.opening = None;
    if route == Route::Close {
        ed.dropped = false
    }
}

/// Draws the question over the window about project `name`; the answer pressed (Escape or a click outside: Cancel).
pub fn show(ctx: &egui::Context, name: &str) -> Option<Answer> {
    let mut a = None;
    let width = (ctx.content_rect().width() - 48.0).clamp(280.0, 480.0);
    let m = egui::Modal::new(egui::Id::unique("unsaved question"))
        .backdrop_color(quit::BACKDROP)
        .frame(quit::frame())
        .show(ctx, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 6.0;
            let h = RichText::new(tr!("Save the changes to {name}?", name))
                .font(semibold(16.0))
                .color(TEXT);
            ui.add(Label::new(h).wrap());
            let s = t("Your changes are lost if you don't save them.");
            ui.add(Label::new(RichText::new(s).size(13.0).color(SECOND)).wrap());
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                // a button clicked, or pressed by the test hook by its name (`press=`)
                let mut hit = |s, main, bad, name| {
                    btn(ui, None, s, main, bad, None, true).clicked() || press::hit(name)
                };
                if hit("Save", true, false, "unsaved-save") {
                    a = Some(Answer::Save)
                }
                if hit("Don't Save", false, true, "unsaved-dont") {
                    a = Some(Answer::Dont)
                }
                if hit("Cancel", false, false, "unsaved-cancel") {
                    a = Some(Answer::Cancel)
                }
            });
        });
    if m.should_close() && a.is_none() {
        a = Some(Answer::Cancel)
    }
    a
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{clip::tests::Tmp, editor::Editor, player};
    use mcp::host::Unfinished;
    use std::{path::PathBuf, sync::Arc};

    /// An editor on the GPU, its project new and saved as it is.
    fn editor() -> Editor {
        let g = Arc::new(video::Gpu::new().unwrap());
        let cx = stitch::Ctx::new(&g.device, &g.queue);
        let mut e = Editor::new(
            &g,
            &cx,
            &egui::Context::default(),
            player::still(&g, &cx),
            None,
        );
        e.blank();
        assert!(!e.modified() && !e.dropped);
        e
    }

    /// An edit of the project (its denoise), which leaves it with changes not saved.
    fn edit(e: &mut Editor) {
        e.x.denoise = Some(e.x.denoise.map_or(0.5, |d| d / 2.0));
        assert!(e.modified());
    }

    /// A close's outcome: the window closes, or a question shows (the quit question while work runs).
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Out {
        Closes,
        Kept,
        Quit,
    }

    /// A close as `App::logic` takes it: the question it asks first (this one answered `a`), then the close again
    /// for an answer that goes on (as `App::ui` does for [`Then::close`]).
    fn close(e: &mut Editor, w: &quit::Work, a: Answer) -> Out {
        let mut n = 0;
        loop {
            n += 1;
            assert!(n < 4, "a close goes on at most once");
            match first(w, pending(e)) {
                None => return Out::Closes,
                Some(First::Quit) => return Out::Quit,
                Some(First::Unsaved) => {
                    let t = answer(e, Ask::new(Route::Close), a);
                    assert!(t.ask.is_none() && !t.save_as && !t.open, "{t:?}");
                    if !t.close {
                        return Out::Kept;
                    }
                }
            }
        }
    }

    /// A close for each of: changes not saved, agents' work running, a live output, and each answer (Save to the
    /// project's file): with unsaved changes the question asks first, Cancel keeps the window, Save and Don't Save go
    /// on to the quit question while work or a live output runs, else the window closes; without, the quit question or
    /// the close as before. Save leaves the project saved, Don't Save its changes dropped. A failed save keeps the
    /// window, its error shown on the Edit place, and the changes kept.
    #[test]
    fn decisions() {
        let mut e = editor();
        let d = Tmp::new("unsaved-decisions");
        let p = d.0.join("p.x5edit");
        e.save(&p).unwrap();
        let render = || Unfinished {
            renders: vec![("h-1".into(), "export", 0.5, "clip.mp4".into())],
            ..Default::default()
        };
        for modified in [false, true] {
            for agents in [false, true] {
                for live in [false, true] {
                    for a in [Answer::Save, Answer::Dont, Answer::Cancel] {
                        e.save(&p).unwrap();
                        e.dropped = false;
                        if modified {
                            edit(&mut e)
                        }
                        let w = quit::Work {
                            agents: if agents { render() } else { Default::default() },
                            live,
                            ..Default::default()
                        };
                        let want = match (modified && a == Answer::Cancel, agents || live) {
                            (true, _) => Out::Kept,
                            (_, true) => Out::Quit,
                            _ => Out::Closes,
                        };
                        let how =
                            format!("modified {modified}, agents {agents}, live {live}, {a:?}");
                        assert_eq!(close(&mut e, &w, a), want, "{how}");
                        let (saved, dropped) = match (modified, a) {
                            (false, _) => (true, false),
                            (true, Answer::Save) => (true, false),
                            (true, Answer::Dont) => (false, true),
                            (true, Answer::Cancel) => (false, false),
                        };
                        assert_eq!((!e.modified(), e.dropped), (saved, dropped), "{how}");
                    }
                }
            }
        }
        // a failed save: the window kept, the error shown on the Edit place, the changes kept and not dropped
        edit(&mut e);
        e.path = Some(PathBuf::from("/nowhere/x5desk/p.x5edit"));
        let t = answer(&mut e, Ask::new(Route::Close), Answer::Save);
        assert_eq!(
            t,
            Then {
                edit: true,
                ..Default::default()
            }
        );
        assert!(e.err.is_some() && e.modified() && !e.dropped, "{:?}", e.err);
        assert_eq!(
            close(&mut e, &quit::Work::default(), Answer::Cancel),
            Out::Kept
        );
    }

    /// What the quit question's own close (Quit now, Quit when done's wait over) reads, [`pending`], for a project
    /// saved when it was asked: changes made under it (a finished run's keys, an editor dialog's pick) are pending;
    /// after this question's Don't Save a close asks the quit question while work runs, nothing pending; its Cancel
    /// makes them pending again. (That the close reads it, and that a close meanwhile raises no second question: window
    /// case `unsaved`'s `unsaved-q` and `unsaved-w`.)
    #[test]
    fn under_quit() {
        let mut e = editor();
        let d = Tmp::new("unsaved-under-quit");
        e.save(&d.0.join("p.x5edit")).unwrap();
        let busy = quit::Work {
            exports: 1,
            ..Default::default()
        };
        assert_eq!(first(&busy, pending(&e)), Some(First::Quit));
        assert!(!pending(&e), "the quit question's close goes through");
        edit(&mut e);
        assert!(pending(&e), "an edit under the quit question: asked first");
        assert!(answer(&mut e, Ask::new(Route::Close), Answer::Dont).close);
        assert_eq!(first(&busy, pending(&e)), Some(First::Quit));
        assert!(
            !pending(&e),
            "dropped: the quit question's close goes through"
        );
        cancel(&mut e, Route::Close);
        assert!(pending(&e), "the quit question's Cancel keeps them");
    }

    /// Save on an untitled project: Save As on the Edit place, the question kept, hidden, until its pick; saved, on
    /// to the route (the close again, New's project, Open…'s dialog); its dialog cancelled or its save failed: the
    /// question gone, a close's changes not dropped.
    #[test]
    fn save_as() {
        let mut e = editor();
        let d = Tmp::new("unsaved-save-as");
        for route in [Route::Close, Route::New, Route::Open] {
            for ok in [true, false] {
                e.blank();
                edit(&mut e);
                let t = answer(&mut e, Ask::new(route), Answer::Save);
                let q = Ask {
                    saving: true,
                    ..Ask::new(route)
                };
                let want = Then {
                    ask: Some(q),
                    edit: true,
                    save_as: true,
                    ..Default::default()
                };
                assert_eq!(t, want, "{route:?}");
                if ok {
                    e.save(&d.0.join("p.x5edit")).unwrap();
                }
                let t = saved(&mut e, q, ok);
                let want = Then {
                    close: ok && route == Route::Close,
                    open: ok && route == Route::Open,
                    ..Default::default()
                };
                assert_eq!(t, want, "{route:?} {ok}");
                // New's project replaced the saved one
                assert_eq!(
                    e.path.is_none(),
                    !ok || route == Route::New,
                    "{route:?} {ok}"
                );
                assert!(!e.dropped && e.modified() == !ok, "{route:?} {ok}");
            }
        }
    }

    /// `Editor::dropped`'s scope: only a close's Don't Save sets it, never Open…'s (its dialog then cancelled, nothing
    /// loaded: the changes still there, a close asks) nor New's (its new project, then an edit: a close asks); a new
    /// project clears it (a close's Don't Save, then a load, then an edit: a close asks); so does a cancelled close
    /// (the quit question's Cancel after Don't Save: the next close asks again).
    #[test]
    fn dropped() {
        let mut e = editor();
        let w = quit::Work::default();
        // Open…, Don't Save, its dialog cancelled (no load), then a close
        edit(&mut e);
        let t = answer(&mut e, Ask::new(Route::Open), Answer::Dont);
        let open = Then {
            open: true,
            ..Default::default()
        };
        assert_eq!(t, open);
        assert!(
            !e.dropped && e.modified(),
            "Open…'s Don't Save drops nothing"
        );
        assert_eq!(first(&w, pending(&e)), Some(First::Unsaved));
        // New, Don't Save, an edit, then a close
        let t = answer(&mut e, Ask::new(Route::New), Answer::Dont);
        assert_eq!(t, Then::default());
        assert!(!e.modified() && !e.dropped, "New's new project");
        edit(&mut e);
        assert_eq!(first(&w, pending(&e)), Some(First::Unsaved));
        // a close's Don't Save, then a load, then an edit
        assert!(answer(&mut e, Ask::new(Route::Close), Answer::Dont).close);
        assert!(e.dropped && first(&w, pending(&e)).is_none());
        let d = Tmp::new("unsaved-dropped");
        let p = d.0.join("p.x5edit");
        std::fs::write(&p, crate::editor::doc::save(&e.pj, &e.x)).unwrap();
        e.load(&p).unwrap();
        assert!(!e.dropped, "a load's project");
        edit(&mut e);
        assert_eq!(first(&w, pending(&e)), Some(First::Unsaved));
        // Don't Save, the quit question (the user's export), its Cancel: the next close asks again
        let busy = quit::Work {
            exports: 1,
            ..Default::default()
        };
        assert!(answer(&mut e, Ask::new(Route::Close), Answer::Dont).close);
        assert_eq!(first(&busy, pending(&e)), Some(First::Quit));
        cancel(&mut e, Route::Close);
        assert_eq!(first(&w, pending(&e)), Some(First::Unsaved));
        // the question's own Cancel on a close
        e.dropped = true;
        assert_eq!(
            answer(&mut e, Ask::new(Route::Close), Answer::Cancel),
            Then::default()
        );
        assert!(!e.dropped);
    }

    /// A close while the question is up for New or Open… (`App::ask_unsaved`, by [`ask`]): the close takes it over,
    /// Don't Save then marks the changes dropped and closes (no new project); while its Save As picks, the pick goes
    /// on to the close. A close's question stays as it is, and so does any for New or Open…; none up: a new one.
    #[test]
    fn close_over_new() {
        let mut e = editor();
        let d = Tmp::new("unsaved-close-over-new");
        edit(&mut e);
        for r in [Route::Close, Route::New, Route::Open] {
            assert_eq!(ask(None, r), Ask::new(r));
        }
        for r in [Route::New, Route::Open] {
            let q = Ask {
                shown: true,
                ..Ask::new(r)
            };
            let c = ask(Some(q), Route::Close);
            assert_eq!(c, Ask::new(Route::Close), "said again once it shows");
            for s in [Route::New, Route::Open] {
                assert_eq!(ask(Some(q), s), q, "{r:?} then {s:?}");
                assert_eq!(ask(Some(c), s), c, "{r:?}, a close, then {s:?}");
            }
        }
        let q = ask(Some(Ask::new(Route::New)), Route::Close);
        let t = answer(&mut e, q, Answer::Dont);
        assert_eq!(
            t,
            Then {
                close: true,
                ..Default::default()
            }
        );
        assert!(e.dropped && e.modified(), "dropped, not replaced");
        e.dropped = false;
        let q = Ask {
            saving: true,
            ..Ask::new(Route::New)
        };
        let q = ask(Some(q), Route::Close);
        assert!(q.saving && q.route == Route::Close);
        e.save(&d.0.join("p.x5edit")).unwrap();
        assert!(saved(&mut e, q, true).close && !e.modified());
        let q = Ask {
            shown: true,
            ..Ask::new(Route::Close)
        };
        assert_eq!(
            ask(Some(q), Route::Close),
            q,
            "a close's question as it was"
        );
    }

    /// The question's buttons answer as they say, Escape and a click outside it as Cancel, by AccessKit's nodes;
    /// nothing answers in a pass nobody pressed anything.
    #[test]
    fn buttons() {
        let _q = (crate::press::TESTS.lock()).unwrap_or_else(std::sync::PoisonError::into_inner);
        let win = egui::vec2(1000.0, 700.0);
        let label = |a: Answer| match a {
            Answer::Save => "Save",
            Answer::Dont => "Don't Save",
            Answer::Cancel => "Cancel",
        };
        let all = [Answer::Save, Answer::Dont, Answer::Cancel];
        let mut ways: Vec<(&str, Option<Answer>)> =
            all.iter().map(|a| ("button", Some(*a))).collect();
        ways.extend([("Escape", None), ("outside", None)]);
        for (how, b) in ways {
            let ctx = egui::Context::default();
            crate::theme::apply(&ctx);
            ctx.enable_accesskit();
            let mut now = 0.0;
            // a pass at 10 a second: what it answered, its buttons' centres by label
            let mut pass = |ev: Vec<egui::Event>| {
                now += 0.1;
                let raw = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, win)),
                    time: Some(now),
                    events: ev,
                    ..Default::default()
                };
                let mut a = None;
                let mut o = ctx.run_ui(raw, |ui| a = show(ui.ctx(), "Untitled"));
                o.textures_delta.clear();
                let u = o.platform_output.accesskit_update.expect("AccessKit is on");
                let btns: Vec<(String, egui::Pos2)> = (u.nodes.iter())
                    .filter(|(_, x)| x.role() == egui::Role::Button)
                    .filter_map(|(_, x)| {
                        let b = x.bounds()?;
                        let m =
                            egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
                        Some((x.label()?.to_string(), m))
                    })
                    .collect();
                (a, btns)
            };
            let mut last = (None, vec![]);
            for _ in 0..20 {
                last = pass(vec![]);
                assert_eq!(last.0, None, "nobody pressed anything");
            }
            let at = |a: Answer| last.1.iter().find(|(l, _)| l == label(a)).map(|x| x.1);
            assert!(all.iter().all(|a| at(*a).is_some()), "{:?}", last.1);
            let click = |m| {
                let b = |pressed| egui::Event::PointerButton {
                    pos: m,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                };
                [egui::Event::PointerMoved(m), b(true), b(false)]
            };
            let evs: Vec<egui::Event> = match (how, b) {
                ("button", Some(b)) => click(at(b).unwrap()).into(),
                ("Escape", _) => vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                }],
                _ => click(egui::pos2(8.0, 8.0)).into(),
            };
            // each event in a pass of its own, as a hand gives them
            let got: Vec<Answer> = evs.into_iter().filter_map(|e| pass(vec![e]).0).collect();
            assert_eq!(got, [b.unwrap_or(Answer::Cancel)], "{how} {b:?}");
        }
    }

    /// The test hook's presses of its buttons by name answer as the buttons do, in the pass that offers the name.
    #[test]
    fn pressed() {
        let _q = (crate::press::TESTS.lock()).unwrap_or_else(std::sync::PoisonError::into_inner);
        for a in [Answer::Save, Answer::Dont, Answer::Cancel] {
            let ctx = egui::Context::default();
            crate::theme::apply(&ctx);
            let pass = |ctx: &egui::Context| {
                let raw = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1000.0, 700.0),
                    )),
                    ..Default::default()
                };
                let mut got = None;
                let mut o = ctx.run_ui(raw, |ui| {
                    crate::press::begin(ui.ctx());
                    got = got.or(show(ui.ctx(), "p"));
                    crate::press::end();
                });
                o.textures_delta.clear();
                got
            };
            for _ in 0..3 {
                assert_eq!(pass(&ctx), None, "nobody pressed anything");
            }
            crate::press::push(&ctx, [format!("unsaved-{}", a.name())]);
            assert_eq!(pass(&ctx), Some(a), "{a:?}");
            assert_eq!(pass(&ctx), None, "{a:?} taken once");
        }
    }
}
