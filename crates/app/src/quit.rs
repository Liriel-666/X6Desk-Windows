//! The quit question. A close of the window (its close button, Alt-F4, macOS's plain Quit, which `finder.rs` turns into
//! one) while work would end with it is held up first (`App::logic` sends `CancelClose`) and asked about here, drawn by
//! `App::ui`; a project with unsaved changes is asked about first (`unsaved.rs`), and this question follows while work
//! runs ([`would_ask`]). What it lists ([`Work`]): agents' renders and a recording an agent started through the
//! window's host (unix, while the window hosts: `mcp::window::Hosting::unfinished`), the user's own exports and a
//! running live output (Go live on: its outputs stop); agents' downloads only as a note, as the next host resumes them.
//! Quit when done refuses agents' new calls (saying the window quits: `Hosting::quitting`) and closes the window once
//! the renders and exports ended and an agent's recording stopped, runs without a timer or its timer ran out [`GRACE`]
//! ago (the close's end stops that one); an agent's export held back by the window's RTMP stream, which ends only with
//! the window, is not waited for (the close's end sweeps it), nor are the live outputs, which never end by themselves:
//! with only those running the question offers Quit now and Cancel alone ([`Work::waits`]); Quit now closes at once
//! (the window's end sweeps agents' renders and stops their recording, the exports are cancelled as at any close, the
//! outputs stop); Cancel leaves everything as it was. Closes that must go through skip it (`main::MAY_CLOSE`: the test
//! hooks', the lost GPU alert's restart, its own answers).

use crate::{activity::mmss, l10n::t, press, theme::*};
use eframe::egui::{self, Label, Margin, RichText};
use std::time::{Duration, Instant};

/// How long Quit when done waits once a timed recording's timer ran out (its own stop, then one try again 5 s later:
/// a stop failing that long, the link lost, is the close's end's to try last).
pub const GRACE: Duration = Duration::from_secs(10);

/// What a close would end now.
#[derive(Clone, Debug, Default)]
pub struct Work {
    /// agents' work through the window's host (none while another process hosts, and on Windows)
    pub agents: mcp::host::Unfinished,
    /// the user's exports running or waiting (`export::Exp::busy`)
    pub exports: usize,
    /// the window's RTMP stream runs: agents' exports held back meanwhile (`agents.held`) start only once it ends,
    /// which is with the window (the question is modal)
    pub stream: bool,
    /// a live output runs (Go live on, `live::Live::is_live`): it stops with the window
    pub live: bool,
}

impl Work {
    /// Nothing to ask about: the close goes on.
    pub fn is_empty(&self) -> bool {
        !self.waits() && !self.live
    }

    /// Quit when done has something to wait for: agents' work or the user's exports (not the live outputs, which run
    /// until they are stopped: with only those the question offers Quit now and Cancel).
    pub fn waits(&self) -> bool {
        !self.agents.is_empty() || self.exports > 0
    }

    /// An agent's render `h` waits for the window's RTMP stream: it would start only after the window closed.
    fn stuck(&self, h: &str) -> bool {
        self.stream && self.agents.held.iter().any(|x| x == h)
    }

    /// Quit when done may close now: no render left but those the RTMP stream holds back and no export, and an agent's
    /// recording, if one runs, has no timer, or its timer ran out at `out` at least [`GRACE`] ago (the close's end
    /// stops it; a timed one stops by itself first).
    pub fn done(&self, out: Option<Instant>) -> bool {
        let a = &self.agents;
        let ran_out = out.is_some_and(|t| t.elapsed() >= GRACE);
        a.renders.iter().all(|r| self.stuck(&r.0))
            && self.exports == 0
            && (a.recording.as_ref()).is_none_or(|r| r.until.is_none_or(|u| u.is_zero() && ran_out))
    }

    /// An agent's recording runs on past its timer (its stop not through yet).
    pub fn ran_out(&self) -> bool {
        (self.agents.recording.as_ref()).is_some_and(|r| r.until.is_some_and(|u| u.is_zero()))
    }

    /// The question's lines: each agent's render with how much of it is made (an export held back: what it waits
    /// for), an agent's recording with how long it runs (and when its timer stops it), the user's exports, the live
    /// outputs; then the note on agents' downloads.
    pub fn lines(&self) -> Vec<String> {
        let a = &self.agents;
        let mut v: Vec<String> = (a.renders.iter())
            .map(|(h, kind, done, name)| {
                let pct = format!("{:.0}", done * 100.0);
                match *kind {
                    "still" => tr!("An agent's still {name}: {pct} %", name, pct),
                    _ if self.stuck(h) => tr!(
                        "An agent's export {name}: waits for your RTMP stream, which ends with x5desk",
                        name
                    ),
                    _ if a.held.contains(h) => {
                        tr!("An agent's export {name}: waits for your export", name)
                    }
                    _ => tr!("An agent's export {name}: {pct} %", name, pct),
                }
            })
            .collect();
        if let Some(r) = &a.recording {
            let at = mmss(r.since.as_secs_f64());
            v.push(match r.until {
                None => tr!("A recording an agent started: {at}", at),
                Some(u) => tr!(
                    "A recording an agent started: {at}, its timer stops it in {left}",
                    at,
                    left = mmss(u.as_secs_f64())
                ),
            });
        }
        if self.exports > 0 {
            let n = self.exports;
            v.push(trn!(
                n,
                "Your export: {n} running",
                "Your exports: {n} running or waiting",
                n
            ));
        }
        if self.live {
            v.push(t("Live outputs: they stop").into());
        }
        if a.downloads > 0 && !v.is_empty() {
            v.push(t("Downloads continue when an agent next uses x5desk").into());
        }
        v
    }
}

/// Whether a close asks first (`App::logic`'s quit trigger): work would end with it ([`Work::is_empty`]), or the
/// project has changes neither saved nor dropped (`unsaved`: `unsaved.rs`'s question, then this one while work runs).
/// macOS's Quit handlers go by [`pass_would_ask`], built on it.
pub fn would_ask(w: &Work, unsaved: bool) -> bool {
    !w.is_empty() || unsaved
}

/// [`would_ask`] by the window's pass's side alone (`exports`: the user's run or wait; `live`: a live output runs;
/// `unsaved`: changes neither saved nor dropped), never agents' work, which `finder::close` reads at the quit itself:
/// the word `App::logic` stores for macOS's plain Quit (`finder::ASKS`). That store is its only caller.
#[cfg(any(target_os = "macos", test))]
pub fn pass_would_ask(exports: bool, live: bool, unsaved: bool) -> bool {
    let w = Work {
        exports: usize::from(exports),
        live,
        ..Default::default()
    };
    would_ask(&w, unsaved)
}

/// An answer: the question's buttons, and the test hook's `quitq=`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    WhenDone,
    Now,
    Cancel,
}

impl Answer {
    /// `when-done`, `now`, `cancel` (the test hook's `quitq=`).
    pub fn parse(s: &str) -> Option<Answer> {
        let i = ["when-done", "now", "cancel"]
            .iter()
            .position(|x| *x == s)?;
        Some([Answer::WhenDone, Answer::Now, Answer::Cancel][i])
    }

    /// As [`Answer::parse`] takes it.
    pub fn name(self) -> &'static str {
        match self {
            Answer::WhenDone => "when-done",
            Answer::Now => "now",
            Answer::Cancel => "cancel",
        }
    }
}

/// The question while it shows.
#[derive(Debug, Default)]
pub struct Ask {
    /// Quit when done was pressed: the window waits (agents' new calls refused until it closes, or Cancel)
    pub when: bool,
    /// it showed once, or once since Quit when done (said on stderr under the test hook, answered by `quitq=`)
    pub shown: bool,
    /// it offers Quit when done: settled as it first shows ([`Ask::first`]), so its buttons stay put under the pointer
    /// while the work changes
    pub offer: bool,
    /// while Quit when done waits: when it saw an agent's timed recording run past its timer first ([`Work::done`])
    pub out: Option<Instant>,
}

impl Ask {
    /// Its first showing (the wait's is one of its own): true once, Quit when done's offer then settled by work `w`,
    /// something to wait for ([`Work::waits`]; the wait offers none). A question that showed for live outputs alone
    /// does not gain it when an agent's work begins; one whose work ended keeps it.
    pub fn first(&mut self, w: &Work) -> bool {
        let first = !self.shown;
        if first {
            (self.shown, self.offer) = (true, !self.when && w.waits());
        }
        first
    }
}

/// The questions' backdrop (this one's, and `confirm.rs`'s).
pub const BACKDROP: egui::Color32 = egui::Color32::from_rgba_unmultiplied_const(8, 9, 10, 199);

/// The questions' frame, the lost GPU alert's look.
pub fn frame() -> egui::Frame {
    egui::Frame::new()
        .fill(SURFACE)
        .stroke((1.0, LINE))
        .corner_radius(14)
        .inner_margin(Margin::same(22))
        .shadow(egui::Shadow {
            offset: [0, 24],
            blur: 64,
            spread: 0,
            color: egui::Color32::from_black_alpha(128),
        })
}

/// Draws question `q` over the window with work `w`'s lines; while Quit when done waits, its text; Quit when done
/// while it offers that ([`Ask::first`]: not while it waits, nor with only live outputs to end), Quit now and Cancel.
/// Drawn again each second while it shows, so an export's share and a recording's time stay current whatever else
/// repaints. The answer pressed (Escape or a click outside: Cancel).
pub fn show(ctx: &egui::Context, w: &Work, q: &Ask) -> Option<Answer> {
    ctx.request_repaint_after(Duration::from_secs(1));
    let waiting = q.when;
    let mut a = None;
    let width = (ctx.content_rect().width() - 48.0).clamp(280.0, 480.0);
    let m = egui::Modal::new(egui::Id::unique("quit question"))
        .backdrop_color(BACKDROP)
        .frame(frame())
        .show(ctx, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 6.0;
            let h = RichText::new(t("Quit x5desk?"))
                .font(semibold(16.0))
                .color(TEXT);
            ui.add(Label::new(h).wrap());
            let s = match waiting {
                true => {
                    t("x5desk quits once this ends; agents' new requests are refused meanwhile:")
                }
                false => t("This ends if x5desk quits now:"),
            };
            ui.add(Label::new(RichText::new(s).size(13.0).color(SECOND)).wrap());
            let lines = w.lines();
            if lines.is_empty() {
                ui.add(
                    Label::new(
                        RichText::new(t("Nothing is running anymore."))
                            .size(13.0)
                            .color(TEXT),
                    )
                    .wrap(),
                );
            }
            for l in lines {
                ui.add(Label::new(RichText::new(format!("· {l}")).size(13.0).color(TEXT)).wrap());
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                // a button clicked, or pressed by the test hook by its name (`press=`)
                let mut hit = |s, main, bad, name| {
                    btn(ui, None, s, main, bad, None, true).clicked() || press::hit(name)
                };
                if q.offer && hit("Quit when done", true, false, "quit-when-done") {
                    a = Some(Answer::WhenDone)
                }
                if hit("Quit now", false, true, "quit-now") {
                    a = Some(Answer::Now)
                }
                if hit("Cancel", false, false, "quit-cancel") {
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
    use mcp::host::{Recording, Unfinished};

    /// The lines name each agent's render with its share made, an agent's recording with its time (and its timer),
    /// the user's exports; agents' downloads only beside something a quit ends; Quit when done waits for renders,
    /// exports and a timed recording (one past its timer for `GRACE` at most), not for an untimed one.
    #[test]
    fn work() {
        let none = Work::default();
        assert!(none.is_empty() && none.done(None) && none.lines().is_empty());
        let dl = Work {
            agents: Unfinished {
                downloads: 2,
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(
            dl.is_empty() && dl.lines().is_empty(),
            "downloads go on later"
        );
        let mut w = Work {
            agents: Unfinished {
                renders: vec![
                    ("h-1".into(), "export", 0.423, "clip.mp4".into()),
                    ("h-2".into(), "still", 0.0, "still.jpg".into()),
                ],
                recording: Some(Recording {
                    since: Duration::from_secs(134),
                    until: None,
                }),
                downloads: 1,
                ..Default::default()
            },
            exports: 1,
            stream: false,
            live: false,
        };
        assert_eq!(
            w.lines(),
            [
                "An agent's export clip.mp4: 42 %",
                "An agent's still still.jpg: 0 %",
                "A recording an agent started: 2:14",
                "Your export: 1 running",
                "Downloads continue when an agent next uses x5desk",
            ]
        );
        assert!(!w.is_empty() && !w.done(None));
        w.agents.renders.clear();
        assert!(!w.done(None), "the user's export");
        w.exports = 3;
        assert_eq!(w.lines()[1], "Your exports: 3 running or waiting");
        w.exports = 0;
        assert!(w.done(None), "an untimed recording: stopped by the close");
        w.agents.recording = Some(Recording {
            since: Duration::from_secs(5),
            until: Some(Duration::from_secs(55)),
        });
        assert!(
            !w.done(None) && !w.ran_out(),
            "a timed one stops by itself first"
        );
        assert_eq!(
            w.lines()[0],
            "A recording an agent started: 0:05, its timer stops it in 0:55"
        );
        // its timer ran out but its stop fails (the link lost): waited for GRACE, then the close's end tries
        w.agents.recording = Some(Recording {
            since: Duration::from_secs(60),
            until: Some(Duration::ZERO),
        });
        let ago = |s| Instant::now().checked_sub(Duration::from_secs(s));
        assert!(
            w.ran_out() && !w.done(None) && !w.done(ago(1)),
            "its own stop's turn"
        );
        assert!(w.done(ago(GRACE.as_secs() + 1)), "not waited for for good");
        w.agents.recording = None;
        assert!(w.is_empty() && w.done(None) && w.lines().is_empty());
    }

    /// An agent's export the window's encoder holds back: behind the user's export it is waited for (it starts once
    /// that ended); behind the RTMP stream, which ends only with the window, Quit when done does not wait for it (nor
    /// for the stream), while a render that runs beside it is still waited for.
    #[test]
    fn held() {
        let mut w = Work {
            agents: Unfinished {
                renders: vec![("h-1".into(), "export", 0.0, "clip.mp4".into())],
                held: vec!["h-1".into()],
                ..Default::default()
            },
            exports: 1,
            stream: false,
            live: false,
        };
        assert_eq!(
            w.lines(),
            [
                "An agent's export clip.mp4: waits for your export",
                "Your export: 1 running"
            ]
        );
        assert!(!w.done(None), "the user's export");
        w.exports = 0;
        assert!(!w.done(None), "it starts once the user's export ended");
        w.stream = true;
        assert_eq!(
            w.lines(),
            ["An agent's export clip.mp4: waits for your RTMP stream, which ends with x5desk"]
        );
        assert!(
            !w.is_empty() && w.done(None),
            "the stream ends only with the window"
        );
        w.agents
            .renders
            .push(("h-2".into(), "still", 0.5, "still.jpg".into()));
        assert!(!w.done(None), "a still runs beside it");
        assert_eq!(w.lines()[1], "An agent's still still.jpg: 50 %");
    }

    /// A live output (Go live on) is work a close would end, listed after the rest, before the downloads' note; it is
    /// never waited for, as it runs until it is stopped: with only live outputs Quit when done has nothing to wait for
    /// ([`Work::waits`]: the question offers Quit now and Cancel, [`buttons`]) and is done at once.
    #[test]
    fn live() {
        let w = Work {
            live: true,
            ..Default::default()
        };
        assert!(!w.is_empty() && !w.waits() && w.done(None));
        assert_eq!(w.lines(), ["Live outputs: they stop"]);
        let mut w = Work {
            agents: Unfinished {
                downloads: 1,
                ..Default::default()
            },
            exports: 1,
            live: true,
            ..Default::default()
        };
        assert!(w.waits() && !w.done(None), "the user's export");
        let note = "Downloads continue when an agent next uses x5desk";
        let lines = ["Your export: 1 running", "Live outputs: they stop", note];
        assert_eq!(w.lines(), lines);
        w.exports = 0;
        assert!(!w.is_empty() && !w.waits() && w.done(None));
        assert_eq!(w.lines(), lines[1..]);
    }

    /// The trigger's condition: a close asks with only changes not saved (nor dropped), with only a live output, with
    /// only agents' work (an agent's render) and with only the user's export; with nothing running and no such changes
    /// (saved, or dropped by a close's Don't Save) it goes on. The gate's word by the pass's side is that over the same
    /// work with no agents, for all eight inputs; with only an agent's render a close asks while the word, over its
    /// pass's side (nothing), does not: agents are `finder::close`'s own read. (These pin the definitions; the store in
    /// `App::logic` keeps agents out of the word.)
    #[test]
    fn asks() {
        let none = Work::default();
        let render = Work {
            agents: Unfinished {
                renders: vec![("h-1".into(), "export", 0.5, "clip.mp4".into())],
                ..Default::default()
            },
            ..Default::default()
        };
        let live = Work {
            live: true,
            ..Default::default()
        };
        let export = Work {
            exports: 1,
            ..Default::default()
        };
        assert!(would_ask(&none, true), "unsaved changes alone");
        for w in [&live, &render, &export] {
            assert!(would_ask(w, false), "{w:?}");
        }
        assert!(
            !would_ask(&none, false),
            "saved or dropped, nothing running"
        );
        for i in 0..8 {
            let (x, l, u) = (i & 1 != 0, i & 2 != 0, i & 4 != 0);
            let w = Work {
                exports: usize::from(x),
                live: l,
                ..Default::default()
            };
            assert_eq!(pass_would_ask(x, l, u), would_ask(&w, u), "{x} {l} {u}");
            assert_eq!(pass_would_ask(x, l, u), x || l || u, "{x} {l} {u}");
        }
        assert!(would_ask(&render, false) && !pass_would_ask(false, false, false));
    }

    /// The question's own buttons answer as they say, Escape and a click outside it as Cancel; the wait offers no Quit
    /// when done, nor does a question with only live outputs to end (nothing to wait for); nothing answers in a pass
    /// nobody pressed anything; once it faded in it is still drawn again within a second (its lines kept current).
    /// (The press queue held: [`pressed`] queues these buttons' names.)
    #[test]
    fn buttons() {
        let _q = (crate::press::TESTS.lock()).unwrap_or_else(std::sync::PoisonError::into_inner);
        let export = Work {
            exports: 1,
            ..Default::default()
        };
        let live = Work {
            live: true,
            ..Default::default()
        };
        let win = egui::vec2(1000.0, 700.0);
        let label = |a: Answer| match a {
            Answer::WhenDone => t("Quit when done"),
            Answer::Now => t("Quit now"),
            Answer::Cancel => t("Cancel"),
        };
        let all = [Answer::WhenDone, Answer::Now, Answer::Cancel];
        for (w, waiting) in [(&export, false), (&export, true), (&live, false)] {
            let mut q = Ask {
                when: waiting,
                ..Default::default()
            };
            assert!(q.first(w));
            let q = &q;
            let mut ways: Vec<(&str, Option<Answer>)> =
                all.iter().map(|a| ("button", Some(*a))).collect();
            ways.extend([("Escape", None), ("outside", None)]);
            for (how, b) in ways {
                let ctx = egui::Context::default();
                crate::theme::apply(&ctx);
                ctx.enable_accesskit();
                let mut now = 0.0;
                // a pass of the question at 10 passes a second: what it answered, its buttons' centres by label, the
                // delay of the next pass it asks for
                let mut pass = |ev: Vec<egui::Event>| {
                    now += 0.1;
                    let raw = egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, win)),
                        time: Some(now),
                        events: ev,
                        ..Default::default()
                    };
                    let mut a = None;
                    let mut o = ctx.run_ui(raw, |ui| a = show(ui.ctx(), w, q));
                    o.textures_delta.clear();
                    let u = o.platform_output.accesskit_update.expect("AccessKit is on");
                    let btns: Vec<(String, egui::Pos2)> = (u.nodes.iter())
                        .filter(|(_, x)| x.role() == egui::Role::Button)
                        .filter_map(|(_, x)| {
                            let b = x.bounds()?;
                            let m = egui::pos2(
                                ((b.x0 + b.x1) / 2.0) as f32,
                                ((b.y0 + b.y1) / 2.0) as f32,
                            );
                            Some((x.label()?.to_string(), m))
                        })
                        .collect();
                    let delay = o.viewport_output[&egui::ViewportId::ROOT].repaint_delay;
                    (a, btns, delay)
                };
                // faded in, then still: no answer, and drawn again within a second
                let mut last = (None, vec![], Duration::MAX);
                for _ in 0..20 {
                    last = pass(vec![]);
                    assert_eq!(last.0, None, "nobody pressed anything");
                }
                let (_, btns, delay) = last;
                assert!(delay <= Duration::from_secs(1), "drawn again: {delay:?}");
                let at = |a: Answer| btns.iter().find(|(l, _)| l == label(a)).map(|x| x.1);
                let wd = at(Answer::WhenDone).is_some();
                assert_eq!(wd, !waiting && w.waits(), "{btns:?} {w:?}");
                assert!(
                    at(Answer::Now).is_some() && at(Answer::Cancel).is_some(),
                    "{btns:?}"
                );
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
                    ("button", Some(b)) => match at(b) {
                        Some(m) => click(m).into(),
                        // the wait's and the live outputs' missing Quit when done, checked above
                        None => continue,
                    },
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
                let want = b.unwrap_or(Answer::Cancel);
                assert_eq!(got, [want], "{how} {b:?}, waiting {waiting}, {w:?}");
            }
        }
    }

    /// The test hook's presses of its buttons by name (`press=`) answer as the buttons do, in the pass that offers
    /// the name; the missing Quit when done (the wait's, and with only live outputs) takes none.
    #[test]
    fn pressed() {
        let _q = (crate::press::TESTS.lock()).unwrap_or_else(std::sync::PoisonError::into_inner);
        let x = Work {
            exports: 1,
            ..Default::default()
        };
        let l = Work {
            live: true,
            ..Default::default()
        };
        let cases = [
            ("quit-when-done", &x, false, Some(Answer::WhenDone)),
            ("quit-now", &x, false, Some(Answer::Now)),
            ("quit-cancel", &x, false, Some(Answer::Cancel)),
            ("quit-when-done", &x, true, None),
            ("quit-now", &x, true, Some(Answer::Now)),
            ("quit-cancel", &x, true, Some(Answer::Cancel)),
            ("quit-when-done", &l, false, None),
            ("quit-now", &l, false, Some(Answer::Now)),
            ("quit-cancel", &l, false, Some(Answer::Cancel)),
        ];
        for (name, w, waiting, want) in cases {
            let mut q = Ask {
                when: waiting,
                ..Default::default()
            };
            assert!(q.first(w));
            assert_eq!(
                press_on(name, w, &q),
                want,
                "{name}, waiting {waiting}, {w:?}"
            );
        }
    }

    /// Question `q` drawn over work `w` for a few passes, then its button `name` pressed by the test hook: what it
    /// answered (none drawn before; the press taken once).
    fn press_on(name: &str, w: &Work, q: &Ask) -> Option<Answer> {
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        // a pass of the window's `ui`: the hook's next name offered, the question drawn; what it answered
        let pass = |ctx: &egui::Context| {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(1000.0, 700.0),
                )),
                ..Default::default()
            };
            let mut a = None;
            let mut o = ctx.run_ui(raw, |ui| {
                crate::press::begin(ui.ctx());
                a = a.or(show(ui.ctx(), w, q));
                crate::press::end();
            });
            o.textures_delta.clear();
            a
        };
        for _ in 0..3 {
            assert_eq!(pass(&ctx), None, "nobody pressed anything");
        }
        crate::press::push(&ctx, [name.to_string()]);
        let a = pass(&ctx);
        assert_eq!(pass(&ctx), None, "{name} taken once");
        a
    }

    /// Quit when done's offer is settled as the question first shows, so its buttons stay put while the work changes:
    /// a question for the user's export keeps it once the export ended (it says nothing runs anymore), one for live
    /// outputs alone does not gain it when an agent's render begins (no Quit now where Cancel was); the wait's own
    /// showing offers none.
    #[test]
    fn offer() {
        let _q = (crate::press::TESTS.lock()).unwrap_or_else(std::sync::PoisonError::into_inner);
        let export = Work {
            exports: 1,
            ..Default::default()
        };
        let live = Work {
            live: true,
            ..Default::default()
        };
        let both = Work {
            agents: Unfinished {
                renders: vec![("h-1".into(), "export", 0.5, "clip.mp4".into())],
                ..Default::default()
            },
            live: true,
            ..Default::default()
        };
        let ended = Work::default();
        for (at_first, now, want) in [
            (&export, &ended, Some(Answer::WhenDone)),
            (&live, &both, None),
        ] {
            let mut q = Ask::default();
            assert!(q.first(at_first) && !q.first(now), "once");
            assert_eq!(q.offer, at_first.waits(), "{at_first:?}");
            let got = press_on("quit-when-done", now, &q);
            assert_eq!(got, want, "first {at_first:?}, now {now:?}");
            assert_eq!(press_on("quit-cancel", now, &q), Some(Answer::Cancel));
        }
        let mut q = Ask {
            when: true,
            ..Default::default()
        };
        assert!(q.first(&export) && !q.offer, "the wait");
    }

    /// The hook's answers by name.
    #[test]
    fn answers() {
        for a in [Answer::WhenDone, Answer::Now, Answer::Cancel] {
            assert_eq!(Answer::parse(a.name()), Some(a));
        }
        assert_eq!(Answer::parse("later"), None);
    }
}
