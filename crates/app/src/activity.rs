//! Activity, the rail's place for jobs: one list of the camera's downloads and card imports (the camera worker's
//! queue, `Cam::rows`), the exports (`Exp::rows`) and the agents' jobs (`x5desk mcp`'s, [`host`]), shown by kind (All,
//! Downloads, Exports, Agents) and grouped running, waiting, finished today and earlier, with their counts; Clear
//! finished. A row per job: its kind's icon and tag, its name, what it is and where it goes, two status lines, the bar
//! while there is progress, its actions. At the side where files go, the download folder's disk, the camera's
//! downloads and the agents. While this window has a hosting of agents (unix), the Agents filter shows its header
//! above the list ([`head`]: who hosts, Pause, Stop agents' jobs, the recent calls); All shows only that agents are
//! paused, while they are.

use crate::{camera::Cam, capture, export::Exp, l10n::t, theme::*, viewer};
use egui::{Align, FontId, Layout, Sense, Ui, pos2, vec2};
use std::{
    path::PathBuf,
    time::{Instant, SystemTime, UNIX_EPOCH},
};

pub mod head;
mod host;
#[cfg(test)]
mod tests;

pub use host::{Agents, Own};

/// A job's kind: what the filter shows, its tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Download,
    Export,
    Agent,
}

/// The filter's choices: all, then each kind.
const SHOW: [&str; 4] = ["All", "Downloads", "Exports", "Agents"];
const KINDS: [Kind; 3] = [Kind::Download, Kind::Export, Kind::Agent];

impl Kind {
    /// `downloads`, `exports`, `agents` (the test hook's `activity=`); anything else: all.
    pub fn parse(s: &str) -> Option<Kind> {
        let i = ["downloads", "exports", "agents"]
            .iter()
            .position(|k| *k == s)?;
        Some(KINDS[i])
    }

    fn tag(self) -> &'static str {
        match self {
            Kind::Download => "Download",
            Kind::Export => "Export",
            Kind::Agent => "Agent",
        }
    }
}

/// The design's icons of a download and of an agent's job (an export's is the Viewer's).
pub const DOWNLOAD: &str = "M12 4v10 M7.5 9.5L12 14l4.5-4.5 M4 19h16";
pub const AGENT: &str = "M7 8h10a3 3 0 0 1 3 3v5a3 3 0 0 1-3 3H7a3 3 0 0 1-3-3v-5a3 3 0 0 1 3-3z M12 4v4 M9.5 13v1 \
                         M14.5 13v1";

/// What a row's button asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Stop,
    Cancel,
    Resume,
    Retry,
    Remove,
    Show,
    Open,
}

impl Act {
    fn label(self) -> &'static str {
        match self {
            Act::Stop => "Stop",
            Act::Cancel => "Cancel",
            Act::Resume => "Resume",
            Act::Retry => "Retry",
            Act::Remove => "Remove",
            Act::Show => "Show in folder",
            Act::Open => "Open",
        }
    }
}

/// The groups a row is in ([`Row::grp`]).
const GROUPS: [&str; 4] = ["Running", "Waiting", "Finished today", "Earlier"];

/// A job as Activity draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub kind: Kind,
    /// which job of its source: an export's index, a download's first queue entry, an agent's in this frame's list
    pub i: usize,
    /// running 0, waiting 1, finished today 2, earlier 3 ([`GROUPS`])
    pub grp: usize,
    pub icon: &'static str,
    pub name: String,
    /// the name's tooltip: where it goes
    pub tip: String,
    pub sub: String,
    pub bar: Option<f32>,
    pub s1: String,
    pub s2: String,
    /// the status lines' tooltip (a failure in full)
    pub why: Option<String>,
    pub bad: bool,
    pub acts: Vec<Act>,
}

/// `1:12`: a job's time.
pub fn mmss(s: f64) -> String {
    let s = s.max(0.0) as u64;
    match s {
        0..3600 => format!("{}:{:02}", s / 60, s % 60),
        _ => format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60),
    }
}

/// `VID …631`: a file's name without its extension, its first and last parts.
pub fn short(n: &str) -> String {
    let n = n.rsplit_once('.').map_or(n, |s| s.0);
    match (n.split_once('_'), n.rsplit_once('_')) {
        (Some((a, _)), Some((_, b))) => format!("{a} …{b}"),
        _ => n.into(),
    }
}

/// `t`'s day in the zone `off` seconds east of UTC (days since 1970).
pub fn day(t: SystemTime, off: i64) -> i64 {
    let s = t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()) as i64;
    (s + off).div_euclid(86400)
}

/// The header's second line: what runs and waits, of every kind.
pub fn head(run: usize, wait: usize) -> String {
    match (run, wait) {
        (0, 0) => t("Nothing running · downloads, exports and agents' jobs").into(),
        (r, 0) => tr!("{r} running · downloads, exports and agents' jobs", r),
        (0, w) => tr!("{w} waiting · downloads, exports and agents' jobs", w),
        (r, w) => tr!(
            "{r} running · {w} waiting · downloads, exports and agents' jobs",
            r,
            w
        ),
    }
}

/// `rows` shown by kind (`show`, none: all) in their groups, in order: each group with its rows.
pub fn groups(rows: &[Row], show: Option<Kind>) -> Vec<(usize, Vec<&Row>)> {
    (0..GROUPS.len())
        .map(|g| {
            let v: Vec<&Row> = (rows.iter())
                .filter(|r| r.grp == g && show.is_none_or(|k| r.kind == k))
                .collect();
            (g, v)
        })
        .filter(|g| !g.1.is_empty())
        .collect()
}

pub struct Activity {
    /// the kind shown; none: all
    pub show: Option<Kind>,
    pub agents: Agents,
    /// the Agents header as the window filled it in this pass (none: it has no hosting); what was pressed on it
    pub head: Option<head::Head>,
    pub hit: Option<head::Act>,
    /// why the last action failed (the window's Show log's too)
    pub err: Option<String>,
    /// the download folder's disk: when looked up, for which folder, its space
    disk: Option<(Instant, PathBuf, Option<media::part::Space>)>,
}

impl Activity {
    pub fn new(agents: Agents, show: Option<Kind>) -> Activity {
        Activity {
            show,
            agents,
            head: None,
            hit: None,
            err: None,
            disk: None,
        }
    }

    /// The jobs running or waiting, of every kind: the rail's count.
    pub fn busy(&self, exp: &Exp, cam: &Cam) -> usize {
        exp.busy() + cam.busy() + self.agents.busy()
    }

    /// Activity; returns a finished file to open in the Library.
    pub fn ui(&mut self, ui: &mut Ui, exp: &mut Exp, cam: &mut Cam) -> Option<PathBuf> {
        let rows = [cam.rows(), exp.rows(), self.agents.rows()].concat();
        let n = |g| rows.iter().filter(|r| r.grp == g).count();
        let gs = groups(&rows, self.show);
        let over = gs.iter().any(|g| g.0 >= 2);
        let mut clear = false;
        let mut queue_toggle = false;
        egui::Panel::top("activity head")
            .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(20, 14)))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(
                            egui::RichText::new(t("Activity"))
                                .font(semibold(20.0))
                                .color(TEXT),
                        );
                        let s = head(n(0), n(1));
                        ui.label(egui::RichText::new(s).size(12.0).color(QUIET));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 12.0;
                        if self.show.is_none() || self.show == Some(Kind::Export) {
                            queue_toggle = ui
                                .button(t(if exp.paused() { "Start queue" } else { "Pause queue" }))
                                .on_hover_text(t("Pause after the current export finishes, or start waiting exports"))
                                .clicked();
                        }
                        clear = btn(ui, None, "Clear finished", false, false, None, over)
                            .on_hover_text(t(
                                "Take the finished jobs shown off the list (a stopped or failed download stays until \
                                 it is resumed or removed)",
                            ))
                            .clicked();
                        let w = capture::pills_w(ui, &SHOW, 13.0);
                        let (r, _) = ui.allocate_exact_size(vec2(w, 34.0), Sense::hover());
                        let cur = Some(self.show.map_or(0, |k| 1 + k as usize));
                        if let Some(i) =
                            capture::pills(ui, r, "activity show", &SHOW, cur, false, &[], &[], 13.0)
                        {
                            self.show = i.checked_sub(1).map(|i| KINDS[i])
                        }
                    });
                });
                let e = (self.err.clone()).or(exp.err.clone()).or(self.agents.err());
                if let Some(e) = e {
                    ui.colored_label(DANGER, e);
                }
            });
        if queue_toggle {
            exp.toggle_paused();
        }
        if clear {
            let all = self.show.is_none();
            if all || self.show == Some(Kind::Download) {
                cam.clear()
            }
            if all || self.show == Some(Kind::Export) {
                exp.clear()
            }
            if all || self.show == Some(Kind::Agent) {
                self.agents.clear()
            }
        }
        // the list keeps the design's 560 at least beside the panel (300 wide, 280 at least)
        let w = ui.available_width();
        if w >= 840.0 {
            egui::Panel::right("activity side")
                .resizable(false)
                .exact_size(if w >= 880.0 { 300.0 } else { 280.0 })
                .frame(egui::Frame::new().fill(PANEL))
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .auto_shrink(false)
                        .show(ui, |ui| {
                            egui::Frame::new()
                                .inner_margin(egui::Margin::symmetric(16, 18))
                                .show(ui, |ui| self.side(ui, exp, cam))
                        })
                });
        }
        let mut hit = None;
        egui::CentralPanel::no_frame().show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .show(ui, |ui| {
                    egui::Frame::new()
                        .inner_margin(egui::Margin {
                            left: 20,
                            right: 20,
                            top: 18,
                            bottom: 24,
                        })
                        .show(ui, |ui| {
                            // the Agents header above the agents' jobs; under All only that agents are paused
                            if let Some(h) = &mut self.head {
                                let a = match self.show {
                                    Some(Kind::Agent) => Some(h.ui(ui)),
                                    None if h.paused => Some(h.paused_ui(ui)),
                                    _ => None,
                                };
                                if let Some(a) = a {
                                    self.hit = self.hit.or(a);
                                    ui.add_space(18.0);
                                }
                            }
                            hit = self.list(ui, &gs)
                        })
                })
        });
        let (k, i, a) = hit?;
        let r = match k {
            Kind::Download => cam.act(i, a),
            Kind::Export => exp.act(i, a),
            Kind::Agent => self.agents.act(i, a),
        };
        self.err = r.as_ref().err().cloned();
        r.ok().flatten()
    }

    /// The groups and their rows; what a button asks for, of which job.
    fn list(&self, ui: &mut Ui, gs: &[(usize, Vec<&Row>)]) -> Option<(Kind, usize, Act)> {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 18.0;
        if gs.is_empty() {
            let s = match self.show {
                None => {
                    "Nothing yet. Downloads from the camera or a card, exports (Export… in the Viewer, the Library, \
                     Edit or its Effects tab) and agents' jobs show here; they run while you keep working."
                }
                Some(Kind::Download) => {
                    "No downloads. Select files of the camera or a card in the Library and press Download (Import \
                     for a card)."
                }
                Some(Kind::Export) => {
                    "No exports. Export… in the Viewer, the Library, Edit or its Effects tab queues one here; it runs \
                     while you keep working."
                }
                Some(Kind::Agent) => {
                    "No agents' jobs today. An agent starts them through x5desk mcp: downloads, stills and exports \
                     into the agent folder."
                }
            };
            viewer::text(ui, s, 13.0, SECOND);
        }
        let mut hit = None;
        for (g, rows) in gs {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.horizontal(|ui| {
                    caps(ui, GROUPS[*g]);
                    let n = egui::RichText::new(rows.len().to_string()).font(medium(11.0));
                    ui.label(n.color(QUIET));
                });
                for r in rows {
                    if let Some(a) = row(ui, r) {
                        hit = Some((r.kind, r.i, a))
                    }
                }
            });
        }
        hit
    }

    /// Where files go, the download folder's disk, the camera's downloads, the agents.
    fn side(&mut self, ui: &mut Ui, exp: &Exp, cam: &mut Cam) {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 10.0;
        caps(ui, "Where files go");
        let dirs = [
            ("Downloads", Some(cam.dest().to_path_buf())),
            ("Exports", Some(exp.dest.clone())),
            ("Agents", self.agents.folder.clone()),
        ];
        // the names as wide as the widest, each path wrapping beside its name
        let dirs: Vec<(&str, &PathBuf)> = dirs
            .iter()
            .filter_map(|(k, d)| Some((t(k), d.as_ref()?)))
            .collect();
        let lw = (dirs.iter())
            .map(|(k, _)| {
                ui.painter()
                    .layout_no_wrap(k.to_string(), FontId::proportional(12.0), QUIET)
                    .size()
                    .x
            })
            .fold(0.0, f32::max);
        for (k, d) in dirs {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 14.0;
                let (r, _) = ui.allocate_exact_size(vec2(lw, 15.0), Sense::hover());
                let f = FontId::proportional(12.0);
                ui.painter()
                    .text(r.left_top(), egui::Align2::LEFT_TOP, k, f, QUIET);
                let s = egui::RichText::new(crate::export::sheet::tilde(d))
                    .font(FontId::monospace(12.0));
                ui.add(egui::Label::new(s).wrap())
                    .on_hover_text(d.display().to_string());
            });
        }
        viewer::text(
            ui,
            "Each export can go elsewhere: Save as, in the Export sheet.",
            12.0,
            QUIET,
        );
        let w = ui.available_width();
        if btn(
            ui,
            None,
            "Change the download folder…",
            false,
            false,
            Some(w),
            true,
        )
        .clicked()
        {
            cam.pick_dest()
        }
        ui.add_space(12.0);
        caps(ui, "This disk");
        // looked up again every few seconds
        let d = cam.dest();
        if (self.disk.as_ref()).is_none_or(|x| x.0.elapsed().as_secs() >= 5 || x.1 != d) {
            let s = (d.ancestors().find(|a| a.is_dir())).and_then(|a| media::part::avail(a).ok());
            self.disk = Some((Instant::now(), d.to_path_buf(), s));
        }
        match self.disk.as_ref().and_then(|x| x.2) {
            Some(s) => {
                let (r, res) = ui.allocate_exact_size(vec2(w, 4.0), Sense::hover());
                ui.painter().rect_filled(r, 2.0, LINE);
                let used = 1.0 - s.free as f32 / s.size.max(1) as f32;
                let f = egui::Rect::from_min_size(r.min, vec2(w * used.clamp(0.0, 1.0), 4.0));
                ui.painter().rect_filled(f, 2.0, SECOND);
                let of = crate::export::sheet::about(s.size);
                res.on_hover_text(tr!(
                    "{free} free of {size}",
                    free = crate::export::sheet::about(s.free),
                    size = of
                ));
                let s = tr!("{size} free", size = crate::export::sheet::about(s.free));
                ui.label(egui::RichText::new(s).size(12.0).color(SECOND));
            }
            None => {
                let s = t("Its free space is unknown");
                ui.label(egui::RichText::new(s).size(12.0).color(SECOND));
            }
        }
        ui.add_space(12.0);
        caps(ui, "From the camera");
        viewer::text(
            ui,
            "Four connections at a time. A stopped download resumes where it stopped, also after a restart; a card \
             import too.",
            12.0,
            SECOND,
        );
        ui.add_space(12.0);
        caps(ui, "Agents");
        viewer::text(
            ui,
            "Jobs an agent started through x5desk mcp: through this window while it is open, else in an agent's own \
             x5desk mcp. They write only into the agent folder. Cancel on one here stops it there.",
            12.0,
            SECOND,
        );
        viewer::text(
            ui,
            "What agents may do is set in Settings › AI agents.",
            12.0,
            QUIET,
        );
    }
}

/// One job's row; what its buttons ask for.
pub(crate) fn row(ui: &mut Ui, it: &Row) -> Option<Act> {
    let mut hit = None;
    egui::Frame::new()
        .fill(SURFACE)
        .stroke((1.0, DIVIDER))
        .corner_radius(10)
        .inner_margin(egui::Margin::symmetric(14, 10))
        .show(ui, |ui| {
            // as tall as the name, its line and the bar: the parts centred in it
            let h = if it.bar.is_some() { 49.0 } else { 37.0 };
            let w = ui.available_width();
            ui.allocate_ui_with_layout(vec2(w, h), Layout::left_to_right(Align::Center), |ui| {
                ui.set_height(h);
                ui.spacing_mut().item_spacing.x = 14.0;
                let (r, _) = ui.allocate_exact_size(vec2(32.0, 32.0), Sense::hover());
                let p = ui.painter();
                p.rect(r, 8.0, RAISED, (1.0, LINE), egui::StrokeKind::Inside);
                let i = egui::Rect::from_center_size(r.center(), vec2(18.0, 18.0));
                icon(p, i, it.icon, 1.75, SECOND);
                // the buttons' and the status column's widths, the rest for the name
                let aw: f32 = (it.acts.iter())
                    .map(|a| {
                        let g =
                            ui.painter()
                                .layout_no_wrap(t(a.label()).into(), medium(12.0), TEXT);
                        g.size().x + 28.0
                    })
                    .sum();
                let sw = match ui.available_width() {
                    w if w > 720.0 => 220.0,
                    w if w > 480.0 => 170.0,
                    _ => 130.0,
                };
                let mw = (ui.available_width() - aw - sw - 28.0).max(120.0);
                ui.allocate_ui_with_layout(vec2(mw, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(mw);
                    ui.spacing_mut().item_spacing.y = 3.0;
                    // the name, cut short to leave its tag room
                    let p = ui.painter();
                    let g = p.layout_no_wrap(t(it.kind.tag()).into(), medium(11.0), SECOND);
                    let mut j = egui::text::LayoutJob::simple_singleline(
                        it.name.clone(),
                        semibold(13.0),
                        TEXT,
                    );
                    j.wrap = egui::text::TextWrapping::truncate_at_width(mw - g.size().x - 20.0);
                    let n = p.layout_job(j);
                    let (r, res) = ui.allocate_exact_size(vec2(mw, 18.0), Sense::hover());
                    let y = r.center().y;
                    let tag = egui::Rect::from_center_size(
                        pos2(r.left() + n.size().x + 14.0 + g.size().x / 2.0, y),
                        g.size() + vec2(12.0, 2.0),
                    );
                    let p = ui.painter();
                    p.galley(pos2(r.left(), y - n.size().y / 2.0), n, TEXT);
                    p.rect(tag, 4.0, RAISED, (1.0, LINE), egui::StrokeKind::Inside);
                    p.galley(tag.center() - g.size() / 2.0, g, SECOND);
                    res.on_hover_text(&it.tip);
                    let s = egui::RichText::new(&it.sub).size(12.0).color(QUIET);
                    ui.add(egui::Label::new(s).truncate())
                        .on_hover_text(&it.sub);
                    if let Some(f) = it.bar {
                        ui.add_space(5.0);
                        let (r, _) = ui.allocate_exact_size(vec2(mw, 4.0), Sense::hover());
                        ui.painter().rect_filled(r, 2.0, LINE);
                        let fr = egui::Rect::from_min_size(
                            r.min,
                            vec2(r.width() * f.clamp(0.0, 1.0), 4.0),
                        );
                        ui.painter()
                            .rect_filled(fr, 2.0, if it.bad { OFF } else { TEXT });
                    }
                });
                ui.allocate_ui_with_layout(vec2(sw, 0.0), Layout::top_down(Align::Min), |ui| {
                    ui.set_width(sw);
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let c = if it.bad { DANGER } else { TEXT };
                    let s = egui::RichText::new(&it.s1).size(12.0).color(c);
                    let r = ui.add(egui::Label::new(s).truncate());
                    if let Some(t) = &it.why {
                        r.on_hover_text(t);
                    }
                    if !it.s2.is_empty() {
                        let s = egui::RichText::new(&it.s2).size(12.0).color(QUIET);
                        ui.add(egui::Label::new(s).truncate())
                            .on_hover_text(it.why.as_ref().unwrap_or(&it.s2));
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for a in it.acts.iter().rev() {
                        if crate::export::sheet::small(ui, a.label(), true).clicked() {
                            hit = Some(*a)
                        }
                    }
                });
            });
        });
    hit
}
