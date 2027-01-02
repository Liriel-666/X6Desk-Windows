//! Activity's Agents header, while this window has a hosting (unix, `mcp::window::Hosting`): who hosts agents (the
//! host line, with Take over now while an agent's x5desk mcp finishes its jobs first, Retry after a failure), Pause
//! agents while this window is open and Resume (in memory only: the tier switches in Settings › AI agents are the
//! lasting stop), Stop agents' jobs (asked first, by the window), the recent calls (the newest 20 requests to the
//! window's host, agents' and the window's own Cancel, scrubbed as its log has them) with Show log, and a note when
//! that host keeps agents' jobs in memory. The window fills it in each pass Activity shows ([`Head`]); drawing it
//! gives what was pressed ([`Act`]) and keeps what it drew ([`Head::drew`]). Under the Agents filter it shows whole;
//! under All only while agents are paused.

use crate::{l10n::t, press, theme::*, viewer};
use egui::{Align, FontId, Layout, RichText, Ui};
use std::{path::PathBuf, time::SystemTime};

/// A button beside the host line (Activity's header and Settings' AI agents line).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostAct {
    /// a headless host finishes its jobs first: its renders cancelled, its recording stopped (`Hosting::take_now`)
    Take,
    /// after a failure: asked again at once (`Hosting::retry`)
    Retry,
}

impl HostAct {
    pub fn label(self) -> &'static str {
        match self {
            HostAct::Take => "Take over now",
            HostAct::Retry => "Retry",
        }
    }

    /// The test hook's name for it (`press=`).
    pub fn name(self) -> &'static str {
        match self {
            HostAct::Take => "take",
            HostAct::Retry => "retry",
        }
    }
}

/// What the header's buttons ask for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Host(HostAct),
    Pause,
    Resume,
    /// Stop agents' jobs: the window asks first
    Stop,
    Log,
}

/// The host line: what it says, its tooltip (a reason in full), whether something is wrong (the danger colour), the
/// button beside it.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub text: String,
    pub tip: Option<String>,
    pub bad: bool,
    pub act: Option<HostAct>,
}

/// The host line of this window's hosting in state `st`: as Settings' AI agents says it (`settings::hosts`), but
/// while it hosts with what it lends agents, while it waits with what for ([`wait`]); Take over now while it waits,
/// Retry after a failure while one can act (`retry`: `Hosting::can_retry`).
#[cfg(unix)]
pub fn line(st: &mcp::window::HostSt, retry: bool) -> Line {
    use mcp::window::HostSt;
    let h = crate::settings::hosts(st);
    let text = match st {
        HostSt::Waiting { busy } => tr!(
            "An agent's x5desk mcp is finishing {what}; this window takes over then",
            what = wait(busy)
        ),
        HostSt::Hosting { clients } => tr!(
            "Agents work through this window: its camera session and GPU ({n} connected)",
            n = *clients
        ),
        _ => h.text,
    };
    let act = match st {
        HostSt::Waiting { .. } => Some(HostAct::Take),
        HostSt::Failed(_) if retry => Some(HostAct::Retry),
        _ => None,
    };
    Line {
        text,
        tip: h.tip,
        bad: h.bad,
        act,
    }
}

/// The host line of a window that has no hosting, because of `why` (its endpoint, its runtime).
#[cfg(unix)]
pub fn none(why: &str) -> Line {
    let h = crate::settings::Hosts::none(why);
    Line {
        text: h.text,
        tip: h.tip,
        bad: h.bad,
        act: None,
    }
}

/// What a busy headless host finishes before this window takes over (`endpoint::Busy`): its export or still with the
/// share made, or how many renders; its recording, with its time and timer; a delete on the camera; a timed
/// recording's start.
#[cfg(unix)]
pub fn wait(b: &mcp::endpoint::Busy) -> String {
    use super::mmss;
    let mut v: Vec<String> = vec![];
    match &b.renders[..] {
        [] => {}
        [(_, kind, x)] => {
            let pct = format!("{:.0}", x * 100.0);
            v.push(match kind.as_str() {
                "still" => tr!("a still ({pct} %)", pct),
                _ => tr!("an export ({pct} %)", pct),
            })
        }
        r => v.push(tr!("{n} renders", n = r.len())),
    }
    if let Some((since, until)) = b.recording {
        let at = mmss(since);
        v.push(match until {
            Some(u) => tr!(
                "its recording ({at}, its timer stops it in {left})",
                at,
                left = mmss(u)
            ),
            None => tr!("its recording ({at})", at),
        })
    }
    if b.deleting {
        v.push(t("a delete on the camera").into())
    }
    if b.timed {
        v.push(t("a timed recording's start").into())
    }
    match v.len() {
        0 => t("its jobs").into(),
        1 => v.remove(0),
        _ => {
            let last = v.pop().unwrap_or_default();
            tr!("{list} and {last}", list = v.join(", "), last)
        }
    }
}

/// The Camera place's text while this window waits to take over (its camera not connected): what the busy host
/// finishes first ([`wait`]).
#[cfg(unix)]
pub fn camera(b: &mcp::endpoint::Busy) -> String {
    tr!(
        "An agent's x5desk mcp has the camera while it finishes {what}; this window takes it over then",
        what = wait(b)
    )
}

/// The header as the window filled it in.
#[derive(Clone, Debug, PartialEq)]
pub struct Head {
    pub line: Line,
    /// this window's host serves: Pause, Stop agents' jobs and the recent calls are its
    pub hosts: bool,
    pub paused: bool,
    /// why its host keeps agents' jobs in memory (another process holds their files): Activity lists none of them
    pub memory: Option<String>,
    /// its newest calls, oldest first, as its log has them (scrubbed): agents' and the window's own (its Cancel)
    pub calls: Vec<(SystemTime, String)>,
    /// the agents' log (Show log)
    pub log: Option<PathBuf>,
    /// this zone's offset from UTC, s (the calls' times)
    pub off: i64,
    /// what the last [`Head::ui`] or [`Head::paused_ui`] drew, in order: each text and button label as shown (the
    /// test hook says it on stderr)
    pub drew: Vec<String>,
}

/// While paused.
const PAUSED: &str =
    "Paused while this window is open: agents' new calls are refused, what runs goes on.";
/// Beside Pause: the lasting stop.
const LASTING: &str = "For a lasting stop, switch the tiers off in Settings › AI agents.";

impl Head {
    /// The memory note's text.
    fn kept(m: &str) -> String {
        tr!(
            "This window's host keeps agents' jobs in memory, so Activity lists none of them and they end with it: \
             {why}",
            why = m
        )
    }

    /// The whole header (Activity's Agents filter); what was pressed. What it drew in [`Head::drew`].
    pub fn ui(&mut self, ui: &mut Ui) -> Option<Act> {
        let (mut hit, mut drew) = (None, vec![]);
        let mut press = |a: Act, name: &str, clicked: bool| {
            if clicked || press::hit(name) {
                hit = Some(a)
            }
        };
        egui::Frame::new()
            .fill(SURFACE)
            .stroke((1.0, DIVIDER))
            .corner_radius(10)
            .inner_margin(egui::Margin::symmetric(16, 14))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 8.0;
                caps(ui, "Agents");
                drew.push(t("Agents").to_uppercase());
                // the host line, its button at the right
                ui.horizontal(|ui| {
                    let bw = self.line.act.map_or(0.0, |a| {
                        let g = ui.painter().layout_no_wrap(t(a.label()).into(), medium(13.0), TEXT);
                        g.size().x + 40.0
                    });
                    ui.allocate_ui_with_layout(
                        egui::vec2((ui.available_width() - bw).max(120.0), 0.0),
                        Layout::top_down(Align::Min),
                        |ui| {
                            let c = if self.line.bad { DANGER } else { TEXT };
                            let s = RichText::new(&self.line.text).size(13.0).color(c);
                            let r = ui.add(egui::Label::new(s).wrap());
                            drew.push(self.line.text.clone());
                            if let Some(tip) = &self.line.tip {
                                r.on_hover_text(tip);
                            }
                        },
                    );
                    if let Some(a) = self.line.act {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let c = btn(ui, None, a.label(), false, false, None, true).clicked();
                            drew.push(t(a.label()).into());
                            press(Act::Host(a), a.name(), c)
                        });
                    }
                });
                if self.hosts || self.paused {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let (s, main, a, name) = match self.paused {
                            true => ("Resume", true, Act::Resume, "resume"),
                            false => ("Pause agents while this window is open", false, Act::Pause, "pause"),
                        };
                        let c = btn(ui, None, s, main, false, None, true).clicked();
                        drew.push(t(s).into());
                        press(a, name, c);
                        if self.hosts {
                            let s = "Stop agents' jobs";
                            let c = btn(ui, None, s, false, true, None, true)
                                .on_hover_text(t(
                                    "Cancels agents' renders and downloads, stops a recording an agent started, and \
                                     pauses agents; asks first",
                                ))
                                .clicked();
                            drew.push(t(s).into());
                            press(Act::Stop, "stop", c)
                        }
                    });
                    if self.paused {
                        viewer::text(ui, PAUSED, 12.0, AMBER);
                        drew.push(t(PAUSED).into());
                    }
                    viewer::text(ui, LASTING, 12.0, QUIET);
                    drew.push(t(LASTING).into());
                }
                if let Some(m) = &self.memory {
                    let m = Head::kept(m);
                    ui.add(egui::Label::new(RichText::new(&m).size(12.0).color(SECOND)).wrap());
                    drew.push(m);
                }
                if self.hosts || self.log.is_some() {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if self.hosts {
                            caps(ui, "Recent calls");
                            drew.push(t("Recent calls").to_uppercase());
                        }
                        if self.log.is_some() {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let c = crate::export::sheet::small(ui, "Show log", true)
                                    .on_hover_text(t("The agents' log, mcp.log, in its folder"))
                                    .clicked();
                                drew.push(t("Show log").into());
                                press(Act::Log, "log", c)
                            });
                        }
                    });
                }
                if self.hosts {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    if self.calls.is_empty() {
                        viewer::text(ui, "No calls yet", 12.0, QUIET);
                        drew.push(t("No calls yet").into());
                    }
                    // a line each, newest first: its local time, then the log's line (cut short; whole on hover)
                    for (at, l) in self.calls.iter().rev() {
                        let s = at.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs());
                        let when = crate::library::secs(crate::library::stamp(s as i64 + self.off));
                        let mut j = egui::text::LayoutJob::default();
                        let f = |c| egui::TextFormat::simple(FontId::monospace(11.0), c);
                        j.append(&when, 0.0, f(QUIET));
                        j.append(l, 10.0, f(SECOND));
                        drew.push(j.text.clone());
                        ui.add(egui::Label::new(j).truncate()).on_hover_text(l);
                    }
                }
            });
        self.drew = drew;
        hit
    }

    /// Under All while agents are paused: that, with Resume; what was pressed. What it drew in [`Head::drew`].
    pub fn paused_ui(&mut self, ui: &mut Ui) -> Option<Act> {
        let (mut hit, mut drew) = (None, vec![]);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            let s = t("Agents are paused while this window is open");
            ui.label(RichText::new(s).size(13.0).color(AMBER));
            drew.push(s.into());
            if btn(ui, None, "Resume", false, false, None, true).clicked() || press::hit("resume") {
                hit = Some(Act::Resume)
            }
            drew.push(t("Resume").into());
        });
        self.drew = drew;
        hit
    }
}
