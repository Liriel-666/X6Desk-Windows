//! The window's questions about agents' work besides the quit question (`quit.rs`, whose look they share), drawn by
//! `App::ui`: Activity's Stop agents' jobs (what it cancels and stops, from `mcp::host::Unfinished`; agents paused
//! after) and the Camera place's Disconnect while an agent's recording runs on the window's camera (that recording is
//! stopped first, agents paused, then the camera disconnected). Each answers yes or no (Escape or a click outside: no);
//! the test hook presses their buttons by name (`press.rs`: `stop-yes`, `stop-no`, `disc-yes`, `disc-no`).

use crate::{activity::mmss, l10n::t, press, quit, theme::*};
use eframe::egui::{self, Label, RichText};
use std::time::Duration;

/// A question: its title, what it says, its lines, its yes button and the hook's prefix for its buttons.
#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub title: &'static str,
    pub intro: String,
    pub lines: Vec<String>,
    pub yes: &'static str,
    /// the hook's names `<hook>-yes`, `<hook>-no`
    pub hook: &'static str,
}

/// Stop agents' jobs: what it ends of `u` (agents' renders with their share made, a recording an agent started with
/// its time, agents' downloads counted).
pub fn stop(u: &mcp::host::Unfinished) -> Ask {
    let w = quit::Work {
        agents: mcp::host::Unfinished {
            downloads: 0,
            ..u.clone()
        },
        ..Default::default()
    };
    let mut lines = w.lines();
    if u.downloads > 0 {
        lines.push(trn!(
            u.downloads,
            "An agent's download: its partial file kept",
            "Agents' downloads: {n}, their partial files kept",
            n = u.downloads
        ))
    }
    let intro = match lines.is_empty() {
        true => t("Nothing of agents' runs now. Agents are paused until Resume."),
        false => t(
            "This cancels agents' renders and downloads and stops a recording an agent started; agents are paused \
             until Resume:",
        ),
    };
    Ask {
        title: "Stop agents' jobs?",
        intro: intro.into(),
        lines,
        yes: "Stop agents' jobs",
        hook: "stop",
    }
}

/// Disconnect while an agent's recording runs on the window's camera, `since` its start.
pub fn disconnect(since: Duration) -> Ask {
    Ask {
        title: "Disconnect the camera?",
        intro: tr!(
            "An agent's recording runs on it ({at}). Disconnecting stops that recording first, and pauses agents until \
             Resume in Activity.",
            at = mmss(since.as_secs_f64())
        ),
        lines: vec![],
        yes: "Stop it and disconnect",
        hook: "disc",
    }
}

/// Draws `a` over the window; the answer pressed (Escape or a click outside: no). Drawn again each second while it
/// shows (a recording's time).
pub fn show(ctx: &egui::Context, a: &Ask) -> Option<bool> {
    ctx.request_repaint_after(Duration::from_secs(1));
    let mut r = None;
    let width = (ctx.content_rect().width() - 48.0).clamp(280.0, 480.0);
    let m = egui::Modal::new(egui::Id::unique(("agents question", a.hook)))
        .backdrop_color(quit::BACKDROP)
        .frame(quit::frame())
        .show(ctx, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 6.0;
            let h = RichText::new(t(a.title)).font(semibold(16.0)).color(TEXT);
            ui.add(Label::new(h).wrap());
            ui.add(Label::new(RichText::new(&a.intro).size(13.0).color(SECOND)).wrap());
            for l in &a.lines {
                ui.add(Label::new(RichText::new(format!("· {l}")).size(13.0).color(TEXT)).wrap());
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let (y, n) = (format!("{}-yes", a.hook), format!("{}-no", a.hook));
                if btn(ui, None, a.yes, false, true, None, true).clicked() || press::hit(&y) {
                    r = Some(true)
                }
                if btn(ui, None, "Cancel", false, false, None, true).clicked() || press::hit(&n) {
                    r = Some(false)
                }
            });
        });
    if m.should_close() && r.is_none() {
        r = Some(false)
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use mcp::host::{Recording, Unfinished};

    /// Stop agents' jobs lists each agent's render, an agent's recording and the downloads counted (their partial
    /// files kept), not the quit's note that downloads continue; with nothing running it says so. The Disconnect
    /// question names the recording's time.
    #[test]
    fn asks() {
        let u = Unfinished {
            renders: vec![("h-1".into(), "export", 0.42, "clip.mp4".into())],
            recording: Some(Recording {
                since: Duration::from_secs(74),
                until: None,
            }),
            downloads: 2,
            ..Default::default()
        };
        let a = stop(&u);
        assert_eq!(
            a.lines,
            [
                "An agent's export clip.mp4: 42 %",
                "A recording an agent started: 1:14",
                "Agents' downloads: 2, their partial files kept",
            ]
        );
        assert!(a.intro.starts_with("This cancels agents' renders"), "{a:?}");
        let one = stop(&Unfinished {
            downloads: 1,
            ..Default::default()
        });
        assert_eq!(one.lines, ["An agent's download: its partial file kept"]);
        let none = stop(&Unfinished::default());
        assert!(none.lines.is_empty() && none.intro.starts_with("Nothing of agents' runs now"));
        let d = disconnect(Duration::from_secs(9));
        assert!(
            d.intro
                .starts_with("An agent's recording runs on it (0:09)."),
            "{d:?}"
        );
        assert_eq!((d.yes, d.hook), ("Stop it and disconnect", "disc"));
    }
}
