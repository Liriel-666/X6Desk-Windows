//! The menus' commands carried out: `App::run` does what a command's item says, in a `ui` pass before the screens
//! draw (the keymap's commands, the popup's picks and the asks `logic` queued, all in `App.due`), checked against the
//! state as it is then (a popup's pick with the text state its item was shown with; an Open Recent item with the file
//! it showed); `App::menu_ask` takes an ask of macOS's bar in `logic`; `App::menu_state` reads the state the rules
//! read.

use super::{Cmd, OS, State, enabled, id, pair, selected};
#[cfg(target_os = "macos")]
use super::{Due, Taken, kind, taken};
use crate::{Tab, camera, help, unsaved::Route};
use eframe::egui::{self, Key as K, ViewportCommand as V};

/// Hands an Edit command `c` to egui's focused text field (Copy: to a label's selection too), in the next pass: Undo,
/// Redo and Select All as their keys, Cut, Copy and Paste as egui's requests, which eframe answers with their events.
pub(super) fn hand(ctx: &egui::Context, c: Cmd) {
    match c {
        Cmd::Undo | Cmd::Redo => super::inject(ctx, pair(K::Z, c == Cmd::Redo, OS)),
        Cmd::SelectAll => super::inject(ctx, pair(K::A, false, OS)),
        Cmd::Cut => ctx.send_viewport_cmd(V::RequestCut),
        Cmd::Copy => ctx.send_viewport_cmd(V::RequestCopy),
        Cmd::Paste => ctx.send_viewport_cmd(V::RequestPaste),
        _ => {}
    }
}

impl crate::App {
    /// The menus' state now: the place, the modal states (the camera's and Bluetooth's questions as drawn), the text
    /// focus, the Viewer, the editor (its changes not saved as the end of the last `ui` pass saw them, `App.modified`),
    /// the camera, the shutter as drawn (this pass's at its end, else the last pass's).
    pub(crate) fn menu_state(&self, ctx: &egui::Context) -> State {
        let tl = self.ed.pj.tl();
        let n = tl.clips.len();
        let sel = self.ed.sel.filter(|k| *k < n);
        let (u, r) = self.ed.depths();
        let (view, export, main) = self.lib.viewed();
        let text = ctx.text_edit_focused();
        State {
            tab: self.tab,
            modal: self.quit.is_some()
                || self.unsaved.is_some()
                || self.stop.is_some()
                || self.disc.is_some()
                || self.exp.sheet_open()
                || self.set.alerting()
                || self.cam.asking(),
            text,
            copy: text || selected(ctx),
            full: ctx.input(|i| i.viewport().fullscreen) == Some(true),
            view,
            export,
            main,
            playing: match self.tab {
                Tab::Editor => self.ed.playing,
                _ => self.lib.playing(),
            },
            clips: n > 0,
            sel: sel.is_some(),
            first: sel == Some(0),
            last: sel.is_some_and(|k| k + 1 == n),
            undo: u > 0,
            redo: r > 0,
            modified: self.modified,
            conn: self.cam.info.conn,
            plug: self.cam.info.plug == Some(link::Plug::App),
            card: self.cam.card().is_some(),
            shutter: self.cap.drew_shutter.and_then(super::Shutter::of),
            rec: self.cap.marking(),
            recent: !self.lib.recents().is_empty(),
            live: self.live.is_live(),
            can_live: self.live.can_go(),
        }
    }

    /// An ask for command `cmd` through the inbox (macOS's bar), in `logic` ([`taken`]); `fronted`: the window was
    /// shown for it already, `min`: it is minimised. Mark Highlight runs at once (it needs no window), against the
    /// state the last UI pass published; a command on the window's content while the window is hidden is dropped (said
    /// under the hook); one that shows something brings a minimised window back and focuses it once shown (said under
    /// the hook, `… <id>: refocus [fronted] [min]`); the rest waits for the next UI pass.
    #[cfg(target_os = "macos")]
    pub(crate) fn menu_ask(&mut self, ctx: &egui::Context, cmd: Cmd, fronted: bool, min: bool) {
        match taken(kind(cmd), self.hid, min, fronted) {
            Taken::Now => self.run(ctx, cmd, self.menu),
            Taken::Dropped => {
                if self.hook {
                    eprintln!("x5desk: menu: {}: window hidden", id(cmd))
                }
            }
            Taken::Queued { restore, focus } => {
                if restore {
                    ctx.send_viewport_cmd(V::Minimized(false));
                }
                if focus {
                    self.refocus = true;
                    // which of the two asked for it (macOS's `run:` may have restored the window before this pass)
                    if self.hook {
                        let f = if fronted { " fronted" } else { "" };
                        let m = if min { " min" } else { "" };
                        eprintln!("x5desk: menu: {}: refocus{f}{m}", id(cmd))
                    }
                }
                self.due.push(Due { cmd, found: None });
                ctx.request_repaint()
            }
        }
    }

    /// The commands queued (`App.due`), each checked against the state as it is when it runs (a popup's pick: with the
    /// text state the popup found, `Due::state`). Once one of them shows another place, the text field left there has
    /// the focus no more, before egui notices it is gone (a pass later: the keymap would leave a first Cmd/Ctrl+Z to
    /// it).
    pub(crate) fn run_due(&mut self, ctx: &egui::Context) {
        let tab = self.tab;
        for d in std::mem::take(&mut self.due) {
            let s = d.state(self.menu_state(ctx));
            self.run(ctx, d.cmd, s)
        }
        if self.tab != tab
            && ctx.text_edit_focused()
            && let Some(f) = ctx.memory(|m| m.focused())
        {
            ctx.memory_mut(|m| m.surrender_focus(f))
        }
    }

    /// Command `c`, if enabled in state `s` (said under the hook: `x5desk: menu: ran <id>`, `… <id>: disabled`).
    pub(crate) fn run(&mut self, ctx: &egui::Context, c: Cmd, s: State) {
        if !enabled(c, &s) {
            if self.hook {
                eprintln!("x5desk: menu: {}: disabled", id(c))
            }
            return;
        }
        if self.hook {
            eprintln!("x5desk: menu: ran {}", id(c))
        }
        let lib = s.tab == Tab::Library;
        match c {
            Cmd::About => {
                self.tab = Tab::Help;
                self.help.page = help::Page::About
            }
            Cmd::Settings => self.tab = Tab::Settings,
            Cmd::Help => self.tab = Tab::Help,
            Cmd::Keys => {
                self.tab = Tab::Help;
                self.help.page = help::Page::Keys
            }
            Cmd::Place(i) => self.tab = self.last[i as usize],
            // a close as the close button's: the questions may hold it up (`App::logic`)
            Cmd::Quit | Cmd::Close => ctx.send_viewport_cmd(V::Close),
            Cmd::NewProject | Cmd::OpenProject => {
                self.tab = Tab::Editor;
                let r = if c == Cmd::NewProject {
                    Route::New
                } else {
                    Route::Open
                };
                self.ed.want(r)
            }
            Cmd::Open => {
                self.tab = Tab::Library;
                self.lib.dialog()
            }
            Cmd::AddRecording => {
                self.tab = Tab::Editor;
                self.ed.add_dialog()
            }
            Cmd::Save => match self.ed.path.clone() {
                Some(p) => {
                    if let Err(e) = self.ed.save(&p) {
                        self.ed.err = Some(e);
                        self.tab = Tab::Editor
                    }
                }
                None => {
                    self.tab = Tab::Editor;
                    self.ed.save_dialog()
                }
            },
            Cmd::SaveAs => {
                self.tab = Tab::Editor;
                self.ed.save_dialog()
            }
            Cmd::Export if lib => self.lib.ask = self.lib.spec().map(|s| (s, None)),
            Cmd::Export => self.ed.sheet(),
            Cmd::Grab => self.lib.grab_ask(),
            // a text field's own undo
            Cmd::Undo | Cmd::Redo if s.text => hand(ctx, c),
            Cmd::Undo => self.ed.undo(),
            Cmd::Redo => self.ed.redo(),
            Cmd::Cut | Cmd::Copy | Cmd::Paste | Cmd::SelectAll => hand(ctx, c),
            Cmd::Delete | Cmd::Duplicate | Cmd::Earlier | Cmd::Later => {
                let Some(k) = self.ed.sel else { return };
                match c {
                    Cmd::Delete => self.ed.delete(k),
                    Cmd::Duplicate => self.ed.duplicate(k),
                    Cmd::Earlier => self.ed.mv(k, k - 1),
                    _ => self.ed.mv(k, k + 1),
                }
            }
            Cmd::Browser => self.lib.viewing = false,
            Cmd::Refresh => self.cam.refresh(),
            Cmd::ZoomIn => egui::gui_zoom::zoom_in(ctx),
            Cmd::ZoomOut => egui::gui_zoom::zoom_out(ctx),
            Cmd::ActualSize => ctx.set_zoom_factor(1.0),
            Cmd::FullScreen => ctx.send_viewport_cmd(V::Fullscreen(!s.full)),
            Cmd::PlayPause if lib => self.lib.play_pause(),
            Cmd::PlayPause if self.ed.playing => self.ed.pause(),
            Cmd::PlayPause => self.ed.play(),
            Cmd::Frame(d) if lib => self.lib.step(d as isize),
            Cmd::Second(d) if lib => self.lib.hop(d as f64),
            Cmd::Frame(d) => self.ed.nudge(d as f64, false),
            Cmd::Second(d) => self.ed.nudge(d as f64, true),
            Cmd::Split => self.ed.split(),
            Cmd::Key => self.ed.key_here(),
            Cmd::Freeze => self.ed.freeze(),
            Cmd::AddToTimeline => self.lib.add_ask(),
            Cmd::AutoEdit => self.lib.auto_ask(),
            Cmd::Connect => drop(self.cam.cmds().send(camera::Cmd::Connect { clock: true })),
            // connecting: its Cancel
            Cmd::Disconnect if s.conn == camera::Conn::Connecting => {
                drop(self.cam.cmds().send(camera::Cmd::Disconnect))
            }
            // whether an agent records is the hosting's word as this pass ends (`App::agents_acts` asks then), not the
            // Camera place's last reading (`Cam::agent_rec`), which another place leaves as it was
            #[cfg(unix)]
            Cmd::Disconnect if self.hosting.is_some() => self.cam.disc = true,
            Cmd::Disconnect => self.cam.disconnect(),
            Cmd::Shutter(want) => self.cap.menu_shutter(want),
            Cmd::Highlight => self.cap.mark(),
            // the browser, its search field focused as it draws in this pass (after this), not in a later one
            Cmd::Find => {
                self.tab = Tab::Library;
                self.lib.find()
            }
            // the file the item showed, as the user opens one; none once it left the list since, or while the Library's
            // last look finds it gone (said under the hook)
            Cmd::Recent(_, m) => match self.lib.open_recent(m) {
                Ok(p) => {
                    if self.hook {
                        eprintln!("x5desk: menu: {}: opens {}", id(c), p.display())
                    }
                    self.tab = Tab::Library
                }
                Err(why) if self.hook => eprintln!("x5desk: menu: {}: {why}", id(c)),
                Err(_) => {}
            },
            Cmd::ClearRecents => self.lib.clear_recents(),
            Cmd::GoLive => self.live.go_live(),
            Cmd::StopLive => self.live.stop(),
        }
    }
}
