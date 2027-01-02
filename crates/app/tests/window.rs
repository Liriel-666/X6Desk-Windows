//! x5desk's window hosting agents end to end (unix): the real binary's window under the test hook with
//! `X5DESK_MCP_ENDPOINT` on a socket in a temp dir, its camera mcp's simulated X5 (`msim=<dir>`, one camera with the
//! `x5desk mcp --sim` processes given `X5DESK_TEST=mcp-sim-dir=<dir>`: its `usb.lock`, its `camera.log`), its agents'
//! files and tiers file in `agents=<dir>`, closed by the hook's `close=<file>`. Home, config, cache, data, runtime and
//! temp dirs point into the temp dir (on macOS `CFFIXED_USER_HOME` too); no real camera, no user's endpoint. Clients
//! are `x5desk mcp --sim` processes driven over stdio with JSON-RPC lines (2025-11-25, and 2026-07-28 with `_meta`):
//! - `hosts`: `status.host.kind` is `window` for both; the window's own connect, the only one with the clock (an
//!   agent's connect sets none); `album_download` into the agent folder over the window's lane; `capture_mode` through
//!   its capture worker; a `render_still` on synth runs in a `render-worker` child of the window (its pid in the log,
//!   the window alive, no GPU error of its own); its Library and Exports untouched; closed by the hook while an
//!   agent's export runs: exit 0, the endpoint handed back (the socket a new one), a front hosts headless within the
//!   bound, the export settled as the window's close, the worker gone.
//! - `takeover`: the window starts while a headless `--sim` host on the same dir hosts and holds the camera: it takes
//!   over, the headless front proxies to it (its lines in the order they had before stage 6), one connect of the
//!   window's (the clock set), no refusal said.
//! - `sigterm`: SIGTERM to the window mid-export (the crash path), holding the camera: of two fronts one finds its
//!   socket stale and hosts headless, the other proxies to it; the export the window's worker ran is settled as its
//!   host's leaving it, the worker gone, `usb.lock` free.
//! - `split`: another `x5desk mcp` on another endpoint holds the camera: the window refuses to host and says why.
//! - `splitkept`: the same with the kept files shared (Linux's split: two XDG_RUNTIME_DIRs, one XDG_CONFIG_HOME): the
//!   window waits for them, keeps its own in memory and refuses; the other host's jobs and files untouched.
//! - `activity`: Activity's connection reaches the window's host: its reading shows an agent's export running, and its
//!   Cancel (the hook's `acancel`) cancels it there.
//! - `actown`: that connection is the window's own (client `window`): with every tier off Activity still reads the
//!   export and cancels it (the hook's `acancel=<file>`, once the tiers are off); its reading is not logged and it
//!   never connects over the endpoint.
//! - `actswitch`: while a headless host on the same dir runs an agent's export (the window waits), Activity reads and
//!   cancels it over the endpoint; the window then takes over and Activity reads and cancels the next export over the
//!   window's own connection, the window not restarted.
//! - `card`: Settings' AI agents' line on the window's hosting (said on stderr under the hook): hosting with its
//!   agents counted, a second window, an older `x5desk mcp` (a host the test plays), the split endpoint.
//! - `second`: a second window on the endpoint stays a client and says why; its own camera auto-connects.
//! - `noep`: the hook without `X5DESK_MCP_ENDPOINT`: nobody hosts, the camera auto-connects at once.
//! - `uses`: the window uses its camera's session (the Camera place with its live preview asked for; the Camera place
//!   alone; an output on the preview alone): an agent's camera_release leaves it.
//! - `encoding`: the window's user's export runs (begun once the render worker is warm, on the window's `--gpu` pick):
//!   an agent's export is held back until it ended.
//! - `tiers`: the tiers are `<agents>/mcp`'s: none lists no tools, `read` its tools alone; closed with no client, its
//!   socket is gone.
//! - `lost`: the lost GPU alert holds the menus' keys (`keys=`) and the Viewer's Space until Escape keeps this GPU for
//!   now; its restart (`on_exit`) and egui's panic on a lost device (the window's drop) each end the hosting, an
//!   agent's export settled as the window's close; a window started again takes over.
//! - `proxygpu` (R1, issue 17): a headless host that rendered yields to the window; its process (the same pid) then
//!   holds no GPU device and less memory (its front started itself again), a descriptor it inherited still open (an
//!   AppImage's keepalive pipe), an `--allow-dir` gone meanwhile only said, and once the window closed it hosts and
//!   renders on a device of its own again (the device checks skipped where Linux's software Vulkan opens no device
//!   file).
//! - `noexec`: that start again failing (`mcp-noexec`): the process goes on in process, says so, proxies to the window
//!   (one `tools/list_changed`, its calls answered), its device kept; a SIGTERM afterwards said once.
//! - `switch` (§8 steps 1-3 and 5): a headless host's wait while busy (`host::LEASED`, `host::LENT`, the camera lent
//!   to the window, which sets the clock), its yield once idle, both clients (2025-11-25, 2026-07-28) on the window's
//!   host, the download resumed on the window's lane (its first GET from the sidecar's start) and whole in the agent
//!   folder, Activity's one connection held across the switch, then the window's close (`close=`): a headless host
//!   again, the agent's recording stopped, nothing of theirs under home, config, data or cache.
//! - `natural` (step 2's yield after a job that ends by itself): the export published and `done`, then the host
//!   yields at the window's next ask (`host::RETRY`), not forced.
//! - `takenow` (step 4, "Take over now" mid-export; the hook's `takenow=`): the export ends with `host::TOOK`, no file.
//! - `records` (step 4, R2: a recording is not lent): the window waits without trying the camera; after the stop the
//!   host yields and the window connects with the clock, the clip on the shared card.
//! - `lease` (§2, `host::LEASE`): the window killed while lent: the wait lapses, the host connects again without the
//!   clock, its export goes on (running, or done on a far faster machine; never ended by the lapse).
//! - `force` (§2 Failure cases, `stop_own`): "Take over now" while the host records: the recording stopped, the window
//!   hosts.
//! - `kill` (step 6): SIGKILL to the hosting window: a headless host again, the worker's export settled
//!   `renders::GONE`, the download resumed after `camera_connect` from what its sidecar kept (the simulated camera's
//!   GETs in `camera.log`).
//! - `quit` (stage 7a, the quit question): an agent's export running, a close as by the close button (the hook's
//!   `askclose=`, not `close=`, whose close skips the question) answered by `quitq=`, the question's lines as stderr
//!   says them: `cancel` (the window stays, the export goes on, agents' calls answered); `now` with an agent's slow
//!   download beside (two lines, the export's and the downloads' note; the window gone, the export settled as its
//!   close, the download left unfinished for the next host, a front hosts headless); `when-done` (the window waits,
//!   agents' new calls refused saying it quits, the job tools answered; it closes by itself once the export ended, by
//!   the agent's cancel, then the hand-back); `when-done+cancel` (the wait shown, then Cancel: agents let on again,
//!   window and export kept); `when-done+now` (the wait shown, then Quit now).
//! - `quitrec`: an agent's recording on the simulated camera listed (its time, and its timer when it has one):
//!   untimed, stopped by `now`, or by the close that `when-done` makes at once; timed, `when-done` waits for its
//!   timer's own stop; each time one clip more on the shared card.
//! - `quitexp`: the user's own export (the hook's `export=`, queued once `exportfile=`'s file is there, as said)
//!   listed; cancelled by `now` (no file, no `.part`); `when-done` waits for it to end done, its file whole, then
//!   closes by itself.
//! - `noquit`: nothing unfinished: the close goes straight on, no question; also with an agent's download running
//!   (downloads go on with the next host).
//! - `quitshot`: a screenshot of the question over the user's export (`X5DESK_SHOT`, waiting for the question), the
//!   screenshot's close going through without asking again.
//! - `quitcl`: the window as a headless host's client while that runs an agent's export: a close asks nothing; with
//!   the user's own export running in the window, it asks about that alone and `now` closes.
//! - `quitrtmp`: the window streams to RTMP (`rtmp=`, a port nothing listens on: its publisher keeps trying) and holds
//!   an agent's export back: the question says the export waits for the stream, then the live outputs' line (Go live
//!   is on), and `when-done` closes at once.
//! - `hidden`: the window minimised (`min=`) still answers host-thread tools (`status`, `camera_status`, `job_list`,
//!   `album_download`) while it draws no UI pass; a close asked while it is minimised restores it and asks, on macOS
//!   AppKit's occlusion read by the passes that ran while it was hidden (`main::hidden`), fewer than ten a second (no
//!   logic-only spin), the window focused again once it shows.
//! - `hiddenwd`: Quit when done answered, then the window minimised (`min=`): it closes by itself, still minimised,
//!   once the agent cancelled its export, then hands back.
//! - `reroute` (macOS): the app menu's Quit pressed as Cmd-Q presses it (the hook's `askquit=`) asks; a plain
//!   kAEQuitApplication to the window's pid asks (the window's own, the hook's `aequit=`; the test's own only where
//!   sending it needs no consent prompt, `AEDeterminePermissionToAutomateTarget` asked not to ask, else said and left
//!   out), also while the app is hidden (the hook's `hide=`: it is unhidden to ask), each quit's handler saying what
//!   it did to show the window; a kAEOpenDocuments (the hook's `aeopen=`) still reaches the window; once the Library
//!   is idle with that file and the window minimised with another app in front, one whose reason is a logout goes on
//!   without asking and by no handler that shows the window (no handler's line; `on_exit`'s hand-back).
//! - `quitmin` (macOS, S9's check by hand): the window minimised as by its yellow button (the hook's `minfile=`, which
//!   egui does not hear of) while an agent's export runs; the Dock's Quit (`aequit=`) with another app in front
//!   (`away`) and Cmd-Q (`askquit=`) with x5desk in front have their handler restore it and activate the app before
//!   it asks (`x5desk: finder: quit: …`), and a close the handler never saw (`askclose=`) is restored by the pass;
//!   each question drawn and answered by its buttons (`press=`: `quit-cancel` twice, then `quit-now`).
//! - `minidle` (macOS): minimised by `min=` (egui's own minimise) and restored as from the Dock (`minfile=`'s
//!   `restore`): shown again; then minimised with another app in front, the Dock's Quit with nothing unfinished leaves
//!   it minimised, and it closes unseen with no question.
//! - `quithand` (macOS): the pass's own restore left out (the hook's `norestore`), the user's own export running and
//!   no agent's job: the Dock's Quit on the window minimised with another app in front has its handler restore it
//!   (`status` shown again) and activate the app (not reached where macOS's cooperative activation refuses the app's
//!   own quit event on an unlocked screen: by hand the Dock's real Quit activated x5desk), and on the app hidden
//!   (Cmd-H) unhide it (the pass says the app shown; its activation alone unhides it too), each before the question,
//!   which lists the user's export (`finder::ASKS`, the pass's word, which counts it).
//! - `unsaved` (the menus' stage 1): a recording on the timeline (`clip=`) leaves the project with changes not saved: a
//!   close (`askclose=`, repeatable) asks about them first (`press=`'s `unsaved-cancel` keeps the window; the Project
//!   popup opened under it takes no press of its New or Open…), so do the Project popup's New and Open… (`project`,
//!   `project-new`, `project-open`); a close while New's question is up takes it over, and its Don't Save closes, no
//!   quit question with nothing running; Save on a titled project (`esave=`, then `project=`) from the Library shows
//!   the Edit place, writes the file and closes; with an agent's export, Don't Save then the quit question, whose
//!   Cancel keeps the window and the changes (asked again); a saved project (`esave=`) with an agent's export, the
//!   project changed under the quit question (`pedit=`): a close meanwhile raises no second question, Quit now and the
//!   end of Quit when done's wait (the agent's cancel) ask about the change first, the window kept; a live output alone
//!   (`rtmp=`): the quit question with the outputs' line and no Quit when done. macOS, the pass's own restore left out
//!   (`norestore`): the Dock's Quit on the window minimised with another app in front has its handler restore it for
//!   the live output alone and for the changes alone (`finder::ASKS`), Cmd-Q on the hidden app unhides it; a logout's
//!   quit (`rlgo`) asks nothing, the changes lost, by no handler; the hook's change (`pedit=`) on a saved project waits
//!   while the window is minimised (`min=`: no logic-only pass makes it), is made once restored, the close button's dot
//!   with it, and the Dock's Quit on the window minimised again has its handler restore it for the change. The screens'
//!   keys under the question (`keys=`, `at=1` inside the clip): S splits nothing and F10 and the logo open nothing
//!   while it asks; once cancelled F10 opens the logo's popup, under which S splits nothing, and closes it, S splits,
//!   Cmd/Ctrl+W asks as a close does, and Ctrl+Q off macOS too (Cmd-Q as an egui event alone does nothing on macOS,
//!   where it is winit's menu's); Cmd/Ctrl+N and the popup's Open Project… (`menu=`) ask first, Cancel keeping the
//!   project; under the quit question (an agent's export) F10 and Cmd/Ctrl+1 do nothing. On macOS through the bar too:
//!   `unsavedbar`, below.
//! - `menukeys` (the menus' stage 2: the keymap through `keys=`, egui's layer, `menubar=off`): with a clip (undo 1,
//!   redo 0) Cmd/Ctrl+Shift+Z runs nothing and leaves the history; Cmd/Ctrl+Z undoes the editor's step and Cmd/Ctrl+Y
//!   redoes it; Cmd/Ctrl+1 and +2 run their places once each; Cmd/Ctrl+E opens the Export sheet, which holds Cmd/
//!   Ctrl+1 until Escape closes it (`menudump=`); Cmd/Ctrl+1 and Cmd/Ctrl+E typed in one pass on the Edit place: the
//!   Library shown, Export… checked against its state, off; in the Library's search field (`press=search`) Cmd/Ctrl+Z
//!   undoes the typing, timing-proof (TextEdit's undo point waits for 1 s of the same text); on Linux Ctrl+W deletes a
//!   word there (`x5desk: menu: ran`, eight in all).
//! - `popup` (the menus' stage 4: the logo's popup, `menubar=off`): in a window lower than the rail's full height
//!   (`zoom=2`, the small logo) over the Viewer its keys (F10, the arrows, Space, Escape) neither step nor play, nor
//!   does Space in the pass of the Escape that closes it, an arrow in F10's pass leaves it open, its Next Frame and
//!   Play do; View's Edit through it (`menu=`), a disabled item, macOS's own not in it; F10, →, Enter run New Project
//!   once; Cmd/Ctrl+2 typed while it is open closes it and shows its place once; with a clip S splits nothing under it,
//!   Cmd/Ctrl+Alt+S runs nothing, its Undo and Redo are the editor's; in the Library's search field they are the
//!   field's (Undo by F10, ↓, → and Enter, timing-proof; Cmd/Ctrl+Z typed while it is open; Undo, then Redo in one
//!   `menu=` file), typing goes on there after Escape, over what was selected, and after a pick, its Select All selects
//!   the field's text; Cmd/Ctrl+Z in the pass after Cmd/Ctrl+2 left the field is the editor's; on Linux Ctrl+W deletes
//!   a word there.
//! - `menushutter` (the logo's popup, `menu=` with `menubar=off`; on macOS through the bar's items in `menushutterbar`,
//!   below): on the simulated camera in Photo mode the shutter takes one photo (on its shared card); picked, then the
//!   rail's Library pressed in the pass the press waits in, it is dropped (`not drawn`) and the shutter drawn again
//!   takes none; on another place it is disabled and takes none; Space typed in the popup over the shutter takes none;
//!   recording in Video mode Mark Highlight runs once.
//! - macOS's menu bar (the menus' stage 3, `menu/mac.rs`; `menu=` performs the bar's items, `menudump=` compares the
//!   bar with the table after its steps, `keys=` sends real presses: CGEvents made in the process, never posted):
//!   `menubar` (the dump without a mismatch, the keys' case exact, Quit last and rerouted, the second keys hidden items
//!   matched while hidden, the plain keys' items keyless, shown while their menu is open and keyless again once it
//!   closed, the Services, Windows and Help menus ours, no Edit extras of AppKit's, no tab items, the Edit responder in
//!   its slot and back there the pass after the dump's `unchain`, no defaults file written, the logo no button and no
//!   popup of it), `menuplaces` (the places and Settings by key and item, Help's pages, the sizes' keys, a US
//!   Shift-Cmd-0 running nothing, Cmd-0 then Actual Size's; full screen with `X5_MENU_FULLSCREEN=1`), `menutext` (a
//!   disabled Undo's Cmd-Z runs nothing, its action never performed; the search field's own undo through the bar;
//!   Undo's and Redo's titles ours again after a native panel's; ← moving its cursor; cut and paste with
//!   `X5_MENU_CLIPBOARD=1`; Cmd-A the bar's Select All; the commands run, counted once settled), `menuedit` (S, Cmd-Z,
//!   Shift-Cmd-Z, Cmd-Y, a disabled Redo's Shift-Cmd-Z, Split Clip's item, Cmd-S, ⌫ on the Edit place, the close
//!   button's dot gone with the save and back with the ⌫; the commands run, counted once settled), `menumin` (a
//!   minimised window shown first by Settings' item and focused for that, `refocus fronted`; Cmd-M), `menumodal` (the
//!   items under the quit question, AppKit's as AppKit validates them, the Library's item never performed by Cmd-1),
//!   `menugb` (Minimise, retitled after `setlang=`), `menushutterbar` (`menushutter` through the bar's items: the
//!   shutter's off elsewhere on the bar's side and never performed; minimised once recording shows (`minfile=`, as the
//!   user minimises it), Mark Highlight runs within 2 s and the window stays so, Undo's item is disabled, the Library's
//!   shows the window first and focuses it for that), `unsavedbar` (`unsaved`'s New Project's, Open Project…'s and
//!   Close Window's items, Cmd-N and Cmd-W ask first, Cancel keeping the project); `reroute` also performs the bar's
//!   Quit.
//! - `menuextras` (the menus' stage 5): File › Open Recent, Edit › Find… and the Stream menu, on macOS through the bar
//!   (`menu=` performs the bar's items, Open Recent's once its `menuNeedsUpdate:` built them, `menu=` building them
//!   first; `keys=` real presses), then with `menubar=off` through the popup, as off macOS: two synthetic recordings of
//!   one name in two folders opened as the user opens them (`uopen=`); the older one's item, before any dump, picked on
//!   the Edit place, opens it (`menu: file.recent.1: opens <it>`, the Library shown, `library: shows: <it>`), through
//!   the bar on the window minimised as by its yellow button (`minfile=`), shown first and focused for that (`refocus
//!   fronted`); Open Recent's items newest first, told apart by their folders, before Clear Menu, as the dump has them
//!   (the bar's side too, no mismatch, and in that order, `menu: dump: file.recent items: …`); Go Live with RTMP
//!   switched on and waiting for it (`notlive`, to a local port nothing listens on: no network) puts the stream live
//!   (Go Live off, Stop Streaming on) and the output thread runs it (its line with RTMP), Stop Streaming stops it (a
//!   line without); a file renamed away is off (the bar's item too) and its item runs nothing (`menu: file.recent.1:
//!   disabled`); Clear Menu leaves Clear Menu alone, off (the bar holds nothing else), no first file's item to pick,
//!   and the recents none at the end, while the editor's media keep the recording opened; Cmd/Ctrl+F on the Stream
//!   place shows the Library's browser with its search field focused, no picture search made by it, typing going there,
//!   and through the popup (Escape, Tab to the logo, F10, Edit › Find… by the keys, run once) it ends there too, not on
//!   the logo the popup found and gives back; the close waits for the picture search the word typed started (`library:
//!   picture search: done`).
//!
//! The menu cases on egui's layer (`menukeys`, `popup`, `menushutter`, `menuextras`'s popup window, `unsaved`'s key
//! step, the key steps of `disc`, `headstop` and `lost`: `menubar=off`, egui's events and the logo's popup; `discmenu`
//! off macOS) need no check of theirs the app active, so they run on a locked screen too. They take the focus where a
//! step closes the window (`unsaved`'s Cmd/Ctrl+W, and Ctrl+Q off macOS: the quit trigger activates the app and focuses
//! the window, as `askclose=` does). The cases through macOS's bar (the stage-3 cases above, `menuextras`'s bar window,
//! whose items all show something, and on macOS `discmenu`, whose `menu=` performs the bar's Disconnect: it shows
//! something, so it needs no key window and runs on a locked screen too) take the focus at each `menu=`, `menudump=`
//! and `keys=` (the hook activates the app as a click would, and says whether the window is key, else whether the app
//! is active); a check that needs the window key (an item on the window's content, a key its view gets) is not reached
//! when the screen shows nothing or the app was not activated (another app stays in front: macOS's cooperative
//! activation), the case saying why and stopping there; the app active without the window key fails. Their keys are a
//! US layout's (`menu::mac::cg_key`'s codes, and the dump's keys as the table writes them): with another keyboard
//! layout (the window says its id, `x5desk: menu: layout <id>`; US and ABC are taken) they are not reached either.
//!
//! Stage 7b's cases press the window's buttons by name (the hook's `press=`) and read what its agents' parts say on
//! stderr, as drawn (`x5desk: activity: head: …`, `camera: wait: …`, `capture: agent: …`, `library: note: …`):
//! - `head`: Activity's Agents header while the window hosts (its line with the agents counted, Pause, Stop agents'
//!   jobs, the lasting stop, the recent calls, Show log, in that order; no memory note, its kept files its own); a
//!   call with a marker password in its arguments shown scrubbed and the marker nowhere in the window's output (R6);
//!   Pause refuses the agent's export in Pause's words, Resume lets it on, neither writes the tiers file or the
//!   window's config; Show log names the agents' log.
//! - `headstop`: Stop agents' jobs asks first, listing an agent's export, recording and slow download, the menus' keys
//!   held meanwhile; Cancel leaves them; Stop pauses agents (said before the rest), cancels the export and the
//!   download, stops the recording (its clip on the card), and writes neither the tiers file nor the window's config.
//! - `headtake`: a headless host's export makes the window wait: the header says what for, with Take over now
//!   (Settings' line too, `cardtake`); pressed, the export ends with `host::TOOK` and the window hosts.
//! - `headretry`: the endpoint's dir missing, the window cannot host, with Retry (header and `cardretry`); nothing
//!   asks again by itself; once the dir is made, Retry hosts.
//! - `headmem`: the agents' kept files held by another process (the test): the header's memory note.
//! - `headshot`: a screenshot of the header, paused and with a call (`X5DESK_SHOT`, gated by `shotgate=`).
//! - `disc`: with an agent's recording on the window's camera Disconnect asks, the menus' keys held meanwhile; Cancel
//!   leaves it recording and connected; Stop it and disconnect pauses agents (said before the stop), stops the
//!   recording (its clip on the card), then disconnects; without one (`disc-none`) Disconnect asks nothing, and the
//!   camera's own question (Sync time…) holds the menus' keys while it shows, not once Escape answered it; over a
//!   recording opened meanwhile (`uopen=`) it holds the Viewer's Space and → too.
//! - `discmenu`: the menus' Disconnect (`menu=`; on macOS the bar's item) on the Library, the agent's recording begun
//!   after the window left the Camera place, asks all the same; Cancel leaves it recording; after the agent's own stop
//!   it disconnects at once.
//! - `discend`: the question withdrawn once the agent's own stop ended the recording: the Disconnect goes as without
//!   one, agents not paused.
//! - `discshot`: a screenshot of the Disconnect question; the screenshot's close asks nothing.
//! - `waittext`: a headless host records, so the window waits without the camera: the Camera place says so and what
//!   for, its time drawn for each of the window's asks but the latest, with no input, until the window took over.
//! - `photo`: the Capture screen says an agent is taking a photo while its shutter's answer is slow (`mslow=`).
//! - `cardnote`: a card mounted at the start (`mount=`) that the camera worker shows by itself has no note, without
//!   hosting and without a camera (`cardmount`: no `msim=`, no USB bus) and while hosting; an agent's `card_open` of
//!   the simulated camera's card: the Library's note, Back to the camera.
//!
//! Stage 8b's cases drive the window's Viewer through the player tier (its tiers file with `player`):
//! - `player`: an agent's `open_file` keeps the window's place (on Settings: no `tab:` line), the Viewer says "Opened
//!   by an agent" once shown (the rail's Library pressed, `press=rail-library`); `seek` and `view_frame` (JPEGs that
//!   differ between two times and two `set_view`s, on synth300 patterned), `play`, `pause`; the user's own open
//!   (`uopen=`) clears the label; the recents hold no agent's open; closed, a headless host answers "needs x5desk's
//!   window".
//! - `playermin`: minimised (`min=`), `open_file` and `view_frame` work (the picture, turned by `set_view`) and the
//!   window stays minimised; `play` refused.
//! - `playerlib`: on the Library's browser, `open_file` keeps the place and shows the Viewer with its label; the
//!   user's own open of that file makes it theirs (recents, label gone); a photo the user opens is none for agents.
//! - `playerout`: a live output streams the Viewer (`rtmp=`): `open_file` and `seek` refused saying so, `view_frame`
//!   draws the user's file.
//!
//! Not libtest (`harness = false`), as the Syphon test: the cases run one after another (each opens the GPU: a window
//! and a render worker), and where no display exists (no GUI session on macOS, no `DISPLAY` on Linux) it says so and
//! passes. It reads libtest's arguments as one test named `window` would ([`wanted`]); `X5_WINDOW_CASES=<name>,…` runs
//! those cases only. Only checks that the app becomes active can go unreached here, as a locked screen or a sleeping
//! display keeps it behind (macOS's `quitmin` and `quithand`, [`reached`]; `quithand` also where macOS's cooperative
//! activation refuses the app's own quit event, [`reached_or`]), and the checks through macOS's bar that need the
//! window key ([`keyed_check`]): the case goes on (the bar's stops there) and then says `window: <name>: NOT REACHED in
//! <s> s: <why>` instead of passing, and the run's last line is `window: done in <s> s; NOT REACHED: <name> (<why>)`
//! instead of `window: passed in <s> s`; cargo still passes.
//!
//! Stage 9's opt-in run on a real X5 over USB is `window/x5.rs` (module `unix::x5`, its own file): with
//! `X5_CAMERA_WINDOW=<scratch dir>` only its cases run (`X5_WINDOW_CASES` narrows them; arguments, a missing display or
//! a case list naming anything but its cases, which would leave them out, fail it); without it they run on the
//! simulated camera only when `X5_WINDOW_CASES` names them (`x5`: all, its dry run; a name `x5…` that is none of them
//! fails), never in the default run. Its rules (`x5::checks`) are checked first on every run, a display or not.

fn main() {
    let real = std::env::var_os("X5_CAMERA_WINDOW").is_some();
    match go(std::env::args().skip(1).collect(), real) {
        Ok(true) => {}
        Ok(false) => return,
        Err(e) => panic!("{e}"),
    }
    #[cfg(not(unix))]
    {
        assert!(
            !real,
            "X5_CAMERA_WINDOW is set, but the window hosts agents on unix only"
        );
        println!("window: unix only (the window hosts agents on unix)");
    }
    #[cfg(unix)]
    unix::main()
}

/// Whether to run with libtest's arguments `a` ([`wanted`]); with `X5_CAMERA_WINDOW` set (`real`) arguments that leave
/// the test out (a filter, `--skip`, `--ignored`; `--list` only lists) are refused: the opt-in run on a real X5 must
/// not pass having run nothing.
fn go(a: Vec<String>, real: bool) -> Result<bool, String> {
    let list = a.iter().any(|x| x == "--list");
    match wanted(a) {
        false if real && !list => Err(
            "X5_CAMERA_WINDOW is set, but libtest's arguments leave out the test `window`: name its cases with \
             X5_WINDOW_CASES instead"
                .into(),
        ),
        w => Ok(w),
    }
}

/// Whether libtest's arguments `a` run a test named `window`: not with a filter it doesn't hold (`--exact`: isn't),
/// one it holds after `--skip`, or `--ignored`; `--list` answered as libtest does (none with `--ignored`), not run.
fn wanted(a: Vec<String>) -> bool {
    let exact = a.iter().any(|x| x == "--exact");
    let hit = |f: &str| {
        if exact {
            f == "window"
        } else {
            "window".contains(f)
        }
    };
    let (mut free, mut skip, mut list, mut ignored) = (vec![], vec![], false, false);
    let mut it = a.iter();
    while let Some(x) = it.next() {
        match x.as_str() {
            "--list" => list = true,
            "--ignored" => ignored = true,
            "--skip" => skip.extend(it.next()),
            // libtest's options that take a value
            "--test-threads" | "--logfile" | "--format" | "--color" | "--shuffle-seed" | "-Z" => {
                it.next();
            }
            x if x.starts_with('-') => {}
            x => free.push(x),
        }
    }
    let run = !ignored
        && (free.is_empty() || free.iter().any(|f| hit(f)))
        && !skip.iter().any(|s| hit(s));
    if list {
        if run {
            println!("window: test");
        }
        return false;
    }
    run
}

// its modules in `tests/window/` (the real-X5 run, `x5`)
#[cfg(unix)]
#[path = "window"]
mod unix {
    /// The real-X5 run (`X5_CAMERA_WINDOW`) and its dry run on the simulated camera, in a file of its own.
    mod x5;

    use child::Only;
    use serde_json::{Value, json};
    use std::{
        io::{BufRead, BufReader, Read, Write},
        os::unix::fs::{MetadataExt, PermissionsExt},
        path::{Path, PathBuf},
        process::{Child, ChildStdin, Command, Stdio},
        sync::{Arc, Mutex, mpsc},
        time::{Duration, Instant},
    };

    /// The bound the window's end has (`mcp::window::END`), with the exit's own wait (`ENDING`, 5 s) after it.
    const END: Duration = Duration::from_secs(7 + 5 + 3);

    /// The descriptor `proxygpu`'s headless host inherits a pipe's write end at, without CLOEXEC.
    const INHERITED: i32 = 47;

    pub fn main() {
        // the real-X5 run's own rules (what is the run's to delete, the camera's starting state, its tools, the
        // summary): no window, no camera
        x5::checks();
        if let Some(why) = no_display() {
            // the opt-in run on a real X5 fails here: it must not pass having run nothing
            assert!(
                std::env::var_os("X5_CAMERA_WINDOW").is_none(),
                "X5_CAMERA_WINDOW is set, but no window can open here: {why}"
            );
            println!("window: skipped: {why}");
            return;
        }
        let t0 = Instant::now();
        // `X5_WINDOW_CASES=<name>,…`: those cases only
        let only = std::env::var("X5_WINDOW_CASES").ok();
        // `X5_CAMERA_WINDOW=<scratch dir>`: the real-X5 run's cases alone, on the X5 over USB (narrowed by the above)
        let real = std::env::var_os("X5_CAMERA_WINDOW");
        // a name the real-X5 run has not (with it set, any but its own; without, an `x5…` typo) fails at once
        if let Some(e) = x5::unknown(only.as_deref(), real.is_some()) {
            panic!("{e}")
        }
        if let Some(d) = real {
            x5::run(x5::Cam::Real, Some(PathBuf::from(d)), only.as_deref());
            return;
        }
        let want = |n: &str| only.as_deref().is_none_or(|o| o.split(',').any(|x| x == n));
        // the cases not reached here, with why: named in the run's last line too
        let mut not = vec![];
        for (name, f) in [
            ("hosts", hosts as fn()),
            ("takeover", takeover),
            ("sigterm", sigterm),
            ("split", split),
            ("splitkept", split_kept),
            ("activity", activity),
            ("actown", act_own),
            ("actswitch", act_switch),
            ("card", card),
            ("second", second),
            ("noep", noep),
            ("uses", uses),
            ("encoding", encoding),
            ("tiers", tiers),
            ("lost", lost),
            ("proxygpu", proxy_gpu),
            ("noexec", no_exec),
            ("switch", switch),
            ("natural", natural),
            ("takenow", take_now),
            ("takeearly", take_early),
            ("records", records),
            ("lease", lease),
            ("force", force),
            ("kill", kill),
            ("quit", quit),
            ("quitrec", quit_rec),
            ("quitexp", quit_exp),
            ("noquit", no_quit),
            ("quitshot", quit_shot),
            ("quitcl", quit_client),
            ("quitrtmp", quit_rtmp),
            ("hidden", hidden),
            ("hiddenwd", hidden_wait),
            ("reroute", reroute),
            ("quitmin", quit_min),
            ("minidle", min_idle),
            ("quithand", quit_hand),
            ("unsaved", unsaved),
            ("unsavedbar", unsaved_bar),
            ("menukeys", menu_keys),
            ("popup", popup),
            ("menushutter", menu_shutter),
            ("menushutterbar", menu_shutter_bar),
            ("menubar", menu_bar),
            ("menuplaces", menu_places),
            ("menutext", menu_text),
            ("menuedit", menu_edit),
            ("menumin", menu_min),
            ("menumodal", menu_modal),
            ("menugb", menu_gb),
            ("menuextras", menu_extras),
            ("head", head),
            ("headstop", head_stop),
            ("headtake", head_take),
            ("headretry", head_retry),
            ("headmem", head_memory),
            ("headshot", head_shot),
            ("disc", disc),
            ("discmenu", disc_menu),
            ("discagain", disc_again),
            ("discend", disc_end),
            ("discshot", disc_shot),
            ("waittext", wait_text),
            ("photo", photo),
            ("deleting", deleting),
            ("cardnote", card_note),
            ("player", player),
            ("playermin", player_min),
            ("playerlib", player_lib),
            ("playerout", player_out),
        ] {
            if !want(name) {
                continue;
            }
            let t = Instant::now();
            f();
            let s = t.elapsed().as_secs_f64();
            let why = std::mem::take(&mut *UNREACHED.lock().unwrap()).join("; ");
            match why.is_empty() {
                false => {
                    println!("window: {name}: NOT REACHED in {s:.1} s: {why}");
                    not.push(format!("{name} ({why})"))
                }
                true => println!("window: {name}: passed in {s:.1} s"),
            }
        }
        // the real-X5 run's dry run on the simulated camera: only when `X5_WINDOW_CASES` names its cases
        if x5::named(only.as_deref()) {
            x5::run(x5::Cam::Sim, None, only.as_deref());
        }
        // a run with a check not reached did not pass whole: its last line says so (it still does not fail)
        let s = t0.elapsed().as_secs_f64();
        match not.is_empty() {
            true => println!("window: passed in {s:.1} s"),
            false => println!("window: done in {s:.1} s; NOT REACHED: {}", not.join(", ")),
        }
    }

    /// Why the case running could not reach a check here, each part, said by the case loop instead of its passing.
    static UNREACHED: Mutex<Vec<String>> = Mutex::new(Vec::new());

    /// Whether what `what` says came out (`ok`); when it did not because the screen shows nothing ([`screen_off`]),
    /// "not reached" (said, the case going on, the case loop saying it instead of "passed"), else a failure with
    /// window `w`'s output. Only for what such a screen keeps from coming: the app becoming active (`quitmin`,
    /// `quithand`); AppKit minimises and restores, and the window draws, on a locked screen too (seen in S9d), so
    /// those are plain checks.
    #[cfg(target_os = "macos")]
    fn reached(ok: bool, what: &str, w: &Win) {
        if ok {
            return;
        }
        match screen_off() {
            Some(why) => {
                let why = format!("{why}: {what}");
                println!("  not reached: {why}");
                UNREACHED.lock().unwrap().push(why)
            }
            None => panic!("{what}:\n{}", w.out()),
        }
    }

    /// [`reached`] for a check that macOS's cooperative activation may also refuse on a screen that shows something:
    /// then "not reached" too, for `why` (said); never a failure there, so whether the app activates is a by-hand check
    /// (TODO.md: the Dock's real Quit, which macOS lets activate the app where the app's own quit event cannot).
    #[cfg(target_os = "macos")]
    fn reached_or(ok: bool, what: &str, w: &Win, why: &str) {
        if ok || screen_off().is_some() {
            return reached(ok, what, w);
        }
        let why = format!("{why}: {what}");
        println!("  not reached: {why}");
        UNREACHED.lock().unwrap().push(why)
    }

    /// The hook's file `p` written whole, by a rename (it reads and removes what it finds).
    fn put(p: &Path, b: &[u8]) {
        let tmp = p.with_extension("tmp");
        std::fs::write(&tmp, b).unwrap();
        std::fs::rename(&tmp, p).unwrap();
    }

    /// Which of the lines `v` the window's output `o` said last.
    #[cfg(target_os = "macos")]
    fn last_of<'a>(o: &str, v: &[&'a str]) -> Option<&'a str> {
        (v.iter().filter_map(|l| Some((o.rfind(l)?, *l))))
            .max()
            .map(|(_, l)| l)
    }

    /// What macOS's plain Quit's handler did to show the window, at each such quit in the output `o` (`x5desk: finder:
    /// quit: <what>`).
    #[cfg(target_os = "macos")]
    fn quits(o: &str) -> Vec<&str> {
        o.lines()
            .filter_map(|l| l.strip_prefix("x5desk: finder: quit: "))
            .collect()
    }

    /// Why the screen shows nothing now, if it does not (macOS): the session's screen locked
    /// (`CGSSessionScreenIsLocked` in `CGSessionCopyCurrentDictionary`), or the main display asleep.
    #[cfg(target_os = "macos")]
    fn screen_off() -> Option<&'static str> {
        use std::ffi::{c_char, c_void};
        #[link(name = "CoreGraphics", kind = "framework")]
        unsafe extern "C" {
            fn CGSessionCopyCurrentDictionary() -> *const c_void;
            fn CGMainDisplayID() -> u32;
            fn CGDisplayIsAsleep(display: u32) -> u32;
        }
        #[link(name = "CoreFoundation", kind = "framework")]
        unsafe extern "C" {
            fn CFRelease(cf: *const c_void);
            fn CFStringCreateWithCString(
                a: *const c_void,
                s: *const c_char,
                enc: u32,
            ) -> *const c_void;
            fn CFDictionaryGetValue(d: *const c_void, k: *const c_void) -> *const c_void;
            fn CFGetTypeID(cf: *const c_void) -> usize;
            fn CFBooleanGetTypeID() -> usize;
            fn CFBooleanGetValue(b: *const c_void) -> u8;
        }
        // SAFETY: the session's dictionary (owned, or null) and the key made here (owned, UTF-8: kCFStringEncodingUTF8)
        // are each released once; the value got is the dictionary's, read as a CFBoolean only if it is one
        let locked = unsafe {
            let d = CGSessionCopyCurrentDictionary();
            if d.is_null() {
                return Some("no GUI session");
            }
            let k = CFStringCreateWithCString(
                std::ptr::null(),
                c"CGSSessionScreenIsLocked".as_ptr(),
                0x0800_0100,
            );
            let v = if k.is_null() {
                k
            } else {
                CFDictionaryGetValue(d, k)
            };
            let l =
                !v.is_null() && CFGetTypeID(v) == CFBooleanGetTypeID() && CFBooleanGetValue(v) != 0;
            if !k.is_null() {
                CFRelease(k)
            }
            CFRelease(d);
            l
        };
        // SAFETY: plain functions of a display's id
        let asleep = unsafe { CGDisplayIsAsleep(CGMainDisplayID()) != 0 };
        match (locked, asleep) {
            (true, _) => Some("the screen is locked"),
            (_, true) => Some("the display is asleep"),
            _ => None,
        }
    }

    /// Why no window can open here, if none can: macOS without a GUI session (`CGSessionCopyCurrentDictionary` gives
    /// none, as over ssh), Linux without `DISPLAY` (X11 or XWayland; the window runs with `WAYLAND_DISPLAY` removed).
    fn no_display() -> Option<String> {
        #[cfg(target_os = "macos")]
        {
            #[link(name = "CoreGraphics", kind = "framework")]
            unsafe extern "C" {
                fn CGSessionCopyCurrentDictionary() -> *const std::ffi::c_void;
            }
            #[link(name = "CoreFoundation", kind = "framework")]
            unsafe extern "C" {
                fn CFRelease(cf: *const std::ffi::c_void);
            }
            // SAFETY: the call takes nothing and returns an owned dictionary or null; a non-null one is released once
            let d = unsafe { CGSessionCopyCurrentDictionary() };
            if d.is_null() {
                return Some("no GUI session (not logged in at the console, or over ssh)".into());
            }
            // SAFETY: `d` is the owned, non-null dictionary the call above returned
            unsafe { CFRelease(d) };
            None
        }
        #[cfg(not(target_os = "macos"))]
        match std::env::var_os("DISPLAY").filter(|d| !d.is_empty()) {
            Some(_) => None,
            None => Some("no DISPLAY (X11 or XWayland)".into()),
        }
    }

    /// When the case began, for what it prints.
    fn secs(t: Instant) -> String {
        format!("{:.1} s", t.elapsed().as_secs_f64())
    }

    /// A case's temp dir: the dirs the processes take for home, config, cache, data, runtime and temp, the agents'
    /// and simulated camera's dir `d` (`agents=`, `msim=`, `mcp-sim-dir=`) and endpoints; removed when it drops.
    struct Tmp {
        t: PathBuf,
        d: PathBuf,
        /// left as it is when it drops (the real-X5 run's scratch dir, to look at afterwards)
        keep: bool,
    }

    impl Tmp {
        fn new(name: &str) -> Tmp {
            let t = std::env::temp_dir().join(format!("x5win-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&t);
            Tmp::at(t, false)
        }

        /// The case's dirs under `t`, an empty or new dir; removed when it drops unless `keep`.
        fn at(t: PathBuf, keep: bool) -> Tmp {
            for s in ["home", "cfg", "cache", "data", "tmp", "run", "d"] {
                std::fs::create_dir_all(t.join(s)).unwrap();
            }
            std::fs::set_permissions(t.join("run"), std::fs::Permissions::from_mode(0o700))
                .unwrap();
            let d = t.join("d");
            std::fs::write(d.join("mcp"), "tiers = read,local,camera\n").unwrap();
            let x = Tmp { t, d, keep };
            assert!(
                x.sock("e1").as_os_str().len() < 100,
                "{}: too long for sun_path",
                x.sock("e1").display()
            );
            x
        }

        /// An endpoint of the case.
        fn sock(&self, n: &str) -> PathBuf {
            self.t.join(format!("{n}.sock"))
        }

        /// `x5desk` with the case's dirs and endpoint `ep`; its `X5DESK_TEST` `test`.
        fn cmd(&self, ep: &Path, test: &str) -> Command {
            let mut c = Command::new(env!("CARGO_BIN_EXE_x5desk"));
            c.stdio_only()
                .env("X5DESK_MCP_ENDPOINT", ep)
                .env("X5DESK_TEST", test)
                .env("HOME", self.t.join("home"))
                .env("CFFIXED_USER_HOME", self.t.join("home"))
                .env("XDG_CONFIG_HOME", self.t.join("cfg"))
                .env("XDG_CACHE_HOME", self.t.join("cache"))
                .env("XDG_DATA_HOME", self.t.join("data"))
                .env("XDG_RUNTIME_DIR", self.t.join("run"))
                .env("TMPDIR", self.t.join("tmp"))
                .env("X5DESK_MCP_TIERS", "read,local,camera")
                .env_remove("X5DESK_SHOT")
                .env_remove("X5DESK_SHOT_AFTER")
                .env_remove("WAYLAND_DISPLAY")
                .env_remove("X5_CAMERA")
                .env_remove("X5_CAMERA_AGENT")
                .env_remove("X5_CAMERA_WINDOW")
                .env_remove("X5_CAMERA_WRITE")
                .env_remove("X5_CAMERA_ILOG")
                .env_remove("X5_OBS");
            c
        }

        /// The window on endpoint `ep`, its agents' dir `agents`, its camera the simulated one in `cam`, closed once
        /// `<agents>/close` exists; its stdout and stderr in `<t>/<name>.log`.
        fn window(&self, name: &str, ep: &Path, agents: &Path, cam: &Path) -> Win {
            self.window_with(name, ep, agents, cam, "")
        }

        /// [`Tmp::window`] with more of the hook's tokens (`more`, after a comma).
        fn window_with(&self, name: &str, ep: &Path, agents: &Path, cam: &Path, more: &str) -> Win {
            self.window_at(name, Some(ep), agents, cam, more, &[])
        }

        /// [`Tmp::window_with`] on endpoint `ep` (none: without `X5DESK_MCP_ENDPOINT`), the files `args` opened.
        fn window_at(
            &self,
            name: &str,
            ep: Option<&Path>,
            agents: &Path,
            cam: &Path,
            more: &str,
            args: &[&Path],
        ) -> Win {
            self.window_env(name, ep, agents, cam, more, args, &[])
        }

        /// [`Tmp::window_at`] with the environment's `env` too (`X5DESK_SHOT`).
        #[allow(clippy::too_many_arguments)]
        fn window_env(
            &self,
            name: &str,
            ep: Option<&Path>,
            agents: &Path,
            cam: &Path,
            more: &str,
            args: &[&Path],
            env: &[(&str, &std::ffi::OsStr)],
        ) -> Win {
            let test = format!(
                "agents={},msim={},close={}{more}",
                agents.display(),
                cam.display(),
                agents.join("close").display()
            );
            let log = self.t.join(format!("{name}.log"));
            let f = std::fs::File::create(&log).unwrap();
            let mut c = self.cmd(ep.unwrap_or(Path::new("")), &test);
            if ep.is_none() {
                c.env_remove("X5DESK_MCP_ENDPOINT");
            }
            let c = c
                .envs(env.iter().copied())
                .args(args)
                .stdin(Stdio::null())
                .stdout(f.try_clone().unwrap())
                .stderr(f)
                .spawn()
                .unwrap();
            println!("  window {name}: pid {}", c.id());
            Win {
                c,
                log,
                close: agents.join("close"),
            }
        }

        /// `x5desk mcp --sim` on endpoint `ep`, its simulated camera and kept files in `cam` (`mcp-sim-dir=`), a
        /// 2025-11-25 client unless `modern`.
        fn mcp(&self, ep: &Path, cam: &Path, modern: bool) -> Kid {
            self.mcp_with(ep, cam, modern, "")
        }

        /// [`Tmp::mcp`] with more of the hook's tokens (`more`, after a comma).
        fn mcp_with(&self, ep: &Path, cam: &Path, modern: bool, more: &str) -> Kid {
            let mut c = self.cmd(ep, &format!("mcp-sim-dir={}{more}", cam.display()));
            c.args(["mcp", "--sim"]);
            let mut k = Kid::spawn(c);
            k.modern = modern;
            if !modern {
                k.init();
            }
            k
        }

        /// A case's dir for a second window's agents' and camera dirs, its tiers file as `d`'s.
        fn dir(&self, n: &str) -> PathBuf {
            let d = self.t.join(n);
            std::fs::create_dir_all(&d).unwrap();
            std::fs::write(d.join("mcp"), "tiers = read,local,camera\n").unwrap();
            d
        }

        /// Sockets under the case's dirs.
        fn sockets(&self) -> Vec<PathBuf> {
            fn walk(d: &Path, v: &mut Vec<PathBuf>) {
                for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
                    let (p, t) = (e.path(), e.file_type().unwrap());
                    if t.is_dir() {
                        walk(&p, v)
                    } else if std::os::unix::fs::FileTypeExt::is_socket(&t) {
                        v.push(p)
                    }
                }
            }
            let mut v = vec![];
            walk(&self.t, &mut v);
            v
        }

        /// Files under the home, config, data and cache dirs that a download, an export or an agents' host makes (the
        /// window's Library and Exports folders; a host's kept files, which are the agents' dir's).
        fn media(&self) -> Vec<PathBuf> {
            fn walk(d: &Path, v: &mut Vec<PathBuf>) {
                for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
                    let p = e.path();
                    let n = e.file_name().to_string_lossy().to_string();
                    let ext = ["insv", "insp", "lrv", "jpg", "mp4", "part", "todo"];
                    let kept = ["mcp-jobs", "mcp-downloads", "mcp-renders"];
                    if p.is_dir() {
                        walk(&p, v)
                    } else if (p.extension().and_then(|e| e.to_str()))
                        .is_some_and(|e| ext.contains(&e))
                        || kept.iter().any(|k| n.starts_with(k))
                    {
                        v.push(p)
                    }
                }
            }
            let mut v = vec![];
            for s in ["home", "cfg", "data", "cache"] {
                walk(&self.t.join(s), &mut v);
            }
            v
        }
    }

    impl Drop for Tmp {
        fn drop(&mut self) {
            if !self.keep {
                let _ = std::fs::remove_dir_all(&self.t);
            }
        }
    }

    /// The window process: killed and reaped when it drops (also when a check fails); its output in `log`.
    struct Win {
        c: Child,
        log: PathBuf,
        close: PathBuf,
    }

    impl Win {
        fn pid(&self) -> u32 {
            self.c.id()
        }

        fn out(&self) -> String {
            std::fs::read_to_string(&self.log).unwrap_or_default()
        }

        /// Its output once it holds `s` (up to `secs`).
        fn said(&self, s: &str, secs: f64) -> String {
            let end = Instant::now() + Duration::from_secs_f64(secs);
            loop {
                let o = self.out();
                if o.contains(s) {
                    return o;
                }
                assert!(
                    Instant::now() < end,
                    "no {s:?} in the window's output:\n{o}"
                );
                std::thread::sleep(Duration::from_millis(50))
            }
        }

        fn alive(&mut self) -> bool {
            self.c.try_wait().unwrap().is_none()
        }

        /// Closed by the hook (`close=`): its exit status within `END`; the file gone again (for a window started next
        /// on the dir).
        fn close(&mut self) -> std::process::ExitStatus {
            std::fs::write(&self.close, b"").unwrap();
            let s = self.wait(END);
            let _ = std::fs::remove_file(&self.close);
            s
        }

        fn wait(&mut self, d: Duration) -> std::process::ExitStatus {
            let end = Instant::now() + d;
            loop {
                if let Some(s) = self.c.try_wait().unwrap() {
                    return s;
                }
                assert!(
                    Instant::now() < end,
                    "the window still runs:\n{}",
                    self.out()
                );
                std::thread::sleep(Duration::from_millis(50))
            }
        }
    }

    impl Drop for Win {
        fn drop(&mut self) {
            let _ = self.c.kill();
            let _ = self.c.wait();
            // a check failed: what it said
            if std::thread::panicking() {
                println!("--- window {} ---\n{}", self.pid(), self.out());
            }
        }
    }

    /// A running `x5desk mcp`: killed and reaped when it drops.
    struct Kid {
        c: Child,
        stdin: Option<ChildStdin>,
        out: mpsc::Receiver<String>,
        err: Arc<Mutex<String>>,
        /// stderr read to its end
        eof: Arc<std::sync::atomic::AtomicBool>,
        next: u64,
        /// a 2026-07-28 client: no handshake, its version and capabilities in every request's `_meta`
        modern: bool,
        /// the notifications it was sent, as [`Kid::answer`] passed them
        notes: Vec<Value>,
        /// what each tool call must pass before it is sent (the real-X5 run's `x5::allowed`): a refusal panics
        guard: Option<Guard>,
    }

    /// A tool call's check before it is sent: its name and arguments.
    type Guard = Arc<dyn Fn(&str, &Value) -> Result<(), String> + Send + Sync>;

    impl Drop for Kid {
        fn drop(&mut self) {
            let _ = self.c.kill();
            let _ = self.c.wait();
        }
    }

    impl Kid {
        fn spawn(mut c: Command) -> Kid {
            c.stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            let mut c = c.spawn().unwrap();
            let (tx, out) = mpsc::channel();
            let o = c.stdout.take().unwrap();
            std::thread::spawn(move || {
                for l in BufReader::new(o).lines() {
                    let Ok(l) = l else { break };
                    let _ = tx.send(l);
                }
            });
            let err = Arc::new(Mutex::new(String::new()));
            let eof = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let (mut e, ee, end) = (c.stderr.take().unwrap(), err.clone(), eof.clone());
            std::thread::spawn(move || {
                let mut b = [0; 4096];
                while let Ok(n @ 1..) = e.read(&mut b) {
                    ee.lock()
                        .unwrap()
                        .push_str(&String::from_utf8_lossy(&b[..n]));
                }
                end.store(true, std::sync::atomic::Ordering::Release);
            });
            Kid {
                stdin: c.stdin.take(),
                c,
                out,
                err,
                eof,
                next: 0,
                modern: false,
                notes: vec![],
                guard: None,
            }
        }

        fn pid(&self) -> u32 {
            self.c.id()
        }

        fn stderr(&self) -> String {
            self.err.lock().unwrap().clone()
        }

        fn request(&mut self, method: &str, mut params: Value) -> u64 {
            if let (Some(g), "tools/call") = (&self.guard, method) {
                let n = params["name"].as_str().unwrap_or_default();
                if let Err(e) = g(n, &params["arguments"]) {
                    panic!("not sent: {e}")
                }
            }
            self.next += 1;
            let id = self.next;
            if self.modern {
                params["_meta"] = json!({
                    "io.modelcontextprotocol/protocolVersion": "2026-07-28",
                    "io.modelcontextprotocol/clientCapabilities": {},
                    "io.modelcontextprotocol/clientInfo": { "name": "x5desk-test", "version": "1" },
                });
            }
            let v = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
            let i = self.stdin.as_mut().unwrap();
            writeln!(i, "{v}").unwrap();
            i.flush().unwrap();
            id
        }

        /// The answer to request `id` within `secs`, notifications skipped.
        fn answer(&mut self, id: u64, secs: u64) -> Value {
            let end = Instant::now() + Duration::from_secs(secs);
            loop {
                let left = end.saturating_duration_since(Instant::now());
                let l = (self.out.recv_timeout(left)).unwrap_or_else(|e| {
                    panic!("no answer to {id}: {e}; stderr:\n{}", self.stderr())
                });
                let v: Value = serde_json::from_str(&l).unwrap();
                if v["id"] == id {
                    return v;
                }
                if v.get("id").is_none() {
                    self.notes.push(v)
                }
            }
        }

        fn init(&mut self) {
            let p = json!({
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": { "name": "x5desk-test", "version": "1" },
            });
            let id = self.request("initialize", p);
            let r = self.answer(id, 60);
            assert_eq!(r["result"]["protocolVersion"], "2025-11-25", "{r}");
            let i = self.stdin.as_mut().unwrap();
            writeln!(
                i,
                "{}",
                json!({ "jsonrpc": "2.0", "method": "notifications/initialized" })
            )
            .unwrap();
            i.flush().unwrap();
        }

        /// A tool call's answer within `secs`: a result or an error.
        fn call_in(&mut self, name: &str, args: Value, secs: u64) -> Value {
            let id = self.request("tools/call", json!({ "name": name, "arguments": args }));
            self.answer(id, secs)
        }

        fn call(&mut self, name: &str, args: Value) -> Value {
            self.call_in(name, args, 30)
        }

        /// A tool call's JSON (a done still's from its first text block), which must succeed.
        fn ok(&mut self, name: &str, args: Value) -> Value {
            self.ok_in(name, args, 30)
        }

        /// [`Kid::ok`] answered within `secs`.
        fn ok_in(&mut self, name: &str, args: Value, secs: u64) -> Value {
            let r = self.call_in(name, args, secs);
            assert_eq!(r["result"]["isError"], false, "{name}: {r}");
            data(&r)
        }

        /// `status` once its host is of kind `kind` (calls meeting a host's end, -32603, tried again; up to `secs`).
        fn kind(&mut self, kind: &str, secs: f64) -> Value {
            let end = Instant::now() + Duration::from_secs_f64(secs);
            loop {
                let r = self.call("status", json!({}));
                if let Some(e) = r.get("error") {
                    assert_eq!(e["code"], -32603, "{r}");
                } else {
                    let s = &r["result"]["structuredContent"];
                    if s["host"]["kind"] == kind {
                        let v = if self.modern {
                            "2026-07-28"
                        } else {
                            "2025-11-25"
                        };
                        assert_eq!(s["protocol"], v, "{s}");
                        return s.clone();
                    }
                }
                assert!(
                    Instant::now() < end,
                    "no {kind} host: {r}; stderr:\n{}",
                    self.stderr()
                );
                std::thread::sleep(Duration::from_millis(100));
            }
        }

        /// Job `job`'s state once `f` holds (looked at every 100 ms, up to `secs`).
        fn until(&mut self, job: &Value, secs: u64, f: impl Fn(&Value) -> bool) -> Value {
            let end = Instant::now() + Duration::from_secs(secs);
            loop {
                let v = self.ok("job_status", json!({ "job": job }));
                if f(&v) {
                    return v;
                }
                assert!(Instant::now() < end, "{v}; stderr:\n{}", self.stderr());
                std::thread::sleep(Duration::from_millis(100));
            }
        }

        /// stdin's end: its exit status within 20 s.
        fn close(&mut self) -> std::process::ExitStatus {
            drop(self.stdin.take());
            self.exit()
        }

        /// Its exit status within 20 s.
        fn exit(&mut self) -> std::process::ExitStatus {
            let end = Instant::now() + Duration::from_secs(20);
            loop {
                if let Some(s) = self.c.try_wait().unwrap() {
                    return s;
                }
                assert!(
                    Instant::now() < end,
                    "still running; stderr:\n{}",
                    self.stderr()
                );
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }

    /// A tool result's JSON: its structured content, else (a done still) its first text block.
    fn data(r: &Value) -> Value {
        match &r["result"]["structuredContent"] {
            Value::Null => {
                serde_json::from_str(r["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
            }
            s => s.clone(),
        }
    }

    /// Lines `<pid> <what>` of the simulated camera's log in `cam` for process `pid`.
    fn camlog(cam: &Path, pid: u32, what: &str) -> usize {
        let l = std::fs::read_to_string(cam.join("camera.log")).unwrap_or_default();
        l.lines().filter(|l| *l == format!("{pid} {what}")).count()
    }

    /// Whether another process holds the simulated camera in `cam` (its `usb.lock`).
    fn locked(cam: &Path) -> bool {
        let f = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(cam.join("usb.lock"))
            .unwrap();
        matches!(f.try_lock(), Err(std::fs::TryLockError::WouldBlock))
    }

    /// A socket file's identity: inode and change time (an inode freed and taken again has another).
    fn sock(p: &Path) -> Option<(u64, i64, i64)> {
        let m = std::fs::symlink_metadata(p).ok()?;
        Some((m.ino(), m.ctime(), m.ctime_nsec()))
    }

    /// The tools a client lists.
    fn tools(k: &mut Kid) -> Vec<String> {
        let id = k.request("tools/list", json!({}));
        let r = k.answer(id, 30);
        (r["result"]["tools"]
            .as_array()
            .unwrap_or_else(|| panic!("{r}"))
            .iter())
        .map(|t| t["name"].as_str().unwrap().to_string())
        .collect()
    }

    /// Once `f` holds (looked at every 50 ms, up to `secs`).
    fn until(secs: f64, mut f: impl FnMut() -> bool) -> bool {
        let end = Instant::now() + Duration::from_secs_f64(secs);
        loop {
            if f() {
                return true;
            }
            if Instant::now() >= end {
                return false;
            }
            std::thread::sleep(Duration::from_millis(50))
        }
    }

    /// Whether process `pid` is gone (or a zombie of another's).
    fn gone(pid: u32) -> bool {
        // SAFETY: kill(2) with signal 0 only checks that the process exists
        let r = unsafe { libc::kill(pid as i32, 0) };
        r != 0 || ppid(pid).is_none()
    }

    /// Process `pid`'s parent, by `ps`.
    fn ppid(pid: u32) -> Option<u32> {
        let o = Command::new("ps")
            .stdio_only()
            .args(["-o", "ppid=", "-o", "stat=", "-p", &pid.to_string()])
            .output()
            .ok()?;
        let s = String::from_utf8_lossy(&o.stdout).to_string();
        let mut w = s.split_whitespace();
        let p = w.next()?.parse().ok()?;
        // a zombie: gone as far as these tests go
        (!w.next().is_some_and(|x| x.starts_with('Z'))).then_some(p)
    }

    /// Process `pid`'s resident memory, MB, by `ps`.
    fn rss(pid: u32) -> f64 {
        let o = Command::new("ps")
            .stdio_only()
            .args(["-o", "rss=", "-p", &pid.to_string()])
            .output()
            .unwrap();
        let k: f64 = String::from_utf8_lossy(&o.stdout)
            .trim()
            .parse()
            .unwrap_or(0.0);
        k / 1024.0
    }

    /// The GPU devices process `pid` holds open: on macOS its IOKit user clients of a GPU (`ioreg`: the Apple GPU's
    /// `AGXDeviceUserClient`, an Intel or AMD one's `IOAccel…`), each a Metal device it opened; on Linux its open DRM
    /// render nodes and NVIDIA device files (a Vulkan device keeps one open).
    fn devices(pid: u32) -> usize {
        #[cfg(target_os = "macos")]
        {
            let o = Command::new("ioreg")
                .stdio_only()
                .args(["-r", "-c", "IOUserClient", "-d", "1", "-l", "-w0"])
                .output()
                .unwrap();
            let (me, mut class, mut n) = (format!("\"pid {pid}, "), "", 0);
            let s = String::from_utf8_lossy(&o.stdout).to_string();
            for l in s.lines() {
                if let Some(c) = l.split("<class ").nth(1) {
                    class = c.split(',').next().unwrap_or("");
                } else if l.contains("\"IOUserClientCreator\"")
                    && l.contains(&me)
                    && (class.starts_with("AGX") || class.starts_with("IOAccel"))
                {
                    n += 1
                }
            }
            n
        }
        #[cfg(not(target_os = "macos"))]
        {
            let fds = std::fs::read_dir(format!("/proc/{pid}/fd"))
                .into_iter()
                .flatten();
            fds.flatten()
                .filter_map(|e| std::fs::read_link(e.path()).ok())
                .filter(|p| {
                    p.starts_with("/dev/dri") || p.to_string_lossy().starts_with("/dev/nvidia")
                })
                .count()
        }
    }

    /// Whether the device checks apply, `n` devices open after a render: always on macOS; on Linux a software Vulkan
    /// (lavapipe under Xvfb or in a VM) opens no device file, so they are skipped there (said).
    fn device_checks(n: usize) -> bool {
        let on = n > 0 || cfg!(target_os = "macos");
        if !on {
            println!("  device check skipped: no GPU device file (software Vulkan)");
        }
        on
    }

    /// What `footprint` says of process `pid` (macOS): its footprint, and its GPU memory (`IOAccelerator`, dirty).
    fn footprint(pid: u32) -> String {
        if !cfg!(target_os = "macos") {
            return format!("RSS {:.0} MB", rss(pid));
        }
        let o = Command::new("footprint")
            .stdio_only()
            .args(["-p", &pid.to_string()])
            .output();
        let s = o
            .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
            .unwrap_or_default();
        let total = s
            .lines()
            .find_map(|l| l.split("Footprint: ").nth(1))
            .unwrap_or("?");
        let total = total.split(" (").next().unwrap_or(total).to_string();
        let gpu = s.lines().find(|l| l.trim_end().ends_with("IOAccelerator"));
        let gpu = gpu.map_or("none".into(), |l| {
            l.split_whitespace().take(2).collect::<Vec<_>>().join(" ")
        });
        format!("footprint {total}, IOAccelerator {gpu} dirty")
    }

    /// Process `pid`'s command line, by `ps`.
    fn args(pid: u32) -> String {
        let o = Command::new("ps")
            .stdio_only()
            .args(["-o", "args=", "-p", &pid.to_string()])
            .output()
            .unwrap();
        String::from_utf8_lossy(&o.stdout).trim().to_string()
    }

    /// The first GPU `x5desk --gpu list` names.
    fn first_gpu(t: &Tmp) -> String {
        let o = (t.cmd(Path::new(""), "").args(["--gpu", "list"]).output()).unwrap();
        let s = String::from_utf8_lossy(&o.stdout).to_string();
        let l = s.lines().find_map(|l| l.trim_start().strip_prefix("0: "));
        let l = l.unwrap_or_else(|| panic!("no GPU listed: {s}"));
        // the name alone: where the driver reports itself (Vulkan) its name and version follow, Metal reports none
        let l = l.split(';').next().unwrap();
        l.split(", driver ").next().unwrap().trim().to_string()
    }

    /// An agent's export of `src` (pano57) through `k`, once it made 3 frames: its job.
    fn exporting(k: &mut Kid, src: &Path) -> Value {
        let x = json!({ "path": src, "preset": "pano57", "raft": false, "stabilisation": "off" });
        let r = k.call_in("export", x, 120);
        assert_eq!(r["result"]["isError"], false, "{r}");
        let j = data(&r)["job"].clone();
        k.until(&j, 120, |v| {
            v["frames_done"].as_u64().is_some_and(|n| n >= 3)
        });
        j
    }

    /// The Library's downloaded list and the camera's download rows as the window said them at its end.
    fn library(o: &str) -> &str {
        let l = o
            .lines()
            .find(|l| l.starts_with("x5desk: library: downloaded "));
        l.unwrap_or_else(|| panic!("no library line:\n{o}"))
    }

    /// The pid of the render worker the host's log `log` names last.
    fn worker(log: &Path) -> Option<u32> {
        let l = std::fs::read_to_string(log).ok()?;
        let i = l.rfind("for agents started (pid ")?;
        let s = &l[i + "for agents started (pid ".len()..];
        s[..s.find(')')?].parse().ok()
    }

    /// The album item that holds file `name`: its key.
    fn key(k: &mut Kid, name: &str) -> Value {
        let l = k.ok("album_list", json!({ "limit": 500 }));
        (l["items"].as_array().unwrap().iter())
            .find(|i| i["files"].as_array().unwrap().iter().any(|x| x == name))
            .unwrap_or_else(|| panic!("no {name}: {l}"))["key"]
            .clone()
    }

    /// synth's recording, 300 frames of 256² a lens, in the agent folder (a read root of the agents' host).
    fn synth(d: &Path) -> PathBuf {
        let p = d.join("agent").join("synth300.insv");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        export::synth::insv(&p, 300, 256).unwrap();
        p
    }

    /// A shorter one, 72 frames, beside it: the window's own export of it takes some seconds.
    fn short(d: &Path) -> PathBuf {
        let p = d.join("agent").join("synth72.insv");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        export::synth::insv(&p, 72, 256).unwrap();
        p
    }

    /// A longer one, 1800 frames (a minute), beside it: an export of it outlasts a case.
    fn long(d: &Path) -> PathBuf {
        let p = d.join("agent").join("synth1800.insv");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        export::synth::insv(&p, 1800, 256).unwrap();
        p
    }

    /// The window hosts from its start: both clients' host is `window`, the window's own connect the only one with the
    /// clock, a download into the agent folder, a capture command, a still in its render worker; closed by the hook,
    /// the endpoint goes back to a front, the worker with the window.
    fn hosts() {
        let t = Tmp::new("hosts");
        let d = t.d.clone();
        let src = synth(&d);
        let ep = t.sock("e1");
        let mut w = t.window("hosts", &ep, &d, &d);
        let t0 = Instant::now();
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        println!("  bound in {}", secs(t0));
        let mut a = t.mcp(&ep, &d, false);
        let mut b = t.mcp(&ep, &d, true);
        let s = a.kind("window", 30.0);
        assert!(
            s["client"].as_str().unwrap().starts_with("endpoint "),
            "{s}"
        );
        b.kind("window", 10.0);
        println!("  hosting in {}", secs(t0));
        // the window's own connect, with the clock, before it served
        let c = a.ok("camera_status", json!({}));
        assert_eq!(c["connection"], "on", "{c}");
        assert_eq!(c["session"], "x5desk's window's", "{c}");
        let wp = w.pid();
        assert!(
            until(5.0, || camlog(&d, wp, "clock") == 1),
            "the window's clock"
        );
        assert_eq!(camlog(&d, wp, "connected"), 1);
        // a download over the window's lane, into the agent folder
        let n = "VID_20260116_152935_00_603.insv";
        let k = key(&mut a, n);
        let j = a.ok("album_download", json!({ "keys": [k] }));
        let r = a.ok("job_wait", json!({ "job": j["job"], "wait_s": 30 }));
        assert_eq!(r["state"], "done", "{r}");
        let files = r["files"].as_array().unwrap();
        assert!(!files.is_empty(), "{r}");
        for f in files {
            let p = PathBuf::from(f["path"].as_str().unwrap());
            assert!(p.starts_with(d.join("agent")), "{}", p.display());
            let n = p.file_name().unwrap().to_str().unwrap();
            let size = match n.rsplit_once('.').map(|x| x.1) {
                Some("insv" | "lrv") => 1_000_000,
                _ => 60_000,
            };
            assert_eq!(std::fs::read(&p).unwrap(), mcp::sim::bytes(n, size), "{n}");
        }
        // capture through the window's capture worker
        let m = b.ok("capture_mode", json!({ "mode": "VIDEO_NORMAL" }));
        println!("  capture_mode: {m}");
        let cs = b.ok("capture_status", json!({}));
        assert_eq!(cs["mode"]["name"], "VIDEO_NORMAL", "{cs}");
        // an agent's own session sets no clock
        let r = a.ok("camera_release", json!({}));
        assert_eq!(
            r["connection"], "off",
            "nothing of the window's uses it: {r}"
        );
        assert_eq!(a.ok("camera_connect", json!({}))["connection"], "on");
        let s = a.ok("camera_status", json!({}));
        assert_eq!(s["session"], "an agent's (camera_connect)", "{s}");
        assert_eq!(camlog(&d, wp, "connected"), 2);
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(
            camlog(&d, wp, "clock"),
            1,
            "an agent's connect sets no clock"
        );
        // a still in the window's render worker
        let st = json!({ "path": src, "output": 360, "width": 1920, "raft": false, "time_s": 1 });
        let r = a.call_in("render_still", st, 120);
        assert_eq!(r["result"]["isError"], false, "{r}");
        let v = data(&r);
        assert_eq!(v["state"], "done", "{v}");
        let log = d.join("mcp.log");
        let wk = worker(&log).unwrap_or_else(|| {
            panic!(
                "no worker in the log:\n{}",
                std::fs::read_to_string(&log).unwrap_or_default()
            )
        });
        assert_eq!(
            ppid(wk),
            Some(wp),
            "the render worker is the window's child"
        );
        let cmd = args(wk);
        assert!(cmd.contains("mcp render-worker"), "{cmd}");
        assert!(!cmd.contains("--gpu"), "no pick, none of its own: {cmd}");
        println!("  the worker: {cmd}");
        assert!(w.alive(), "the window lives:\n{}", w.out());
        let o = w.out();
        assert!(!o.contains("wgpu error") && !o.contains("panicked"), "{o}");
        let l = std::fs::read_to_string(&log).unwrap();
        assert!(
            l.contains("gpu-check: passed"),
            "the worker's own self-test: {l}"
        );
        println!("  still in worker {wk} by {}", secs(t0));
        // the window's Library and Exports untouched: no media under its home, no job of its Exports (each printed)
        assert_eq!(t.media(), Vec::<PathBuf>::new());
        assert!(!w.out().contains("x5desk export:"), "{}", w.out());
        // closed while an agent's export runs in the worker
        let j = exporting(&mut a, &src);
        let id = sock(&ep).expect("the window's socket");
        let t1 = Instant::now();
        let x = w.close();
        assert!(x.success(), "{x:?}:\n{}", w.out());
        let o = w.out();
        assert!(
            o.contains("x5desk: agents: the endpoint handed back in"),
            "{o}"
        );
        println!("  closed in {}", secs(t1));
        // the agent's download joined neither the Library's downloaded list nor the window's download rows
        let lib = library(&o);
        println!("  {lib}");
        assert!(lib.ends_with("downloaded []; download rows []"), "{lib}");
        assert!(gone(wk), "the render worker went with the window");
        // a front hosts headless within the hand-back's bound (7 s) and a little, on a socket of its own
        a.kind("headless", 20.0);
        let took = t1.elapsed();
        println!("  a front hosts {} after the close", secs(t1));
        assert!(took < Duration::from_secs(7 + 4), "{took:?}");
        b.kind("headless", 10.0);
        assert!(
            sock(&ep).is_some_and(|i| i != id),
            "the window's socket removed"
        );
        let v = a.ok("job_status", json!({ "job": j }));
        assert_eq!(
            (&v["state"], &v["note"]),
            (&json!("cancelled"), &json!("x5desk's window closed")),
            "{v}"
        );
        let part = PathBuf::from(format!("{}.part", v["path"].as_str().unwrap()));
        assert!(!part.exists(), "its .part settled: {}", part.display());
        assert!(!w.out().contains("x5desk export:"), "{}", w.out());
        assert!(a.close().success(), "{}", a.stderr());
        assert!(b.close().success(), "{}", b.stderr());
        assert_eq!(t.media(), Vec::<PathBuf>::new());
        let cfg: Vec<_> = std::fs::read_dir(t.t.join("cfg"))
            .unwrap()
            .flatten()
            .collect();
        assert!(
            (cfg.iter()).all(|e| !e.path().join("mcp-downloads").exists()),
            "no kept files in the config dir: {cfg:?}"
        );
    }

    /// The window starts while a headless host on the same dir hosts with the camera's session of an agent: it takes
    /// over, the headless front proxies to it, the window connects once (the clock set) and is never refused.
    fn takeover() {
        let t = Tmp::new("take");
        let d = t.d.clone();
        let ep = t.sock("e1");
        let mut a = t.mcp(&ep, &d, false);
        a.kind("headless", 30.0);
        assert_eq!(a.ok("camera_connect", json!({}))["connection"], "on");
        assert_eq!(
            camlog(&d, a.pid(), "clock"),
            0,
            "an agent's connect sets no clock"
        );
        let t0 = Instant::now();
        let mut w = t.window("take", &ep, &d, &d);
        let s = a.kind("window", 60.0);
        println!("  taken over in {}", secs(t0));
        assert!(
            s["client"].as_str().unwrap().starts_with("endpoint "),
            "proxied: {s}"
        );
        // said after the front's line, as before stage 6 (no device: no start again)
        let e = a.stderr();
        let (went, took) = (
            e.find("; electing again"),
            e.find("x5desk's window took over"),
        );
        assert!(went.is_some() && took.is_some() && went < took, "{e}");
        let wp = w.pid();
        assert!(
            until(10.0, || camlog(&d, wp, "clock") == 1),
            "the window's clock"
        );
        assert_eq!(
            camlog(&d, wp, "connected"),
            1,
            "one connect of the window's"
        );
        // it did not race the host: no refused connect of its own said (its auto-connect deferred); one refused a
        // moment after the yield, while the host's link let go of the claim, is tried again quietly
        let o = w.out();
        assert!(!o.contains("x5desk: camera: connect:"), "{o}");
        println!(
            "  refused claims of the window's: {}",
            camlog(&d, wp, "in use")
        );
        assert_eq!(camlog(&d, a.pid(), "clock"), 0);
        let c = a.ok("camera_status", json!({}));
        assert_eq!(
            (&c["connection"], &c["session"]),
            (&json!("on"), &json!("x5desk's window's")),
            "{c}"
        );
        assert!(w.close().success(), "{}", w.out());
        a.kind("headless", 20.0);
        assert!(a.close().success(), "{}", a.stderr());
    }

    /// SIGTERM to a hosting window (no `on_exit`: the crash path): a front finds its socket stale and hosts headless on
    /// the same dir, the export the window's worker ran settled as its host's leaving it, the worker gone, the
    /// simulated camera free for the new host.
    fn sigterm() {
        let t = Tmp::new("term");
        let d = t.d.clone();
        let src = synth(&d);
        let ep = t.sock("e1");
        let mut w = t.window("term", &ep, &d, &d);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let mut a = t.mcp(&ep, &d, false);
        a.kind("window", 30.0);
        let x = json!({ "path": src, "preset": "pano57", "raft": false, "stabilisation": "off" });
        let r = a.call_in("export", x, 120);
        assert_eq!(r["result"]["isError"], false, "{r}");
        let j = data(&r)["job"].clone();
        let at5 = |v: &Value| v["frames_done"].as_u64().is_some_and(|n| n >= 5);
        a.until(&j, 120, at5);
        let wk = worker(&d.join("mcp.log")).expect("the worker in the log");
        assert_eq!(ppid(wk), Some(w.pid()));
        // the window holds the simulated camera
        assert_eq!(camlog(&d, w.pid(), "connected"), 1);
        assert!(locked(&d), "usb.lock the window's");
        let mut b = t.mcp(&ep, &d, true);
        b.kind("window", 10.0);
        // SAFETY: kill(2) on the window this test started, not reaped yet
        assert_eq!(unsafe { libc::kill(w.pid() as i32, libc::SIGTERM) }, 0);
        let x = w.wait(Duration::from_secs(5));
        assert!(!x.success(), "{x:?}");
        let t0 = Instant::now();
        let sa = a.kind("headless", 20.0);
        println!("  a front hosts {} after the SIGTERM", secs(t0));
        let sb = b.kind("headless", 20.0);
        assert_eq!(sa["host"]["id"], sb["host"]["id"], "one host: {sa} {sb}");
        let v = a.ok("job_status", json!({ "job": j }));
        assert_eq!(
            (&v["state"], &v["note"]),
            (
                &json!("cancelled"),
                &json!("its host ended before it finished")
            ),
            "{v}"
        );
        let part = PathBuf::from(format!("{}.part", v["path"].as_str().unwrap()));
        assert!(!part.exists(), "its .part settled: {}", part.display());
        assert!(
            until(5.0, || gone(wk)),
            "the worker ended at its stdin's end"
        );
        assert_eq!(
            a.ok("camera_connect", json!({}))["connection"],
            "on",
            "usb.lock free"
        );
        assert_eq!(
            camlog(&d, a.pid(), "connected") + camlog(&d, b.pid(), "connected"),
            1
        );
        assert!(!w.out().contains("x5desk export:"), "{}", w.out());
        assert!(a.close().success(), "{}", a.stderr());
        assert!(b.close().success(), "{}", b.stderr());
    }

    /// Another `x5desk mcp` on another endpoint (another XDG_RUNTIME_DIR or XDG_CONFIG_HOME) holds the camera: the
    /// window bound its own, then its connect is refused as another process's claim, so it hosts no agents (its
    /// socket goes) and says why on stderr and in its host's log; a client of its endpoint hosts headless.
    fn split() {
        let t = Tmp::new("split");
        let d = t.d.clone();
        let (e1, e2) = (t.sock("e1"), t.sock("e2"));
        let mut h = t.mcp(&e2, &d, false);
        h.kind("headless", 30.0);
        assert_eq!(h.ok("camera_connect", json!({}))["connection"], "on");
        let wd = t.t.join("w");
        std::fs::create_dir_all(&wd).unwrap();
        std::fs::write(wd.join("mcp"), "tiers = read,local,camera\n").unwrap();
        let mut w = t.window("split", &e1, &wd, &d);
        let o = w.said(
            "x5desk: agents: the camera is in use by another process",
            60.0,
        );
        println!(
            "  {}",
            o.lines()
                .find(|l| l.contains("agents: the camera"))
                .unwrap()
        );
        assert!(until(10.0, || !e1.exists()), "no socket of the window's");
        let l = std::fs::read_to_string(wd.join("mcp.log")).unwrap();
        assert!(
            l.contains("x5desk's window does not host: the camera is in use"),
            "{l}"
        );
        assert!(camlog(&d, w.pid(), "in use") >= 1, "its connect refused");
        assert_eq!(camlog(&d, w.pid(), "connected"), 0);
        // its Camera pane's note, once: the quiet tries say nothing
        let n = |o: &str| {
            o.matches("x5desk: camera: connect: could not open interface")
                .count()
        };
        assert!(until(5.0, || n(&w.out()) == 1), "{}", w.out());
        // nobody hosts on the window's endpoint: a client there hosts itself
        let other = t.t.join("o");
        let mut c = t.mcp(&e1, &other, false);
        c.kind("headless", 30.0);
        assert!(w.alive());
        assert!(w.close().success(), "{}", w.out());
        assert!(c.close().success(), "{}", c.stderr());
        assert_eq!(
            h.ok("camera_status", json!({}))["connection"],
            "on",
            "the other host kept it"
        );
        assert!(h.close().success(), "{}", h.stderr());
    }

    /// The split endpoint as Linux gives it with two XDG_RUNTIME_DIRs and one XDG_CONFIG_HOME: the other host, on
    /// another endpoint, holds the camera and the kept files the window's host would take (`agents=` its
    /// `mcp-sim-dir=`), with a download job kept and an export running. The window waits for them (`HANDOVER`, 15 s),
    /// keeps its own in memory, then refuses to host (within that and `CLAIM`); the other host's jobs go on, its kept
    /// files as they were.
    fn split_kept() {
        let t = Tmp::new("skept");
        let d = t.d.clone();
        let src = long(&d);
        let (e1, e2) = (t.sock("e1"), t.sock("e2"));
        let mut h = t.mcp(&e2, &d, false);
        h.kind("headless", 30.0);
        assert_eq!(h.ok("camera_connect", json!({}))["connection"], "on");
        let k = key(&mut h, "VID_20260116_152935_00_603.insv");
        let jd = h.ok("album_download", json!({ "keys": [k] }))["job"].clone();
        let r = h.ok("job_wait", json!({ "job": jd, "wait_s": 30 }));
        assert_eq!(r["state"], "done", "{r}");
        let je = exporting(&mut h, &src);
        let kept = || ["mcp-downloads", "mcp-jobs"].map(|n| std::fs::read(d.join(n)).ok());
        let k0 = kept();
        assert!(k0[0].is_some(), "the other host's kept queue");
        let t0 = Instant::now();
        let mut w = t.window("skept", &e1, &d, &d);
        let o = w.said(
            "x5desk: agents: the camera is in use by another process",
            60.0,
        );
        let took = t0.elapsed();
        println!("  refused {} after the start", secs(t0));
        assert!(took < Duration::from_secs(15 + 5 + 10), "{took:?}");
        let first = o.lines().find(|l| l.starts_with("x5desk: agents:"));
        assert!(
            first.is_some_and(|l| l.contains("the camera is in use")),
            "{o}"
        );
        assert!(until(10.0, || !e1.exists()), "no socket of the window's");
        let l = std::fs::read_to_string(d.join("mcp.log")).unwrap_or_default();
        assert!(
            l.contains("another host holds the download queue, so this host's stays in memory"),
            "{l}"
        );
        assert!(
            l.contains("x5desk's window does not host: the camera is in use"),
            "{l}"
        );
        assert!(w.alive());
        assert!(w.close().success(), "{}", w.out());
        let v = h.ok("job_status", json!({ "job": jd }));
        assert_eq!(v["state"], "done", "{v}");
        let v = h.ok("job_status", json!({ "job": je }));
        println!("  the other host's export: {} {}", v["state"], v["note"]);
        assert!(
            v["state"] == "running" || v["state"] == "done",
            "left alone: {v}"
        );
        assert_eq!(kept(), k0, "its kept files as they were");
        assert_eq!(h.ok("camera_status", json!({}))["connection"], "on");
        h.ok("job_cancel", json!({ "job": je }));
        assert!(h.close().success(), "{}", h.stderr());
    }

    /// Activity's agents' rows while the window hosts: its reading of the window's host and its Cancel there.
    fn activity() {
        let t = Tmp::new("act");
        let d = t.d.clone();
        let src = synth(&d);
        let ep = t.sock("e1");
        let mut w = t.window_with("act", &ep, &d, &d, ",activity=agents,acancel");
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let mut a = t.mcp(&ep, &d, false);
        a.kind("window", 30.0);
        let x = json!({ "path": src, "preset": "pano57", "raft": false, "stabilisation": "off" });
        let r = a.call_in("export", x, 120);
        assert_eq!(r["result"]["isError"], false, "{r}");
        let j = data(&r)["job"].clone();
        let o = w.said("pressing Cancel on the agent's job", 60.0);
        assert!(o.contains(j.as_str().unwrap()), "{o}");
        let v = a.until(&j, 30, |v| v["finished"] == true);
        assert_eq!(v["state"], "cancelled", "{v}");
        let log = || std::fs::read_to_string(d.join("mcp.log")).unwrap_or_default();
        let job_cancel = || {
            log()
                .lines()
                .any(|l| l.contains(" job_cancel ") && !l.contains("endpoint 1 "))
        };
        assert!(
            until(5.0, job_cancel),
            "Activity's cancel in the window's host's log:\n{}",
            log()
        );
        assert!(w.close().success(), "{}", w.out());
        assert!(!w.out().contains("x5desk export:"), "{}", w.out());
        assert!(a.close().success(), "{}", a.stderr());
    }

    /// The window's host's log in `d` (`mcp.log`).
    fn log(d: &Path) -> String {
        std::fs::read_to_string(d.join("mcp.log")).unwrap_or_default()
    }

    /// Activity over the window's own connection while it hosts (client `window`): every tier off as its host sees
    /// it (no tools listed, the agent's calls refused), its reading still shows the agent's export running and its
    /// Cancel (the hook's, once `go` exists, which is two of its rounds after the tiers went off: the reading pressed
    /// on is one taken with them off) ends it; none of its job_list calls is logged, nor is any connection but the
    /// agent's made over the endpoint.
    fn act_own() {
        let t = Tmp::new("actown");
        let d = t.d.clone();
        let src = long(&d);
        let ep = t.sock("e1");
        let go = t.t.join("go");
        let more = format!(",activity=agents,acancel={}", go.display());
        let mut w = t.window_with("actown", &ep, &d, &d, &more);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let mut a = t.mcp(&ep, &d, false);
        a.kind("window", 30.0);
        let j = exporting(&mut a, &src);
        let h = j.as_str().unwrap().to_string();
        std::fs::write(d.join("mcp"), "tiers = \n").unwrap();
        assert!(until(10.0, || tools(&mut a).is_empty()), "the tiers off");
        let r = a.call("job_status", json!({ "job": j }));
        assert_eq!(r["result"]["isError"], true, "{r}");
        // Activity reads once a second: a reading taken before the tiers went off is gone by then
        std::thread::sleep(Duration::from_millis(2500));
        assert!(!w.out().contains("pressing Cancel"), "{}", w.out());
        std::fs::write(&go, b"").unwrap();
        let o = w.said("pressing Cancel on the agent's job", 30.0);
        assert!(o.contains(&h), "{o}");
        let done = format!("window job_cancel {{\"job\":\"{h}\"}} ok");
        assert!(until(10.0, || log(&d).contains(&done)), "{}", log(&d));
        std::fs::write(d.join("mcp"), "tiers = read,local,camera\n").unwrap();
        assert!(until(10.0, || !tools(&mut a).is_empty()), "the tiers on");
        let v = a.until(&j, 30, |v| v["finished"] == true);
        assert_eq!(v["state"], "cancelled", "{v}");
        let l = log(&d);
        assert!(l.contains("window connected"), "{l}");
        assert!(!l.contains(" job_list {"), "Activity's reading logged: {l}");
        assert!(
            l.contains("endpoint 1 connected") && !l.contains("endpoint 2 connected"),
            "the agent's connection alone over the endpoint: {l}"
        );
        assert!(w.close().success(), "{}", w.out());
        assert!(a.close().success(), "{}", a.stderr());
    }

    /// Activity over the endpoint while another process hosts, then over the window's own connection once the window
    /// took over, the window not restarted (alive, its host started once): a headless host on the same dir runs an
    /// agent's export, so the window waits; Activity reads it over an endpoint connection of that host's and cancels it
    /// there (the hook's `acancel`, while its gate `go` exists: each export's three frames seen first); that host,
    /// idle, yields; an agent's export through the window is read and cancelled over the window's own connection, no
    /// job_list logged after it opened. Activity holds no connection
    /// at the switch (no job is unfinished then): a switch under a reading is `activity::tests::own_or_endpoint`'s and
    /// `own_waits`' (and stage 6's switch test's, with a rate-limited download).
    fn act_switch() {
        let t = Tmp::new("actsw");
        let d = t.d.clone();
        let src = long(&d);
        let ep = t.sock("e1");
        let mut a = t.mcp(&ep, &d, false);
        a.kind("headless", 30.0);
        let j1 = exporting(&mut a, &src);
        let h1 = j1.as_str().unwrap().to_string();
        // the hook cancels only while `go` exists: never an export before `exporting()` saw it run
        let go = t.t.join("go");
        std::fs::write(&go, b"").unwrap();
        let more = format!(",activity=agents,acancel={}", go.display());
        let mut w = t.window_with("actsw", &ep, &d, &d, &more);
        let t0 = Instant::now();
        w.said(&format!("pressing Cancel on the agent's job {h1}"), 60.0);
        let v = a.until(&j1, 30, |v| v["finished"] == true);
        assert_eq!(v["state"], "cancelled", "{v}");
        std::fs::remove_file(&go).unwrap();
        let over = |l: &str, h: &str| {
            (l.lines()).any(|x| {
                x.contains(" endpoint ")
                    && x.contains(&format!(" job_cancel {{\"job\":\"{h}\"}} ok"))
            })
        };
        // a call is logged once it returned: the job can be seen finished before
        let ok = until(10.0, || over(&log(&d), &h1));
        assert!(ok, "the headless host's, over the endpoint: {}", log(&d));
        let l = log(&d);
        assert!(!l.contains("window connected"), "{l}");
        assert!(l.contains(" job_list {"), "its reading there: {l}");
        let s = a.kind("window", 60.0);
        println!(
            "  taken over {} after the window's start: {}",
            secs(t0),
            s["host"]["id"]
        );
        let j2 = exporting(&mut a, &src);
        let h2 = j2.as_str().unwrap().to_string();
        std::fs::write(&go, b"").unwrap();
        w.said(&format!("pressing Cancel on the agent's job {h2}"), 60.0);
        let v = a.until(&j2, 30, |v| v["finished"] == true);
        assert_eq!(v["state"], "cancelled", "{v}");
        let done = format!("window job_cancel {{\"job\":\"{h2}\"}} ok");
        assert!(until(10.0, || log(&d).contains(&done)), "{}", log(&d));
        let l = log(&d);
        let at = l
            .find("window connected")
            .unwrap_or_else(|| panic!("no window connection: {l}"));
        assert!(l[at..].contains(&done), "{l}");
        assert!(
            !l[at..].contains(" job_list {"),
            "a job_list after the switch: {l}"
        );
        let started = l.matches(" started in x5desk's window").count();
        assert!(w.alive() && started == 1, "{started} starts: {}", w.out());
        assert!(w.close().success(), "{}", w.out());
        a.kind("headless", 20.0);
        assert!(a.close().success(), "{}", a.stderr());
    }

    /// An older `x5desk mcp` as the test plays it at `p`: every request answered -32601, as rmcp's default answers
    /// `x5desk/yield`; its socket goes when it drops.
    struct Old(PathBuf);

    impl Old {
        fn bind(p: &Path) -> Old {
            let l = std::os::unix::net::UnixListener::bind(p).unwrap();
            std::thread::spawn(move || {
                for s in l.incoming() {
                    let Ok(s) = s else { return };
                    std::thread::spawn(move || {
                        let mut w = s.try_clone().unwrap();
                        for line in BufReader::new(s).lines() {
                            let Ok(line) = line else { return };
                            let v: Value = serde_json::from_str(&line).unwrap_or_default();
                            if v.get("id").is_some() {
                                let e = json!({ "code": -32601, "message": "Method not found" });
                                let a = json!({ "jsonrpc": "2.0", "id": v["id"], "error": e });
                                let _ = writeln!(w, "{a}");
                            }
                        }
                    });
                }
            });
            Old(p.to_path_buf())
        }
    }

    impl Drop for Old {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    /// Settings' AI agents' line on the window's hosting, as the hook says it on stderr when it changes: hosting, with
    /// no agent connected, then one; a second window on that endpoint: another window hosts; an older `x5desk mcp`
    /// hosting; the split endpoint (another `x5desk mcp` on another endpoint holds the camera).
    fn card() {
        let t = Tmp::new("card");
        let d = t.d.clone();
        let ep = t.sock("e1");
        let line = |w: &Win, s: &str| w.said(&format!("x5desk: settings: agents: {s}\n"), 60.0);
        let mut w = t.window_with("card1", &ep, &d, &d, ",settings=agents");
        line(&w, "Agents work through this window: 0 agents connected");
        let mut a = t.mcp(&ep, &d, false);
        a.kind("window", 30.0);
        line(&w, "Agents work through this window: 1 agent connected");
        let d2 = t.dir("d2");
        let mut w2 = t.window_with("card2", &ep, &d2, &d2, ",settings=agents");
        line(
            &w2,
            "Another x5desk window hosts agents; this one takes over once it closes",
        );
        assert!(w2.close().success(), "{}", w2.out());
        assert!(w.close().success(), "{}", w.out());
        a.kind("headless", 20.0);
        assert!(a.close().success(), "{}", a.stderr());
        let e3 = t.sock("e3");
        let old = Old::bind(&e3);
        let d3 = t.dir("d3");
        let mut w3 = t.window_with("card3", &e3, &d3, &d3, ",settings=agents");
        line(
            &w3,
            "An older x5desk mcp hosts agents and cannot hand them to this window; restart the agent's session",
        );
        assert!(w3.close().success(), "{}", w3.out());
        drop(old);
        let (e4, e5) = (t.sock("e4"), t.sock("e5"));
        let d4 = t.dir("d4");
        let mut h = t.mcp(&e4, &d4, false);
        h.kind("headless", 30.0);
        assert_eq!(h.ok("camera_connect", json!({}))["connection"], "on");
        let d5 = t.dir("d5");
        let mut w4 = t.window_with("card4", &e5, &d5, &d4, ",settings=agents");
        line(
            &w4,
            "Another process holds the camera (an x5desk mcp on another endpoint, or another app): this window hosts \
             agents once its own camera is connected",
        );
        assert!(w4.close().success(), "{}", w4.out());
        assert!(h.close().success(), "{}", h.stderr());
    }

    /// A second window on the endpoint the first hosts: refused, it stays a client and says why (stderr, its agents'
    /// log), its camera (its own) auto-connected as without hosting; clients keep the first's host.
    fn second() {
        let t = Tmp::new("second");
        let d = t.d.clone();
        let ep = t.sock("e1");
        let mut w = t.window("second1", &ep, &d, &d);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let mut a = t.mcp(&ep, &d, false);
        let id = a.kind("window", 30.0)["host"]["id"].clone();
        let d2 = t.dir("d2");
        let mut w2 = t.window("second2", &ep, &d2, &d2);
        let o = w2.said("x5desk: agents: x5desk's window already hosts", 60.0);
        let p2 = w2.pid();
        assert!(until(10.0, || camlog(&d2, p2, "clock") == 1), "{o}");
        assert_eq!(camlog(&d2, p2, "connected"), 1);
        let l = std::fs::read_to_string(d2.join("mcp.log")).unwrap_or_default();
        assert!(
            l.contains("x5desk's window does not host: x5desk's window already hosts"),
            "{l}"
        );
        std::thread::sleep(Duration::from_secs(1));
        assert!(w2.alive(), "{}", w2.out());
        let s = a.kind("window", 10.0);
        assert_eq!(s["host"]["id"], id, "the first window's host: {s}");
        assert!(w2.close().success(), "{}", w2.out());
        assert!(!w2.out().contains("handed back"), "{}", w2.out());
        assert_eq!(a.kind("window", 10.0)["host"]["id"], id);
        assert!(w.close().success(), "{}", w.out());
        a.kind("headless", 20.0);
        assert!(a.close().success(), "{}", a.stderr());
    }

    /// The hook without `X5DESK_MCP_ENDPOINT`: nobody hosts (no socket anywhere, nothing said of agents), and the
    /// window's camera auto-connects at once, as before the window hosted (the clock set).
    fn noep() {
        let t = Tmp::new("noep");
        let d = t.d.clone();
        let mut w = t.window_at("noep", None, &d, &d, "", &[]);
        let wp = w.pid();
        assert!(
            until(60.0, || camlog(&d, wp, "clock") == 1),
            "connected with the clock:\n{}",
            w.out()
        );
        assert_eq!(camlog(&d, wp, "connected"), 1);
        assert_eq!(t.sockets(), Vec::<PathBuf>::new());
        assert!(w.close().success(), "{}", w.out());
        let o = w.out();
        assert!(!o.contains("x5desk: agents:"), "{o}");
        assert_eq!(t.sockets(), Vec::<PathBuf>::new());
    }

    /// The window uses its camera's session: its Camera place with the live preview asked for (`capture`), the Camera
    /// place alone (`camera=settings`: no preview), an output on the preview alone (the Stream place, `obs` on
    /// `src=preview`, no preview): each time an agent's camera_release leaves the session.
    fn uses() {
        // what the window says once it uses the session so (the outputs' state, printed every 5 s under the hook)
        for (name, more, ready) in [
            ("uses", ",capture", None),
            ("place", ",camera=settings", None),
            ("outpv", ",live,obs,src=preview", Some("; OBS ")),
        ] {
            let t = Tmp::new(name);
            let d = t.d.clone();
            let ep = t.sock("e1");
            let mut w = t.window_with(name, &ep, &d, &d, more);
            assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
            let mut a = t.mcp(&ep, &d, false);
            a.kind("window", 30.0);
            assert_eq!(a.ok("camera_status", json!({}))["connection"], "on");
            if let Some(x) = ready {
                w.said(x, 15.0);
            }
            let r = a.ok("camera_release", json!({}));
            assert_eq!(r["connection"], "on", "{name}: {r}\n{}", w.out());
            assert_eq!(
                r["note"], "x5desk's window still uses the camera; it stays connected",
                "{name}: {r}"
            );
            assert_eq!(a.ok("camera_status", json!({}))["connection"], "on");
            assert_eq!(camlog(&d, w.pid(), "connected"), 1, "{name}");
            println!("  {name}: kept");
            assert!(w.close().success(), "{}", w.out());
            assert!(a.close().success(), "{}", a.stderr());
        }
    }

    /// The window encodes its user's export (the hook's `export=` of the file it shows, begun once `exportfile=`'s file
    /// is there; the run ends with that queue): an agent's export is held back meanwhile, its record saying what the
    /// window encodes, until that export ended. The window runs on its `--gpu` pick, its render worker too, warm (a
    /// still) before the user's export begins, so an agent's export reaches the hold however fast that export is.
    fn encoding() {
        let t = Tmp::new("enc");
        let d = t.d.clone();
        let src = synth(&d);
        let ep = t.sock("e1");
        let go = t.t.join("go");
        let flag = format!("--gpu={}", first_gpu(&t));
        // a flat one of 72 frames, long enough to be seen held over many looks (synth has no IMU: the player's
        // stabilisation off)
        let more = format!(",stab=off,export=flat1080,exportfile={}", go.display());
        let files = [Path::new(&flag), &short(&d)];
        let mut w = t.window_at("enc", Some(&ep), &d, &d, &more, &files);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let mut a = t.mcp(&ep, &d, false);
        a.kind("window", 30.0);
        let st = json!({ "path": src, "output": 360, "width": 1920, "raft": false, "time_s": 1 });
        let r = a.call_in("render_still", st, 120);
        assert_eq!(r["result"]["isError"], false, "{r}");
        let wk = worker(&d.join("mcp.log")).expect("the worker in the log");
        let cmd = args(wk);
        assert!(cmd.contains(&flag), "the window's pick: {cmd}");
        println!("  the worker: {cmd}");
        let user = |w: &Win| w.out().contains("x5desk export:");
        // the file shown: the user's export waits for its file alone, nothing of the user's encodes (an agent's
        // export is not held back)
        w.said("x5desk: exportfile: the exports wait for", 60.0);
        let x = json!({ "path": src, "preset": "pano57", "raft": false, "stabilisation": "off" });
        let r = a.call_in("export", x.clone(), 120);
        assert_eq!(r["result"]["isError"], false, "{r}");
        let j = data(&r)["job"].clone();
        let v = a.ok("job_status", json!({ "job": j }));
        assert_ne!(
            v["phase"], "window_encoding",
            "the user's export waits for its file: {v}"
        );
        a.ok("job_cancel", json!({ "job": j }));
        assert!(!user(&w), "{}", w.out());
        std::fs::write(&go, b"").unwrap();
        // once the user's export runs (asked again until it does)
        let end = Instant::now() + Duration::from_secs(60);
        let (j, v) = loop {
            let r = a.call_in("export", x.clone(), 120);
            assert_eq!(r["result"]["isError"], false, "{r}");
            let j = data(&r)["job"].clone();
            let v = a.ok("job_status", json!({ "job": j }));
            if v["phase"] == "window_encoding" {
                break (j, v);
            }
            assert!(!user(&w), "the user's export ended first: {v}\n{}", w.out());
            assert!(Instant::now() < end, "never held back: {v}\n{}", w.out());
            a.ok("job_cancel", json!({ "job": j }));
            std::thread::sleep(Duration::from_millis(300));
        };
        let held = v["waiting_for"].as_str().unwrap_or_default().to_string();
        println!("  held: {held}");
        assert!(
            held.starts_with("x5desk's window is encoding: its user's export "),
            "{v}"
        );
        let mut n = 0;
        while !user(&w) && w.alive() {
            let v = a.ok("job_status", json!({ "job": j }));
            if v["phase"] != "window_encoding" {
                // let go once the user's export ended: its line is printed at the window's next frame
                w.said("x5desk export:", 2.0);
                break;
            }
            n += 1;
            std::thread::sleep(Duration::from_millis(200));
        }
        println!("  held over {n} looks");
        assert!(
            w.said("x5desk export:", 120.0).contains(": done,"),
            "{}",
            w.out()
        );
        // the run ends with its queue: the agent's export leaves the window's host with it
        let x = w.wait(Duration::from_secs(30));
        assert!(x.success(), "{x:?}:\n{}", w.out());
        let v = a.until(&j, 30, |v| v["finished"] == true);
        println!("  the agent's export: {} {}", v["state"], v["note"]);
        assert!(a.close().success(), "{}", a.stderr());
    }

    /// The window's tiers are its agents' config (`<agents>/mcp`), never the environment's nor the GUI's: with none
    /// it hosts and lists no tools; once the file enables `read` it lists that tier's alone.
    fn tiers() {
        let t = Tmp::new("tiers");
        let d = t.d.clone();
        std::fs::write(d.join("mcp"), "tiers = \n").unwrap();
        let ep = t.sock("e1");
        let mut w = t.window("tiers", &ep, &d, &d);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let mut a = t.mcp(&ep, &d, false);
        assert_eq!(tools(&mut a), Vec::<String>::new());
        let l = std::fs::read_to_string(d.join("mcp.log")).unwrap_or_default();
        assert!(l.contains("started in x5desk's window"), "{l}");
        std::fs::write(d.join("mcp"), "tiers = read\n").unwrap();
        let mut v = vec![];
        assert!(
            until(10.0, || {
                v = tools(&mut a);
                !v.is_empty()
            }),
            "no tools"
        );
        assert!(v.contains(&"status".to_string()), "{v:?}");
        for x in ["camera_connect", "album_download", "export", "capture_mode"] {
            assert!(!v.contains(&x.to_string()), "{x}: {v:?}");
        }
        let s = a.kind("window", 10.0);
        assert_eq!(s["tiers"], json!(["read"]), "{s}");
        // no client left to elect again: the window's end removes its socket
        assert!(a.close().success(), "{}", a.stderr());
        assert!(ep.exists());
        assert!(w.close().success(), "{}", w.out());
        assert!(!ep.exists(), "the window's socket removed");
    }

    /// The lost GPU alert's restart: a GPU lost last time that is not here was the Settings pick, so the alert shows at
    /// the start (first a window whose alert holds the menus' keys, `keys=`, and the Viewer's Space, a recording open
    /// under it, until Escape keeps this GPU for now, the marker kept); its choice `again` once `lostfile`
    /// exists (the hook's restart says what it would start): `on_exit` ends the hosting while an agent's export runs
    /// (settled as the window's close), the endpoint goes back to a front within the bound, and a window started again
    /// takes over. Then the window's device lost (`gpu-lose`): egui's renderer panics out of the event loop (on this
    /// Mac before any alert), and the window's drop ends the hosting the same way (an agent's export settled as the
    /// window's close, not as a host that just died).
    fn lost() {
        let t = Tmp::new("lost");
        let d = t.d.clone();
        let src = long(&d);
        let ep = t.sock("e1");
        let prefs = t.t.join("prefs");
        std::fs::write(&prefs, "gpu=x5desk test GPU\n").unwrap();
        let mark = "name=x5desk test GPU\nvendor=0\ndevice=0\ndriver=test\nat=0\nwhy=a test's\n";
        std::fs::write(t.t.join("gpu-lost"), mark).unwrap();
        // the alert is a modal state of the menus' until answered
        let more = format!(
            ",stab=off,prefs={},export=flat1080,exportfile={}{}",
            prefs.display(),
            t.t.join("never").display(),
            holds(&t)
        );
        let mut w = t.window_at("lost0", Some(&ep), &d, &d, &more, &[&src]);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        // a recording open in the Viewer under the alert: Space plays nothing there (once the Library is idle: a
        // close during the player's first RAFT stitch can outlast the exit's bound)
        w.said("x5desk: viewer: paused\n", 60.0);
        w.said("x5desk: exportfile: the exports wait for", 120.0);
        let plays = "x5desk: viewer: playing\n";
        keyed(&t, &w, "space");
        std::thread::sleep(Duration::from_secs(1));
        assert!(!w.out().contains(plays), "under the alert: {}", w.out());
        held(&t, &w, "view.edit", "cmd+2", || keyed(&t, &w, "escape"));
        w.said("x5desk: tab: editor\n", 10.0);
        // answered, it does
        keyed(&t, &w, "cmd+1");
        let ok = until(10.0, || ran(&w.out(), "view.library") == 1);
        assert!(ok, "the Library:\n{}", w.out());
        keyed(&t, &w, "space");
        w.said(plays, 10.0);
        assert!(w.close().success(), "{}", w.out());
        assert!(t.t.join("gpu-lost").exists(), "Keep leaves the marker");
        let go = t.t.join("go");
        let more = format!(
            ",lost=again,lostfile={},prefs={}",
            go.display(),
            prefs.display()
        );
        let mut w = t.window_with("lost", &ep, &d, &d, &more);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let mut a = t.mcp(&ep, &d, false);
        a.kind("window", 30.0);
        let j = exporting(&mut a, &src);
        let wk = worker(&d.join("mcp.log")).expect("the worker in the log");
        // the pick is not here: the window on Automatic, so the worker too
        let cmd = args(wk);
        assert!(!cmd.contains("--gpu"), "{cmd}");
        std::fs::write(&go, b"").unwrap();
        let t1 = Instant::now();
        let x = w.wait(END);
        let o = w.out();
        assert!(x.success(), "{x:?}:\n{o}");
        assert!(o.contains("x5desk: lost=again: would start"), "{o}");
        assert!(
            o.contains("x5desk: agents: the endpoint handed back in"),
            "{o}"
        );
        a.kind("headless", 20.0);
        println!(
            "  the alert's restart: a front hosts {} after the choice",
            secs(t1)
        );
        assert!(
            t1.elapsed() < Duration::from_secs(7 + 4),
            "{:?}",
            t1.elapsed()
        );
        let v = a.ok("job_status", json!({ "job": j }));
        assert_eq!(
            (&v["state"], &v["note"]),
            (&json!("cancelled"), &json!("x5desk's window closed")),
            "{v}"
        );
        assert!(until(5.0, || gone(wk)), "the render worker went with it");
        let mut w2 = t.window("lost2", &ep, &d, &d);
        let s = a.kind("window", 60.0);
        println!("  taken over again: {}", s["host"]["id"]);
        assert!(w2.close().success(), "{}", w2.out());
        a.kind("headless", 20.0);
        // the device lost: the loss after the export began (the window bound in a second or two)
        let p2 = t.t.join("p2").join("prefs");
        std::fs::create_dir_all(p2.parent().unwrap()).unwrap();
        let more = format!(",gpu-lose=15,prefs={}", p2.display());
        let mut w3 = t.window_with("lost3", &ep, &d, &d, &more);
        let s = a.kind("window", 60.0);
        println!("  lost3 hosts: {}", s["host"]["id"]);
        let j = exporting(&mut a, &src);
        let wk = worker(&d.join("mcp.log")).expect("the worker in the log");
        assert_eq!(ppid(wk), Some(w3.pid()));
        assert!(
            !w3.out().contains("x5desk: gpu-lose: Device::destroy"),
            "the export began only after the loss:\n{}",
            w3.out()
        );
        w3.said("x5desk: gpu-lose: Device::destroy", 60.0);
        let t1 = Instant::now();
        a.kind("headless", 20.0);
        println!(
            "  the device lost: a front hosts {} after the loss",
            secs(t1)
        );
        assert!(
            t1.elapsed() < Duration::from_secs(7 + 5),
            "{:?}",
            t1.elapsed()
        );
        let x = w3.wait(END);
        let o = w3.out();
        assert!(o.contains("panicked"), "{x:?}:\n{o}");
        println!("  ended by egui's renderer's panic on the lost device ({x:?})");
        let v = a.ok("job_status", json!({ "job": j }));
        assert_eq!(
            (&v["state"], &v["note"]),
            (&json!("cancelled"), &json!("x5desk's window closed")),
            "its hosting ended by the window's drop, not left: {v}"
        );
        assert!(until(5.0, || gone(wk)), "no render worker left");
        assert!(a.close().success(), "{}", a.stderr());
    }

    /// R1's yielded proxy (issue 17): a headless host that rendered holds its GPU device in its process (the engine
    /// keeps it until the process ends); once it yielded to the window and proxies to it, its process (the same, its
    /// client's) holds none and less memory (its front started itself again, an `--allow-dir` gone meanwhile only
    /// said), its client's calls go on through the window, and once the window closed it hosts again and renders on a
    /// device of its own. The numbers printed.
    fn proxy_gpu() {
        let t = Tmp::new("pgpu");
        let d = t.d.clone();
        let src = synth(&d);
        let ep = t.sock("e1");
        let more = t.dir("more");
        let mut c = t.cmd(&ep, &format!("mcp-sim-dir={}", d.display()));
        c.args(["mcp", "--sim", "--allow-dir"]).arg(&more);
        // a pipe's write end A inherits without CLOEXEC, as an AppImage's keepalive pipe (its FUSE daemon ends at
        // EOF): its read end here sees EOF once A closed it
        let (pr, pw) = std::io::pipe().unwrap();
        let fd = std::os::fd::AsRawFd::as_raw_fd(&pw);
        // SAFETY: dup2(2) in the child between fork and exec, async-signal-safe; the copy has no CLOEXEC
        unsafe {
            std::os::unix::process::CommandExt::pre_exec(&mut c, move || {
                let r = match fd == INHERITED {
                    true => libc::fcntl(fd, libc::F_SETFD, 0),
                    false => libc::dup2(fd, INHERITED),
                };
                match r {
                    -1 => Err(std::io::Error::last_os_error()),
                    _ => Ok(()),
                }
            })
        };
        let mut a = Kid::spawn(c);
        drop(pw);
        // SAFETY: F_SETFL on the read end this test owns
        let nb = unsafe {
            libc::fcntl(
                std::os::fd::AsRawFd::as_raw_fd(&pr),
                libc::F_SETFL,
                libc::O_NONBLOCK,
            )
        };
        assert_eq!(nb, 0);
        let open = |mut r: &std::io::PipeReader| {
            let e = r.read(&mut [0; 8]).err();
            e.is_some_and(|e| e.kind() == std::io::ErrorKind::WouldBlock)
        };
        assert!(open(&pr), "A holds the inherited write end");
        a.init();
        a.kind("headless", 30.0);
        let ap = a.pid();
        println!(
            "  the headless host before a render: {} devices, {}",
            devices(ap),
            footprint(ap)
        );
        let st = json!({ "path": src, "output": 360, "width": 1920, "raft": false, "time_s": 1 });
        let r = a.call_in("render_still", st.clone(), 120);
        assert_eq!(r["result"]["isError"], false, "{r}");
        let (d0, m0) = (devices(ap), rss(ap));
        println!(
            "  after a still: {d0} devices, RSS {m0:.0} MB, {}",
            footprint(ap)
        );
        let dev = device_checks(d0);
        assert!(
            !dev || d0 > 0,
            "the device open in the headless host's process"
        );
        // its --allow-dir gone (a project dir removed): the process started again goes on
        std::fs::remove_dir_all(&more).unwrap();
        let mut w = t.window("pgpu", &ep, &d, &d);
        let t0 = Instant::now();
        a.kind("window", 60.0);
        let e = a.stderr();
        assert!(e.contains("x5desk's window took over"), "{e}");
        assert!(
            e.contains("x5desk mcp: started again")
                && e.contains(&format!("--allow-dir {}", more.display())),
            "{e}"
        );
        let freed = until(15.0, || devices(ap) == 0);
        let m1 = rss(ap);
        println!(
            "  proxying {} after the window's start: {} devices, RSS {m1:.0} MB, {}",
            secs(t0),
            devices(ap),
            footprint(ap)
        );
        assert!(freed, "the yielded proxy still holds its GPU device");
        assert!(m1 < m0, "{m1} MB, {m0} MB before");
        assert!(!gone(ap), "the same process, its client's");
        assert!(
            open(&pr),
            "the inherited descriptor closed at the start again"
        );
        // its client's calls go on through the window: a still in the window's render worker
        let r = a.call_in("render_still", st.clone(), 120);
        assert_eq!(r["result"]["isError"], false, "{r}");
        assert_eq!(devices(ap), 0, "proxying opens none");
        // back for its next hosting, which needs it
        std::fs::create_dir_all(&more).unwrap();
        assert!(w.close().success(), "{}", w.out());
        // hosting again: a device of its own
        let s = a.kind("headless", 20.0);
        println!("  hosting again: {}", s["host"]["id"]);
        let r = a.call_in("render_still", st, 120);
        assert_eq!(r["result"]["isError"], false, "{r}");
        assert!(!dev || devices(ap) > 0, "its own device again");
        assert!(a.close().success(), "{}", a.stderr());
        // the check above can see it: EOF once A is gone (and its `gpu-check` children, which inherited it)
        let eof = until(10.0, || matches!((&pr).read(&mut [0; 8]), Ok(0)));
        assert!(eof, "EOF at A's end");
    }

    /// That start again failing (`X5DESK_TEST=mcp-noexec`: an exec of a path that is not there): the yielded host's
    /// process goes on in process and says so, proxies to the window (its client told the tools changed once, a still
    /// through the window's render worker), its GPU device kept (its idle memory freed: `mcp`'s `window::tests::
    /// restarts`); once the window closed it hosts again on that device, and a SIGTERM then is said once (one signal
    /// listener across the in-process runs).
    fn no_exec() {
        let t = Tmp::new("noexec");
        let d = t.d.clone();
        let src = synth(&d);
        let ep = t.sock("e1");
        let mut a = t.mcp_with(&ep, &d, false, ",mcp-noexec");
        a.kind("headless", 30.0);
        let ap = a.pid();
        let st = json!({ "path": src, "output": 360, "width": 1920, "raft": false, "time_s": 1 });
        let r = a.call_in("render_still", st.clone(), 120);
        assert_eq!(r["result"]["isError"], false, "{r}");
        let dev = device_checks(devices(ap));
        assert!(
            !dev || devices(ap) > 0,
            "the device open in the headless host's process"
        );
        let mut w = t.window("noexec", &ep, &d, &d);
        a.notes.clear();
        a.kind("window", 60.0);
        let e = a.stderr();
        assert!(
            e.contains("x5desk mcp: starting again: ")
                && e.contains("; this process goes on as it is (its GPU device kept"),
            "{e}"
        );
        assert!(!e.contains("x5desk mcp: started again"), "{e}");
        let n = (a.notes.iter())
            .filter(|v| v["method"] == "notifications/tools/list_changed")
            .count();
        assert_eq!(n, 1, "{:?}", a.notes);
        assert!(!dev || devices(ap) > 0, "its device kept");
        let r = a.call_in("render_still", st.clone(), 120);
        assert_eq!(r["result"]["isError"], false, "{r}");
        assert!(w.close().success(), "{}", w.out());
        a.kind("headless", 20.0);
        let r = a.call_in("render_still", st, 120);
        assert_eq!(r["result"]["isError"], false, "{r}");
        // a signal said and handled once, by the one listener the process keeps across the loop's runs
        // SAFETY: kill(2) on the x5desk mcp this test started, not reaped yet
        assert_eq!(unsafe { libc::kill(ap as i32, libc::SIGTERM) }, 0);
        assert!(a.exit().success(), "{}", a.stderr());
        let eof = until(10.0, || a.eof.load(std::sync::atomic::Ordering::Acquire));
        let e = a.stderr();
        assert!(eof, "stderr's end: {e}");
        assert_eq!(e.matches("x5desk mcp: stopping").count(), 1, "{e}");
    }

    /// A refused call's text (a tool result marked an error).
    fn refusal(r: &Value) -> String {
        assert_eq!(r["result"]["isError"], true, "{r}");
        r["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    }

    /// Job `h` in a line of Activity's `arows` hook (`l`, after its prefix): whether the host's reading had come, the
    /// job's state and bytes (or frames) done.
    fn row(l: &str, h: &str) -> Option<(bool, String, u64)> {
        let (head, jobs) = l.split_once(": ")?;
        let j = jobs.split("; ").find(|j| j.starts_with(&format!("{h} ")))?;
        let mut w = j.split(' ').skip(1);
        let st = w.next()?.to_string();
        let done = w.next()?.split('/').next()?.parse().ok()?;
        Some((head.ends_with("live true"), st, done))
    }

    /// Activity's rows as the window said them (`arows`): job `h` in each line that holds it.
    fn rows(w: &Win, h: &str) -> Vec<(bool, String, u64)> {
        let o = w.out();
        let l = o
            .lines()
            .filter_map(|l| l.strip_prefix("x5desk: activity: agents: "));
        l.filter_map(|l| row(l, h)).collect()
    }

    /// The download's files (a done job's) whole in the agent folder `agent`: the simulated camera's bytes.
    fn whole(r: &Value, agent: &Path) {
        let files = r["files"].as_array().unwrap();
        assert!(!files.is_empty(), "{r}");
        for f in files {
            let p = PathBuf::from(f["path"].as_str().unwrap());
            assert!(p.starts_with(agent), "{}", p.display());
            let n = p.file_name().unwrap().to_str().unwrap();
            let size = match n.rsplit_once('.').map(|x| x.1) {
                Some("insv" | "lrv") => 1_000_000,
                _ => 60_000,
            };
            assert!(
                std::fs::read(&p).unwrap() == mcp::sim::bytes(n, size),
                "{n}"
            );
        }
    }

    /// Endpoint connections a host logged in the dir's log: the proxies' and the window's asks.
    fn conns(d: &Path) -> usize {
        (log(d).lines())
            .filter(|l| l.contains(" endpoint ") && l.ends_with(" connected"))
            .count()
    }

    /// The range starts of the GETs process `pid` made of file `name` (its camera path's last part), in order: the
    /// simulated camera's log in `cam` (`<pid> get <uri> <start>`). A transfer started anew GETs from 0; a resumed one
    /// from where its `.part`'s sidecar says the rest begins.
    fn gets(cam: &Path, pid: u32, name: &str) -> Vec<u64> {
        let l = std::fs::read_to_string(cam.join("camera.log")).unwrap_or_default();
        let me = format!("{pid} get ");
        (l.lines())
            .filter_map(|l| {
                let (u, a) = l.strip_prefix(&me)?.rsplit_once(' ')?;
                (u.rsplit('/').next() == Some(name)).then(|| a.parse().ok())?
            })
            .collect()
    }

    /// The download under way in the agent folder `agent`: its file's name, and where its `.part`'s sidecar (link's
    /// `.part.todo`: etag, total, then the missing ranges) says the rest begins.
    fn sidecar(agent: &Path) -> Option<(String, u64)> {
        for e in std::fs::read_dir(agent).ok()?.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            let Some(f) = n.strip_suffix(".part.todo") else {
                continue;
            };
            let s = std::fs::read_to_string(e.path()).ok()?;
            let w = s
                .lines()
                .skip(2)
                .filter_map(|l| l.split(' ').next()?.parse().ok());
            return Some((f.to_string(), w.min()?));
        }
        None
    }

    /// What A's log says when the window waits for a busy host, and when that host lent it the camera.
    const WAITS: &str = "x5desk's window waits to take over once this host's jobs end";
    const LENDS: &str = "lent the camera to x5desk's window until it takes over";

    /// The design's switch test (§8, steps 1-3 and 5): headless A on the dir hosts a 2025-11-25 client, B proxies to
    /// it with a 2026-07-28 one; B's export runs on A's GPU and A downloads at a crawl (`mcp-sim-rate`) when the window
    /// starts (Activity showing agents, said by `arows`). The window waits: the camera lent (A's session closed, its
    /// download back in the queue, the window connected with the clock, A set none), A refusing a new render (LEASED)
    /// and camera calls (LENT). B's export ends (cancelled) and A yields: both clients reach the window's host (calls
    /// meeting the switch tried again), the 2025-11-25 one told the tools changed, A's process started again without
    /// its GPU device; the download's handle goes on on the window's lane and ends whole in the agent folder, not in
    /// the window's Library; Activity read the rows over A's endpoint through the wait (its connection open at the
    /// switch) and over the window's own connection after. Then an agent's recording through the window, and the
    /// window closed by the hook: a front hosts headless, the jobs as they ended, the recording stopped (its clip on
    /// the shared card), nothing of theirs outside the case's dirs.
    fn switch() {
        let t = Tmp::new("switch");
        let d = t.d.clone();
        let src = long(&d);
        let ep = t.sock("e1");
        let slow = ",mcp-sim-rate=0.03";
        let mut a = t.mcp_with(&ep, &d, false, slow);
        a.kind("headless", 30.0);
        let ap = a.pid();
        let mut b = t.mcp_with(&ep, &d, true, slow);
        let id = b.kind("headless", 30.0)["host"]["id"].clone();
        assert_eq!(a.kind("headless", 5.0)["host"]["id"], id, "B proxies to A");
        assert_eq!(a.ok("camera_connect", json!({}))["connection"], "on");
        let je = exporting(&mut b, &src);
        let n = "VID_20260116_152935_00_603.insv";
        let k = key(&mut a, n);
        let jd = a.ok("album_download", json!({ "keys": [k] }))["job"].clone();
        let hd = jd.as_str().unwrap().to_string();
        a.until(&jd, 30, |v| v["done_bytes"].as_u64().is_some_and(|b| b > 0));
        let t0 = Instant::now();
        let mut w = t.window_with("switch", &ep, &d, &d, ",activity=agents,arows,drate=0.1");
        let wp = w.pid();
        // the window waits, the camera lent to it
        assert!(until(60.0, || log(&d).contains(LENDS)), "{}", log(&d));
        println!("  lent {} after the window's start", secs(t0));
        assert!(
            log(&d).contains(&format!("{WAITS} (1 renders)")),
            "{}",
            log(&d)
        );
        assert!(
            until(10.0, || camlog(&d, wp, "clock") == 1),
            "the window connects with the clock"
        );
        assert_eq!(camlog(&d, wp, "connected"), 1);
        assert_eq!(camlog(&d, ap, "clock"), 0, "A's own connect set no clock");
        assert!(locked(&d), "usb.lock let go of by A, the window's now");
        assert_eq!(
            a.ok("camera_status", json!({}))["connection"],
            "off",
            "A's session closed"
        );
        let v = a.ok("job_status", json!({ "job": jd }));
        assert_eq!(
            (&v["state"], &v["note"]),
            (
                &json!("queued"),
                &json!("waits for the camera: call camera_connect")
            )
        );
        let at_lend = v["done_bytes"].as_u64().unwrap();
        assert!(
            at_lend < v["total_bytes"].as_u64().unwrap(),
            "unfinished at the lend: {v}"
        );
        // where the rest begins: A's transfer, failed at its session's close, saved its sidecar; nobody writes it now
        let (part, from) = sidecar(&d.join("agent")).expect("the sidecar of the file under way");
        assert!(from > 0, "{part}: some of it at the lend");
        let st = json!({ "path": src, "output": 360, "width": 1920, "raft": false, "time_s": 1 });
        let r = b.call_in("render_still", st, 30);
        assert!(refusal(&r).contains(mcp::host::LEASED), "{r}");
        assert!(refusal(&a.call("camera_connect", json!({}))).contains(mcp::host::LENT));
        assert!(w.alive() && !log(&d).contains("yields to"), "{}", log(&d));
        // B's export ends: A yields at the window's next ask
        a.notes.clear();
        b.ok("job_cancel", json!({ "job": je }));
        let s = a.kind("window", 60.0);
        println!(
            "  taken over {} after the window's start: {}",
            secs(t0),
            s["host"]["id"]
        );
        // resumed on the window's lane: its first GET of that file from where the sidecar said (one started anew GETs
        // from 0), and it takes its time there
        assert!(
            until(30.0, || !gets(&d, wp, &part).is_empty()),
            "no GET of {part} by the window"
        );
        let t1 = Instant::now();
        let g = gets(&d, wp, &part);
        assert_eq!(g[0], from, "resumed where the lend left it: {g:?}");
        println!("  resumed on the window's lane at {from} B of {part} ({at_lend} B at the lend)");
        assert_eq!(b.kind("window", 20.0)["host"]["id"], s["host"]["id"]);
        let heard = a
            .notes
            .iter()
            .any(|v| v["method"] == "notifications/tools/list_changed");
        assert!(heard, "{:?}", a.notes);
        let e = a.stderr();
        assert!(
            e.contains("this process starts again to let go of its GPU device"),
            "{e}"
        );
        assert!(
            e.contains("x5desk mcp: started again: its client's handshake and"),
            "{e}"
        );
        assert!(
            until(10.0, || devices(ap) == 0),
            "A's process holds no GPU device"
        );
        // the download's handle, on the window's lane: whole in the agent folder
        let r = a.ok_in("job_wait", json!({ "job": jd, "wait_s": 60 }), 70);
        assert_eq!(r["state"], "done", "{r}");
        println!("  the rest on the window's lane in {}", secs(t1));
        // at the window's rate (`drate`): 1.87 MB at 0.1 MB/s a connection, 4 at most, takes 4.7 s at least
        let took = t1.elapsed();
        assert!(
            took >= Duration::from_secs(2),
            "the window's lane at its rate: {took:?}"
        );
        whole(&r, &d.join("agent"));
        let l = log(&d);
        let at = l
            .find(" started in x5desk's window")
            .expect("the window's host");
        assert!(
            l[at..].contains(&format!("downloaded {}", d.join("agent").join(n).display())),
            "{l}"
        );
        // Activity: A's reading through the wait (an endpoint connection's job_list, the last right before the
        // yield), the window's own connection after (not logged), the rows across the switch
        let (lent, gave) = (
            l.find(LENDS).unwrap(),
            l.find("yields to x5desk's window").unwrap(),
        );
        let read: Vec<&str> = l[lent..gave]
            .lines()
            .filter(|x| x.contains(" endpoint ") && x.contains(" job_list {"))
            .collect();
        assert!(
            read.len() >= 2,
            "{} readings over A's endpoint during the wait: {l}",
            read.len()
        );
        // one connection of Activity's held across the switch: every reading of the wait its, gone only with A's host
        let client = |x: &str| {
            x.split(" endpoint ")
                .nth(1)?
                .split(' ')
                .next()
                .map(String::from)
        };
        let act = client(read[0]).unwrap();
        assert!(
            read.iter().all(|x| client(x).as_ref() == Some(&act)),
            "one connection: {read:?}"
        );
        assert!(
            !l[..gave].contains(&format!(" endpoint {act} gone")),
            "Activity's connection gone before the yield: {l}"
        );
        assert!(
            until(10.0, || log(&d)[at..].contains("window connected")),
            "Activity's own connection: {}",
            log(&d)
        );
        assert!(!log(&d)[at..].contains(" job_list {"), "{}", log(&d));
        assert!(
            until(10.0, || rows(&w, &hd).iter().any(|r| r.1 == "done")),
            "{}",
            w.out()
        );
        let v = rows(&w, &hd);
        let q = v
            .iter()
            .position(|r| r.0 && r.1 == "queued")
            .unwrap_or_else(|| panic!("A's reading: {v:?}"));
        let on = v[q..].iter().position(|r| r.0 && r.1 == "running");
        assert!(
            on.is_some(),
            "the window's host's reading after the switch: {v:?}"
        );
        println!(
            "  Activity's rows of the download: {} lines, queued at {at_lend} B while lent",
            v.len()
        );
        // an agent's recording through the window; the window closed
        b.ok("capture_mode", json!({ "mode": "VIDEO_NORMAL" }));
        assert_eq!(
            b.ok("capture_record", json!({ "action": "start" }))["capturing"],
            true
        );
        let x = w.close();
        assert!(x.success(), "{x:?}:\n{}", w.out());
        let o = w.out();
        assert!(
            o.contains("x5desk: agents: the endpoint handed back in"),
            "{o}"
        );
        let lib = library(&o);
        assert!(lib.ends_with("downloaded []; download rows []"), "{lib}");
        let sa = a.kind("headless", 20.0);
        assert_eq!(
            b.kind("headless", 20.0)["host"]["id"],
            sa["host"]["id"],
            "one host"
        );
        assert_eq!(a.ok("job_status", json!({ "job": jd }))["state"], "done");
        assert_eq!(
            a.ok("job_status", json!({ "job": je }))["state"],
            "cancelled"
        );
        let l = log(&d);
        let stop = "stopped the recording this host started: ";
        let clip = l
            .split(stop)
            .nth(1)
            .and_then(|x| x.lines().next())
            .unwrap_or_else(|| panic!("{l}"));
        let clip = clip.rsplit('/').next().unwrap().to_string();
        assert_eq!(
            a.ok("camera_connect", json!({}))["connection"],
            "on",
            "usb.lock free"
        );
        assert_eq!(a.ok("capture_status", json!({}))["capturing"], false);
        key(&mut a, &clip);
        // nothing outside the case's dirs: no media and no kept files under its home, config, data and cache dirs,
        // the agent folder holds the source and the download alone
        assert_eq!(t.media(), Vec::<PathBuf>::new());
        let mut left: Vec<String> = std::fs::read_dir(d.join("agent"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        left.sort();
        assert_eq!(
            left,
            ["LRV_20260116_152935_01_603.lrv", n, "synth1800.insv"],
            "{left:?}"
        );
        assert!(a.close().success(), "{}", a.stderr());
        assert!(b.close().success(), "{}", b.stderr());
    }

    /// The seconds of `long` an export of `natural` covers: it outlasts the window's start and first ask many times
    /// over (about 30 frames a second here), and ends within the case's bound.
    const SPAN: f64 = 12.0;

    /// The busy host's own end (switch's export cancelled; this one runs to its end): the window waits while A's export
    /// runs, the export publishes its file and reads `done`, and A yields at the window's next ask (`host::RETRY`), not
    /// forced; through the window the job still reads `done`.
    fn natural() {
        let t = Tmp::new("natural");
        let d = t.d.clone();
        let src = long(&d);
        let ep = t.sock("e1");
        let mut a = t.mcp(&ep, &d, false);
        a.kind("headless", 30.0);
        let x = json!({
            "path": src, "preset": "pano57", "raft": false, "stabilisation": "off", "start_s": 0, "end_s": SPAN,
        });
        let r = a.call_in("export", x, 120);
        assert_eq!(r["result"]["isError"], false, "{r}");
        let j = data(&r)["job"].clone();
        a.until(&j, 120, |v| {
            v["frames_done"].as_u64().is_some_and(|n| n >= 3)
        });
        let t0 = Instant::now();
        let mut w = t.window("natural", &ep, &d, &d);
        assert!(
            until(60.0, || log(&d).contains(&format!("{WAITS} (1 renders)"))),
            "{}",
            log(&d)
        );
        let v = a.ok("job_status", json!({ "job": j }));
        assert_eq!(
            v["state"], "running",
            "still running at the window's ask: {v}"
        );
        println!(
            "  waited for: {} of {} frames {} after the window's start",
            v["frames_done"],
            v["frames_total"],
            secs(t0)
        );
        // its own end: the file published, then A idle at the next ask
        let r = a.ok_in("job_wait", json!({ "job": j, "wait_s": 60 }), 70);
        assert_eq!(r["state"], "done", "{r}");
        let t1 = Instant::now();
        let out = PathBuf::from(r["path"].as_str().unwrap());
        let part = PathBuf::from(format!("{}.part", out.display()));
        assert!(out.starts_with(d.join("agent")), "{}", out.display());
        assert!(
            out.exists() && !part.exists(),
            "published: {}",
            out.display()
        );
        a.kind("window", 30.0);
        println!("  taken over {} after the export's end", secs(t1));
        assert!(
            t1.elapsed() < mcp::host::RETRY + Duration::from_secs(5),
            "at the next ask"
        );
        let l = log(&d);
        assert!(
            l.lines().any(|x| x.ends_with("yields to x5desk's window")),
            "{l}"
        );
        assert!(!l.contains(", which took over"), "not forced: {l}");
        let v = a.ok("job_status", json!({ "job": j }));
        assert_eq!(v["state"], "done", "through the window: {v}");
        assert!(out.exists(), "{}", out.display());
        assert!(w.close().success(), "{}", w.out());
        a.kind("headless", 20.0);
        assert!(a.close().success(), "{}", a.stderr());
    }

    /// "Take over now" (the hook's `takenow`, stage 7's button's `Hosting::take_now`) while the window waits for A's
    /// export: A yields at once, the export ended with `host::TOOK` and no file of it left.
    fn take_now() {
        let t = Tmp::new("takenow");
        let d = t.d.clone();
        let src = long(&d);
        let ep = t.sock("e1");
        let mut a = t.mcp(&ep, &d, false);
        a.kind("headless", 30.0);
        let j = exporting(&mut a, &src);
        let go = t.t.join("go");
        let mut w = t.window_with(
            "takenow",
            &ep,
            &d,
            &d,
            &format!(",takenow={}", go.display()),
        );
        assert!(
            until(60.0, || log(&d).contains(&format!("{WAITS} (1 renders)"))),
            "{}",
            log(&d)
        );
        assert!(w.alive() && !log(&d).contains("yields to"), "{}", log(&d));
        std::fs::write(&go, b"").unwrap();
        w.said("x5desk: takenow=", 10.0);
        let t0 = Instant::now();
        a.kind("window", 30.0);
        println!("  taken over {} after the press", secs(t0));
        let gave =
            "yields to x5desk's window, which took over: renders cancelled, its recording stopped";
        assert!(log(&d).contains(gave), "{}", log(&d));
        let v = a.ok("job_status", json!({ "job": j }));
        assert_eq!(
            (&v["state"], &v["note"]),
            (&json!("cancelled"), &json!(mcp::host::TOOK)),
            "{v}"
        );
        let out = PathBuf::from(v["path"].as_str().unwrap());
        let part = PathBuf::from(format!("{}.part", out.display()));
        assert!(
            !out.exists() && !part.exists(),
            "no file left: {}",
            out.display()
        );
        assert!(w.close().success(), "{}", w.out());
        a.kind("headless", 20.0);
        assert!(a.close().success(), "{}", a.stderr());
    }

    /// "Take over now" asked before the window waits (the hook's `takenow` file there from its start, while it still
    /// takes over): the press waits for the window's wait for A's export, then A yields at once, the export ended with
    /// `host::TOOK`. A press while the window does not wait does nothing (`Hosting::take_now`): one that came early
    /// would be lost.
    fn take_early() {
        let t = Tmp::new("takeearly");
        let d = t.d.clone();
        let src = long(&d);
        let ep = t.sock("e1");
        let mut a = t.mcp(&ep, &d, false);
        a.kind("headless", 30.0);
        let j = exporting(&mut a, &src);
        let go = t.t.join("go");
        std::fs::write(&go, b"").unwrap();
        let more = format!(",takenow={}", go.display());
        let mut w = t.window_with("takeearly", &ep, &d, &d, &more);
        let o = w.said("x5desk: takenow=", 60.0);
        assert!(o.contains(": taking over now"), "{o}");
        assert!(
            log(&d).contains(&format!("{WAITS} (1 renders)")),
            "{}",
            log(&d)
        );
        a.kind("window", 30.0);
        let v = a.ok("job_status", json!({ "job": j }));
        assert_eq!(
            (&v["state"], &v["note"]),
            (&json!("cancelled"), &json!(mcp::host::TOOK)),
            "{v}"
        );
        assert!(w.close().success(), "{}", w.out());
        a.kind("headless", 20.0);
        assert!(a.close().success(), "{}", a.stderr());
    }

    /// A records (an agent's recording on its session): the window waits without the camera lent (A's session kept,
    /// the window not connecting) over several asks; once the recording stopped A yields at the next ask and the window
    /// connects with the clock, its album listing A's new clip (one fake card).
    fn records() {
        let t = Tmp::new("records");
        let d = t.d.clone();
        let ep = t.sock("e1");
        let mut a = t.mcp(&ep, &d, false);
        a.kind("headless", 30.0);
        assert_eq!(a.ok("camera_connect", json!({}))["connection"], "on");
        a.ok("capture_mode", json!({ "mode": "VIDEO_NORMAL" }));
        assert_eq!(
            a.ok("capture_record", json!({ "action": "start" }))["capturing"],
            true
        );
        let c0 = conns(&d);
        let mut w = t.window("records", &ep, &d, &d);
        let wp = w.pid();
        assert!(
            until(60.0, || log(&d)
                .contains(&format!("{WAITS} (its recording)"))),
            "{}",
            log(&d)
        );
        // asked again (every 5 s), never lent
        assert!(
            until(20.0, || conns(&d) >= c0 + 3),
            "three asks: {}",
            log(&d)
        );
        assert!(!log(&d).contains(LENDS), "{}", log(&d));
        assert_eq!(
            camlog(&d, wp, "connected"),
            0,
            "the window does not connect"
        );
        assert_eq!(camlog(&d, wp, "in use"), 0, "nor tries to");
        let o = w.out();
        assert!(!o.contains("x5desk: camera: connect:"), "{o}");
        assert_eq!(
            a.ok("camera_status", json!({}))["connection"],
            "on",
            "A keeps its session"
        );
        let r = a.ok("capture_record", json!({ "action": "stop" }));
        let clip = r["file"]
            .as_str()
            .unwrap()
            .rsplit('/')
            .next()
            .unwrap()
            .to_string();
        let t0 = Instant::now();
        a.kind("window", 30.0);
        println!("  taken over {} after the stop", secs(t0));
        assert!(
            until(10.0, || camlog(&d, wp, "clock") == 1),
            "the window's clock"
        );
        assert_eq!(camlog(&d, wp, "connected"), 1);
        assert_eq!(camlog(&d, a.pid(), "clock"), 0);
        key(&mut a, &clip);
        assert!(w.alive());
        assert!(w.close().success(), "{}", w.out());
        a.kind("headless", 20.0);
        assert!(a.close().success(), "{}", a.stderr());
    }

    /// The lease: the window dies (SIGKILL) while A has lent it the camera and waits for A's export; no more asks, so
    /// A's wait lapses (`host::LEASE`, 15 s from the last ask): the camera A's again, connected again without the
    /// clock (A had a session), its export going on, new renders taken again.
    fn lease() {
        let t = Tmp::new("lease");
        let d = t.d.clone();
        let src = long(&d);
        let ep = t.sock("e1");
        let mut a = t.mcp(&ep, &d, false);
        let id = a.kind("headless", 30.0)["host"]["id"].clone();
        let ap = a.pid();
        assert_eq!(a.ok("camera_connect", json!({}))["connection"], "on");
        let j = exporting(&mut a, &src);
        let mut w = t.window("lease", &ep, &d, &d);
        let wp = w.pid();
        assert!(until(60.0, || log(&d).contains(LENDS)), "{}", log(&d));
        assert!(
            until(10.0, || camlog(&d, wp, "connected") == 1),
            "the window's connect"
        );
        assert_eq!(a.ok("camera_status", json!({}))["connection"], "off");
        // SAFETY: kill(2) on the window this test started, not reaped yet
        assert_eq!(unsafe { libc::kill(wp as i32, libc::SIGKILL) }, 0);
        w.wait(Duration::from_secs(5));
        let t0 = Instant::now();
        let back = "x5desk's window no longer waits to take over: the camera is this host's again";
        assert!(until(30.0, || log(&d).contains(back)), "{}", log(&d));
        let took = t0.elapsed();
        println!("  the wait lapsed {} after the kill", secs(t0));
        assert!(
            took > Duration::from_secs(9),
            "not before the lease: {took:?}"
        );
        assert!(
            until(10.0, || camlog(&d, ap, "connected") == 2),
            "A connects again"
        );
        assert_eq!(a.ok("camera_status", json!({}))["connection"], "on");
        assert_eq!(camlog(&d, ap, "clock"), 0, "without the clock");
        let f0 = a.ok("job_status", json!({ "job": j }))["frames_done"]
            .as_u64()
            .unwrap();
        // the lapse did not end it: still running (`long` lasts about 60 s here), or done on a far faster machine
        let v = a.until(&j, 60, |v| {
            v["state"] != "running" || v["frames_done"].as_u64().is_some_and(|n| n > f0 + 2)
        });
        let n = v["frames_done"].as_u64().unwrap_or_default();
        assert!(
            (v["state"] == "running" || v["state"] == "done") && n > f0,
            "{v}"
        );
        let note = v["note"].as_str().unwrap_or_default();
        let ended = [mcp::host::LEASED, mcp::host::TOOK, mcp::renders::GONE];
        assert!(!ended.contains(&note), "{v}");
        let x = json!({ "path": src, "preset": "pano57", "raft": false, "stabilisation": "off" });
        let j2 = a.ok("export", x)["job"].clone();
        assert_eq!(a.kind("headless", 5.0)["host"]["id"], id);
        a.ok("job_cancel", json!({ "job": j2 }));
        a.ok("job_cancel", json!({ "job": j }));
        assert!(a.close().success(), "{}", a.stderr());
    }

    /// Forced (the hook's `takenow`) while A runs an agent's recording: A yields at once, its recording stopped
    /// (`stop_own`, its clip on the shared card), the window hosts and connects with the clock.
    fn force() {
        let t = Tmp::new("force");
        let d = t.d.clone();
        let ep = t.sock("e1");
        let mut a = t.mcp(&ep, &d, false);
        a.kind("headless", 30.0);
        assert_eq!(a.ok("camera_connect", json!({}))["connection"], "on");
        a.ok("capture_mode", json!({ "mode": "VIDEO_NORMAL" }));
        assert_eq!(
            a.ok("capture_record", json!({ "action": "start" }))["capturing"],
            true
        );
        let go = t.t.join("go");
        let mut w = t.window_with("force", &ep, &d, &d, &format!(",takenow={}", go.display()));
        let wp = w.pid();
        assert!(
            until(60.0, || log(&d)
                .contains(&format!("{WAITS} (its recording)"))),
            "{}",
            log(&d)
        );
        assert_eq!(camlog(&d, wp, "connected"), 0);
        std::fs::write(&go, b"").unwrap();
        a.kind("window", 30.0);
        let l = log(&d);
        assert!(l.contains(
            "yields to x5desk's window, which took over: renders cancelled, its recording stopped"
        ));
        let stop = "stopped the recording this host started: ";
        let clip = l
            .split(stop)
            .nth(1)
            .and_then(|x| x.lines().next())
            .unwrap_or_else(|| panic!("{l}"));
        let clip = clip.rsplit('/').next().unwrap().to_string();
        assert!(
            until(10.0, || camlog(&d, wp, "clock") == 1),
            "the window's clock"
        );
        let c = a.ok("capture_status", json!({}));
        assert_eq!(c["capturing"], false, "{c}");
        key(&mut a, &clip);
        assert!(w.close().success(), "{}", w.out());
        a.kind("headless", 20.0);
        assert!(a.close().success(), "{}", a.stderr());
    }

    /// SIGKILL to the hosting window (§8 step 6): a front finds its socket stale and hosts headless; the export its
    /// render worker ran settled as its host's leaving it (`renders::GONE`), the worker gone; the agents' download it
    /// had on its (slow) lane waits for the camera and, after `camera_connect`, resumes from what the sidecar kept at
    /// the kill and ends whole.
    fn kill() {
        let t = Tmp::new("kill");
        let d = t.d.clone();
        let src = long(&d);
        let ep = t.sock("e1");
        let mut w = t.window_with("kill", &ep, &d, &d, ",drate=0.05");
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let mut a = t.mcp(&ep, &d, false);
        a.kind("window", 30.0);
        let je = exporting(&mut a, &src);
        let wk = worker(&d.join("mcp.log")).expect("the worker in the log");
        let n = "VID_20260116_152935_00_603.insv";
        let k = key(&mut a, n);
        let jd = a.ok("album_download", json!({ "keys": [k] }))["job"].clone();
        let v = a.until(&jd, 30, |v| v["done_bytes"].as_u64().is_some_and(|b| b > 0));
        assert_eq!(v["state"], "running", "{v}");
        // some of it in the sidecar (saved with the total, nothing done, then at most every second as bytes come)
        let agent = d.join("agent");
        assert!(
            until(30.0, || sidecar(&agent).is_some_and(|s| s.1 > 0)),
            "{:?}",
            sidecar(&agent)
        );
        // SAFETY: kill(2) on the window this test started, not reaped yet
        assert_eq!(unsafe { libc::kill(w.pid() as i32, libc::SIGKILL) }, 0);
        w.wait(Duration::from_secs(5));
        // what the sidecar kept at the kill: nobody writes it until the download resumes
        let (file, from) = sidecar(&agent).expect("the sidecar after the kill");
        assert!(from > 0, "{file}");
        let t0 = Instant::now();
        a.kind("headless", 20.0);
        println!("  a front hosts {} after the SIGKILL", secs(t0));
        let v = a.ok("job_status", json!({ "job": je }));
        assert_eq!(
            (&v["state"], &v["note"]),
            (&json!("cancelled"), &json!(mcp::renders::GONE)),
            "{v}"
        );
        let part = PathBuf::from(format!("{}.part", v["path"].as_str().unwrap()));
        assert!(!part.exists(), "its .part settled");
        assert!(
            until(5.0, || gone(wk)),
            "the worker ended at its stdin's end"
        );
        let v = a.ok("job_status", json!({ "job": jd }));
        assert_eq!(
            (&v["state"], &v["note"]),
            (
                &json!("queued"),
                &json!("waits for the camera: call camera_connect")
            )
        );
        assert_eq!(
            a.ok("camera_connect", json!({}))["connection"],
            "on",
            "usb.lock free"
        );
        // resumed: A's first GET of that file from where the sidecar said (one started anew GETs from 0)
        let ap = a.pid();
        assert!(
            until(30.0, || !gets(&d, ap, &file).is_empty()),
            "no GET of {file} by A"
        );
        let g = gets(&d, ap, &file);
        assert_eq!(g[0], from, "resumed where the kill left it: {g:?}");
        println!("  resumed at {from} B of {file}");
        let r = a.ok_in("job_wait", json!({ "job": jd, "wait_s": 60 }), 70);
        assert_eq!(r["state"], "done", "{r}");
        whole(&r, &d.join("agent"));
        assert!(a.close().success(), "{}", a.stderr());
    }

    /// The quit question's stderr lines in the window's output `o`: its lines when it showed (`x5desk: quit: …`, not
    /// its answers, Quit when done's wait nor the session's end).
    fn asked(o: &str) -> Vec<&str> {
        let not = ["answered ", "the ", "waiting: "];
        (o.lines())
            .filter_map(|l| l.strip_prefix("x5desk: quit: "))
            .filter(|l| !not.iter().any(|n| l.starts_with(n)))
            .collect()
    }

    /// The window `name` on endpoint `ep` with the case's dirs, a close as by its close button once `<t>/ask` exists,
    /// its quit question answered `answer` (`quitq=`, one answer per showing); `more` more of the hook's tokens.
    fn asking(t: &Tmp, name: &str, ep: &Path, answer: &str, more: &str) -> Win {
        let ask = t.t.join("ask");
        let more = format!(",askclose={},quitq={answer}{more}", ask.display());
        t.window_with(name, ep, &t.d, &t.d, &more)
    }

    /// The close as by the close button: `<t>/ask` written.
    fn ask(t: &Tmp) {
        std::fs::write(t.t.join("ask"), b"").unwrap()
    }

    /// A tool error's text.
    fn error(r: &Value) -> String {
        assert_eq!(r["result"]["isError"], true, "{r}");
        r["result"]["content"][0]["text"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    }

    /// An agent's export of synth1800 runs in the window's worker, then a close as by the close button, answered each
    /// way (one answer per showing; Quit when done's wait shows anew): `cancel` leaves the window and the export
    /// running and agents' calls answered (a hook's close afterwards asks nothing); `now`, with an agent's slow
    /// download beside the export (two lines: the export, the downloads' note), closes at once, the export settled as
    /// the window's close, the download left for the next host, the endpoint handed back to a front; `when-done` keeps
    /// the window open with agents' new calls refused as the window quits (job tools answered) until the export ends
    /// (here by the agent's `job_cancel`), then closes by itself and hands back; `when-done+cancel` lets agents on
    /// again and leaves the window and the export running; `when-done+now` closes at once.
    fn quit() {
        for answer in [
            "cancel",
            "now",
            "when-done",
            "when-done+cancel",
            "when-done+now",
        ] {
            // short: the endpoint's path fits sun_path
            let name = format!(
                "quit-{}",
                answer.replace("when-done", "wd").replace('+', "-")
            );
            let t = Tmp::new(&name);
            let d = t.d.clone();
            let src = long(&d);
            let file = src.file_stem().unwrap().to_string_lossy().to_string();
            let ep = t.sock("e1");
            // `now`: the simulated camera slow, for a download that outlasts the window
            let more = if answer == "now" { ",drate=0.02" } else { "" };
            let mut w = asking(&t, &name, &ep, answer, more);
            assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
            let mut a = t.mcp(&ep, &d, false);
            a.kind("window", 30.0);
            let j = exporting(&mut a, &src);
            let jd = (answer == "now").then(|| {
                let k = key(&mut a, "VID_20260116_152935_00_603.insv");
                let jd = a.ok("album_download", json!({ "keys": [k] }))["job"].clone();
                let v = a.until(&jd, 30, |v| v["done_bytes"].as_u64().is_some_and(|b| b > 0));
                assert_eq!(v["state"], "running", "{v}");
                jd
            });
            let t0 = Instant::now();
            ask(&t);
            let last = answer.rsplit('+').next().unwrap();
            let o = w.said(&format!("x5desk: quit: answered {last}"), 30.0);
            let q = asked(&o);
            println!("  {answer}: asked in {}: {q:?}", secs(t0));
            assert_eq!(q.len(), 1, "{o}");
            let line = format!("An agent's export {file}_pano57.mp4: ");
            let body: Vec<&str> = q[0].split("; ").collect();
            assert!(body[0].starts_with(&line) && body[0].ends_with(" %"), "{o}");
            match jd {
                Some(_) => assert_eq!(
                    body[1..],
                    ["Downloads continue when an agent next uses x5desk"],
                    "{o}"
                ),
                None => assert_eq!(body.len(), 1, "{o}"),
            }
            if answer.starts_with("when-done+") {
                let wl = o
                    .lines()
                    .find_map(|l| l.strip_prefix("x5desk: quit: waiting: "));
                assert!(
                    wl.is_some_and(|l| l.starts_with(&line)),
                    "its wait shown: {o}"
                );
            }
            match answer {
                "cancel" | "when-done+cancel" => {
                    // agents' calls answered (Quit when done's wait refuses camera_status), the window and the export
                    // going on
                    a.ok("camera_status", json!({}));
                    std::thread::sleep(Duration::from_secs(2));
                    assert!(w.alive(), "the window stays:\n{}", w.out());
                    let v = a.ok("job_status", json!({ "job": j }));
                    assert_eq!(v["state"], "running", "the export goes on: {v}");
                    a.kind("window", 5.0);
                    // a hook's close asks nothing
                    assert!(w.close().success(), "{}", w.out());
                    assert_eq!(asked(&w.out()).len(), 1, "{}", w.out());
                    a.kind("headless", 20.0);
                    let v = a.ok("job_status", json!({ "job": j }));
                    assert_eq!(v["note"], "x5desk's window closed", "{v}");
                }
                "now" | "when-done+now" => {
                    let x = w.wait(END);
                    assert!(x.success(), "{x:?}:\n{}", w.out());
                    println!("  {answer}: closed {} after the ask", secs(t0));
                    assert!(
                        w.out()
                            .contains("x5desk: agents: the endpoint handed back in"),
                        "{}",
                        w.out()
                    );
                    a.kind("headless", 20.0);
                    let v = a.ok("job_status", json!({ "job": j }));
                    assert_eq!(
                        (&v["state"], &v["note"]),
                        (&json!("cancelled"), &json!("x5desk's window closed")),
                        "{v}"
                    );
                    let part = PathBuf::from(format!("{}.part", v["path"].as_str().unwrap()));
                    assert!(!part.exists(), "its .part settled: {}", part.display());
                    if let Some(jd) = &jd {
                        let v = a.ok("job_status", json!({ "job": jd }));
                        assert_eq!(v["finished"], false, "the download goes on later: {v}");
                    }
                }
                _ => {
                    // new calls refused while it waits, saying the window quits (not Pause's way back), the export
                    // going on, the job tools answered
                    let st = json!({ "path": src, "output": 360, "width": 1280, "raft": false, "time_s": 1 });
                    let e = error(&a.call_in("render_still", st, 30));
                    assert!(
                        e.contains("quits once its running work ends") && !e.contains("Activity"),
                        "{e}"
                    );
                    let v = a.ok("job_status", json!({ "job": j }));
                    assert_eq!(v["state"], "running", "{v}");
                    assert!(w.alive(), "it waits:\n{}", w.out());
                    // it closes by itself once the export ended: the agent's own cancel, not the window's close
                    a.ok("job_cancel", json!({ "job": j }));
                    let x = w.wait(Duration::from_secs(20) + END);
                    assert!(x.success(), "{x:?}:\n{}", w.out());
                    println!("  when-done: closed by itself {} after the ask", secs(t0));
                    let o = w.out();
                    assert!(o.contains("x5desk: quit: the work is done; closing"), "{o}");
                    assert!(
                        o.contains("x5desk: agents: the endpoint handed back in"),
                        "{o}"
                    );
                    a.kind("headless", 20.0);
                    let v = a.ok("job_status", json!({ "job": j }));
                    assert_eq!(v["state"], "cancelled", "{v}");
                    assert_ne!(v["note"], "x5desk's window closed", "{v}");
                }
            }
            assert!(!w.out().contains("x5desk export:"), "{}", w.out());
            assert!(a.close().success(), "{}", a.stderr());
        }
    }

    /// The album's keys as `k` lists them.
    fn album_keys(k: &mut Kid) -> Vec<Value> {
        let l = k.ok("album_list", json!({ "limit": 500 }));
        (l["items"].as_array().unwrap().iter())
            .map(|i| i["key"].clone())
            .collect()
    }

    /// An agent's recording through the window on the simulated camera: untimed, listed with its time and stopped by
    /// Quit now, or by the close Quit when done makes at once (an untimed one is not waited for); timed, listed with
    /// its timer, Quit when done waits for its timer's own stop, then closes. Each time one clip more on the shared
    /// card, the camera free and not capturing for the next host.
    fn quit_rec() {
        for (answer, timed) in [("now", false), ("when-done", false), ("when-done", true)] {
            let a = answer.replace("when-done", "wd");
            let name = format!("quitrec-{a}{}", if timed { "-t" } else { "" });
            let t = Tmp::new(&name);
            let d = t.d.clone();
            let ep = t.sock("e1");
            let mut w = asking(&t, &name, &ep, answer, "");
            assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
            let mut a = t.mcp(&ep, &d, false);
            a.kind("window", 30.0);
            a.ok("capture_mode", json!({ "mode": "VIDEO_NORMAL" }));
            let before = album_keys(&mut a);
            // a timed start's call waits for the clip: another client's, its answer not read
            let mut b = timed.then(|| t.mcp(&ep, &d, false));
            match &mut b {
                Some(b) => {
                    b.kind("window", 30.0);
                    let r = json!({ "action": "start", "seconds": 6 });
                    b.request(
                        "tools/call",
                        json!({ "name": "capture_record", "arguments": r }),
                    );
                    let on = until(20.0, || {
                        a.ok("capture_status", json!({}))["capturing"] == true
                    });
                    assert!(on, "capturing: {}", log(&d));
                }
                None => assert_eq!(
                    a.ok("capture_record", json!({ "action": "start" }))["capturing"],
                    true
                ),
            }
            std::thread::sleep(Duration::from_secs(1));
            let t0 = Instant::now();
            ask(&t);
            let o = w.said(&format!("x5desk: quit: answered {answer}"), 30.0);
            let q = asked(&o);
            println!("  {name}: asked: {q:?}");
            assert!(
                q.len() == 1 && q[0].starts_with("A recording an agent started: 0:0"),
                "{o}"
            );
            assert_eq!(q[0].contains(", its timer stops it in 0:0"), timed, "{o}");
            let x = w.wait(Duration::from_secs(20) + END);
            let took = t0.elapsed();
            println!("  {name}: closed {} after the ask", secs(t0));
            assert!(x.success(), "{x:?}:\n{}", w.out());
            if answer == "when-done" {
                let o = w.out();
                assert!(o.contains("x5desk: quit: the work is done; closing"), "{o}");
            }
            let l = log(&d);
            let stop = "stopped the recording this host started: ";
            match timed {
                // the timer's own stop waited for, not the close's
                true => {
                    assert!(took >= Duration::from_secs(2), "{took:?}:\n{}", w.out());
                    assert!(
                        l.contains("timed stop of capture ") && !l.contains(stop),
                        "{l}"
                    );
                }
                false => assert!(l.contains(stop), "{l}"),
            }
            a.kind("headless", 20.0);
            assert_eq!(a.ok("camera_connect", json!({}))["connection"], "on");
            assert_eq!(a.ok("capture_status", json!({}))["capturing"], false);
            let after = album_keys(&mut a);
            let new: Vec<_> = after.iter().filter(|k| !before.contains(k)).collect();
            assert_eq!(new.len(), 1, "one clip more on the card: {new:?}");
            assert!(a.close().success(), "{}", a.stderr());
            drop(b);
        }
    }

    /// The user's own export (the hook's `export=` of the file shown, queued once `exportfile=`'s file is there) is
    /// listed; Quit now cancels one of synth1800 as any close cancels it (no file and no `.part` in its folder, no end
    /// said); Quit when done waits for one of synth72 to end done, its file whole, then closes by itself (the run's own
    /// end at its queue's put off: `xover=2`).
    fn quit_exp() {
        for answer in ["now", "when-done"] {
            let name = format!("quitexp-{}", answer.replace("when-done", "wd"));
            let t = Tmp::new(&name);
            let d = t.d.clone();
            let (src, xover) = match answer {
                "now" => (long(&d), ""),
                _ => (short(&d), ",xover=2"),
            };
            let ep = t.sock("e1");
            let (go, out) = (t.t.join("go"), t.t.join("out"));
            std::fs::create_dir_all(&out).unwrap();
            let ask = t.t.join("ask");
            let more = format!(
                ",askclose={},quitq={answer},stab=off,export=flat1080,exportfile={},dest={}{xover}",
                ask.display(),
                go.display(),
                out.display()
            );
            let mut w = t.window_at(&name, Some(&ep), &d, &d, &more, &[&src]);
            w.said("x5desk: exportfile: the exports wait for", 60.0);
            std::fs::write(&go, b"").unwrap();
            w.said("x5desk: exportfile: queued, 1 running or waiting", 30.0);
            let t0 = Instant::now();
            std::fs::write(&ask, b"").unwrap();
            let o = w.said(&format!("x5desk: quit: answered {answer}"), 30.0);
            let q = asked(&o);
            println!("  {answer}: asked: {q:?}");
            assert_eq!(q, ["Your export: 1 running"], "{o}");
            let x = w.wait(Duration::from_secs(120) + END);
            let o = w.out();
            assert!(x.success(), "{x:?}:\n{o}");
            println!("  {answer}: closed {} after the ask", secs(t0));
            let left: Vec<_> = std::fs::read_dir(&out)
                .unwrap()
                .flatten()
                .map(|e| e.path())
                .collect();
            match answer {
                "now" => {
                    assert!(!o.contains("x5desk export:"), "{o}");
                    assert!(left.is_empty(), "nothing of the export left: {left:?}");
                }
                _ => {
                    // the end said by the UI half of the pass whose `logic` saw the export over and closed
                    assert!(
                        o.contains("x5desk: quit: waiting: Your export: 1 running")
                            && o.contains("x5desk: quit: the work is done; closing"),
                        "{o}"
                    );
                    let end = (o.lines().find(|l| l.starts_with("x5desk export:")))
                        .unwrap_or_else(|| panic!("no end said: {o}"));
                    assert!(end.contains(": done, "), "{o}");
                    let f = PathBuf::from(end.rsplit_once(" → ").unwrap().1);
                    assert_eq!(left, [f], "its file whole, alone: {o}");
                    assert!(
                        o.contains("x5desk: agents: the endpoint handed back in"),
                        "{o}"
                    );
                }
            }
        }
    }

    /// The question as it shows: a screenshot (`X5DESK_SHOT`, which waits for the question under `askclose=`) over the
    /// user's export of synth1800 asked about, nobody answering; the screenshot's close then goes through without
    /// asking again, the export cancelled (its PNG at the window's size; copied into `X5_WINDOW_SHOTS=<dir>` when that
    /// is set, to look at).
    fn quit_shot() {
        let t = Tmp::new("quitshot");
        let d = t.d.clone();
        let src = long(&d);
        let ep = t.sock("e1");
        let (go, out, png) = (t.t.join("go"), t.t.join("out"), t.t.join("q.png"));
        std::fs::create_dir_all(&out).unwrap();
        let more = format!(
            ",askclose={},stab=off,export=flat1080,exportfile={},dest={},xover=0",
            t.t.join("ask").display(),
            go.display(),
            out.display()
        );
        // taken once the window is ready and the question has shown (faded in: `askclose=` makes the shot wait)
        let env = [
            ("X5DESK_SHOT", png.as_os_str()),
            ("X5DESK_SHOT_AFTER", std::ffi::OsStr::new("1")),
        ];
        let t0 = Instant::now();
        let mut w = t.window_env("quitshot", Some(&ep), &d, &d, &more, &[&src], &env);
        w.said("x5desk: exportfile: the exports wait for", 60.0);
        std::fs::write(&go, b"").unwrap();
        w.said("x5desk: exportfile: queued, 1 running or waiting", 30.0);
        ask(&t);
        w.said("x5desk: quit: Your export: 1 running", 30.0);
        println!("  asked {} after the start", secs(t0));
        let x = w.wait(Duration::from_secs(150) + END);
        let o = w.out();
        assert!(x.success(), "{x:?}:\n{o}");
        let at = |s: &str| o.find(s).unwrap_or_else(|| panic!("no {s:?}:\n{o}"));
        assert!(
            at("x5desk: quit: Your export") < at("x5desk: screenshot "),
            "the question shows first: {o}"
        );
        assert_eq!(
            asked(&o).len(),
            1,
            "the screenshot's close asks nothing: {o}"
        );
        assert!(!o.contains("x5desk: quit: answered"), "{o}");
        let l = o
            .lines()
            .find_map(|l| l.strip_prefix("x5desk: screenshot "))
            .unwrap();
        let (wh, p) = l.split_once(" → ").unwrap();
        let (sw, sh) = wh.split_once(" × ").unwrap();
        assert_eq!(Path::new(p), png, "{o}");
        let b = std::fs::read(&png).unwrap();
        assert_eq!(&b[1..4], b"PNG");
        let dim = |i: usize| u32::from_be_bytes(b[i..i + 4].try_into().unwrap());
        assert_eq!(
            (dim(16), dim(20)),
            (sw.parse().unwrap(), sh.parse().unwrap())
        );
        println!("  the question's screenshot: {wh}");
        if let Some(k) = std::env::var_os("X5_WINDOW_SHOTS") {
            let k = Path::new(&k).join("quitshot.png");
            std::fs::copy(&png, &k).unwrap();
            println!("  kept as {}", k.display());
        }
        let left: Vec<_> = std::fs::read_dir(&out).unwrap().flatten().collect();
        assert!(left.is_empty(), "the export cancelled: {left:?}");
    }

    /// With nothing a quit would end a close as by the close button goes straight on: no question, the endpoint handed
    /// back; also while an agent's download runs (not asked about: downloads go on with the next host, not cancelled).
    fn no_quit() {
        for dl in [false, true] {
            let name = if dl { "noquit-dl" } else { "noquit" };
            let t = Tmp::new(name);
            let d = t.d.clone();
            let ep = t.sock("e1");
            let more = if dl { ",drate=0.02" } else { "" };
            let mut w = asking(&t, name, &ep, "cancel", more);
            assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
            let mut a = t.mcp(&ep, &d, false);
            a.kind("window", 30.0);
            let jd = dl.then(|| {
                let k = key(&mut a, "VID_20260116_152935_00_603.insv");
                let jd = a.ok("album_download", json!({ "keys": [k] }))["job"].clone();
                let v = a.until(&jd, 30, |v| v["done_bytes"].as_u64().is_some_and(|b| b > 0));
                assert_eq!(v["state"], "running", "{v}");
                jd
            });
            ask(&t);
            let x = w.wait(END);
            assert!(x.success(), "{x:?}:\n{}", w.out());
            let o = w.out();
            assert!(!o.contains("x5desk: quit:"), "{o}");
            assert!(
                o.contains("x5desk: agents: the endpoint handed back in"),
                "{o}"
            );
            a.kind("headless", 20.0);
            if let Some(jd) = jd {
                let v = a.ok("job_status", json!({ "job": jd }));
                assert_eq!(v["finished"], false, "the download goes on later: {v}");
            }
            assert!(a.close().success(), "{}", a.stderr());
        }
    }

    /// While a headless host runs an agent's export the window waits as its client: only the user's exports count
    /// then. A close asks nothing, and the export goes on there; with the user's own export running in the window
    /// (`export=`, queued once `exportfile=`'s file is there) the close asks about that one alone, and Quit now closes.
    fn quit_client() {
        for user in [false, true] {
            let name = if user { "quitcl-exp" } else { "quitcl" };
            let t = Tmp::new(name);
            let d = t.d.clone();
            let src = long(&d);
            let ep = t.sock("e1");
            let mut a = t.mcp(&ep, &d, false);
            a.kind("headless", 30.0);
            let j = exporting(&mut a, &src);
            let (go, out) = (t.t.join("go"), t.t.join("out"));
            let mut w = match user {
                false => asking(&t, name, &ep, "now", ""),
                true => {
                    std::fs::create_dir_all(&out).unwrap();
                    let more = format!(
                        ",askclose={},quitq=now,stab=off,export=flat1080,exportfile={},dest={}",
                        t.t.join("ask").display(),
                        go.display(),
                        out.display()
                    );
                    t.window_at(name, Some(&ep), &d, &d, &more, &[&src])
                }
            };
            assert!(until(60.0, || log(&d).contains(WAITS)), "{}", log(&d));
            if user {
                w.said("x5desk: exportfile: the exports wait for", 60.0);
                std::fs::write(&go, b"").unwrap();
                w.said("x5desk: exportfile: queued, 1 running or waiting", 30.0);
            }
            ask(&t);
            let x = w.wait(END);
            assert!(x.success(), "{x:?}:\n{}", w.out());
            let o = w.out();
            assert!(o.contains("x5desk: askclose="), "{o}");
            match user {
                false => assert!(!o.contains("x5desk: quit:"), "{o}"),
                true => {
                    assert_eq!(asked(&o), ["Your export: 1 running"], "{o}");
                    assert!(o.contains("x5desk: quit: answered now"), "{o}");
                    let left: Vec<_> = std::fs::read_dir(&out).unwrap().flatten().collect();
                    assert!(left.is_empty(), "the user's export cancelled: {left:?}");
                }
            }
            let s = a.kind("headless", 20.0);
            assert!(s["host"]["window"].is_null(), "{s}");
            let v = a.ok("job_status", json!({ "job": j }));
            assert_eq!(v["state"], "running", "{v}");
            a.ok("job_cancel", json!({ "job": j }));
            assert!(a.close().success(), "{}", a.stderr());
        }
    }

    /// The window streams to RTMP (the hook's `rtmp=` on the file it shows, to a port nothing listens on here: its
    /// publisher keeps trying, so the stream runs) and holds an agent's export back meanwhile: the question says the
    /// export waits for the stream, which ends with x5desk, and Quit when done waits for neither (the question is
    /// modal: nobody could stop the stream): the window closes by itself at once, the export settled as its close. The
    /// close waits for the Library to be idle (the user's `export=` gated by an `exportfile=` that never comes says
    /// so, and asks nothing): a close during the player's first RAFT stitch, burn tuning its kernels, would wait for
    /// that past the exit's bound.
    fn quit_rtmp() {
        let t = Tmp::new("quitrtmp");
        let d = t.d.clone();
        let src = synth(&d);
        let file = src.file_stem().unwrap().to_string_lossy().to_string();
        let ep = t.sock("e1");
        let port = (std::net::TcpListener::bind("127.0.0.1:0").unwrap())
            .local_addr()
            .unwrap()
            .port();
        let more = format!(
            ",askclose={},quitq=when-done,stab=off,rtmp=rtmp://127.0.0.1:{port}/live/k,export=flat1080,\
             exportfile={}",
            t.t.join("ask").display(),
            t.t.join("never").display()
        );
        let mut w = t.window_at("quitrtmp", Some(&ep), &d, &d, &more, &[&short(&d)]);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        w.said("x5desk: exportfile: the exports wait for", 60.0);
        let mut a = t.mcp(&ep, &d, false);
        a.kind("window", 30.0);
        let x = json!({ "path": src, "preset": "pano57", "raft": false, "stabilisation": "off" });
        // once the stream runs (asked again until the export is held back)
        let end = Instant::now() + Duration::from_secs(60);
        let (j, v) = loop {
            let r = a.call_in("export", x.clone(), 120);
            assert_eq!(r["result"]["isError"], false, "{r}");
            let j = data(&r)["job"].clone();
            let v = a.ok("job_status", json!({ "job": j }));
            if v["phase"] == "window_encoding" {
                break (j, v);
            }
            assert!(Instant::now() < end, "never held back: {v}\n{}", w.out());
            a.ok("job_cancel", json!({ "job": j }));
            std::thread::sleep(Duration::from_millis(300));
        };
        let held = "x5desk's window is encoding: its live stream (RTMP)";
        assert_eq!(v["waiting_for"], held, "{v}");
        let t0 = Instant::now();
        ask(&t);
        let x = w.wait(Duration::from_secs(20) + END);
        let o = w.out();
        assert!(x.success(), "{x:?}:\n{o}");
        println!("  closed {} after the ask", secs(t0));
        // Go live is on: the outputs' line after the export's
        let line = format!(
            "An agent's export {file}_pano57.mp4: waits for your RTMP stream, which ends with x5desk; Live outputs: \
             they stop"
        );
        assert_eq!(asked(&o), [line], "{o}");
        assert!(
            o.contains("x5desk: quit: answered when-done")
                && o.contains("x5desk: quit: the work is done; closing"),
            "{o}"
        );
        assert!(
            o.contains("x5desk: agents: the endpoint handed back in"),
            "{o}"
        );
        a.kind("headless", 20.0);
        let v = a.ok("job_status", json!({ "job": j }));
        assert_eq!(
            (&v["state"], &v["note"]),
            (&json!("cancelled"), &json!("x5desk's window closed")),
            "{v}"
        );
        assert!(a.close().success(), "{}", a.stderr());
    }

    /// The UI passes the window said it had drawn when it went hidden (`hidden`) or showed again.
    fn passes(o: &str, what: &str) -> Option<u64> {
        let p = format!("x5desk: window: {what} after ");
        let l = o.lines().find_map(|l| l.strip_prefix(p.as_str()))?;
        l.split(' ').next()?.parse().ok()
    }

    /// The window minimised (`min=`): its host-thread tools answer while it draws no UI pass (`status`, its `window`
    /// not shown, `camera_status`, `job_list`, an `album_download` done); an agent's export runs; a close asked
    /// meanwhile restores it, which then shows the question (UI passes drawn only after it showed again; on macOS
    /// AppKit's occlusion read by the passes that ran while it was hidden, whatever AppKit said, but not at frame
    /// rate; the window focused again once it shows; answered `cancel`: `status` says it is shown, a hook's close
    /// settles the export).
    fn hidden() {
        let t = Tmp::new("hidden");
        let d = t.d.clone();
        let src = long(&d);
        let ep = t.sock("e1");
        let mut w = asking(&t, "hidden", &ep, "cancel", ",min=2");
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let mut a = t.mcp(&ep, &d, false);
        a.kind("window", 30.0);
        let o = w.said("x5desk: window: hidden after ", 30.0);
        let th = Instant::now();
        let n = passes(&o, "hidden").unwrap();
        println!("  hidden after {n} UI passes");
        let s = a.kind("window", 5.0);
        assert_eq!(s["host"]["window"]["shown"], false, "{s}");
        assert_eq!(a.ok("camera_status", json!({}))["connection"], "on");
        a.ok("job_list", json!({}));
        let k = key(&mut a, "VID_20260116_152935_00_603.insv");
        let jd = a.ok("album_download", json!({ "keys": [k] }))["job"].clone();
        let r = a.ok("job_wait", json!({ "job": jd, "wait_s": 30 }));
        assert_eq!(r["state"], "done", "{r}");
        let j = exporting(&mut a, &src);
        let o = w.out();
        assert!(
            !o.contains("x5desk: window: shown again"),
            "still hidden: {o}"
        );
        ask(&t);
        w.said("x5desk: window: shown again", 30.0);
        // how long it was hidden, give or take the 50 ms of each look
        let hid = th.elapsed().as_secs_f64();
        println!("  shown again {hid:.1} s after it hid");
        let o = w.said("x5desk: quit: answered cancel", 30.0);
        let shown = passes(&o, "shown again").unwrap_or_else(|| panic!("not shown again: {o}"));
        assert_eq!(shown, n, "no UI pass while hidden: {o}");
        // macOS: AppKit's occlusion read while no UI pass ran (`main::hidden`: the player's timer repaints then), but
        // not at frame rate: one asking for a repaint each time spins (eframe sleeps 10 ms a minimised pass; seen here:
        // 53 in 2.0 s), while the wakes of workers and agents' calls come a few times a second (here 6 in 2.1 s)
        #[cfg(target_os = "macos")]
        {
            let l = o
                .lines()
                .find(|l| l.starts_with("x5desk: window: shown again after "))
                .unwrap();
            let k: u64 = (l.split("; read ").nth(1))
                .and_then(|r| r.split(' ').next()?.parse().ok())
                .unwrap_or_else(|| panic!("no count: {l}"));
            println!("  AppKit's occlusion read {k} times while hidden");
            assert!(k > 0, "AppKit's occlusion read while hidden: {o}");
            assert!(
                (k as f64) < 10.0 * hid + 5.0,
                "no logic-only spin while hidden: {k} passes in {hid:.1} s: {o}"
            );
        }
        let o = w.said("x5desk: window: focused again once restored", 10.0);
        let at = |s: &str| o.find(s).unwrap();
        assert!(
            at("x5desk: window: shown again") < at("x5desk: window: focused again"),
            "focused once it shows: {o}"
        );
        let q = asked(&o);
        assert!(
            q.len() == 1 && q[0].starts_with("An agent's export synth1800"),
            "{o}"
        );
        let on = until(10.0, || {
            a.kind("window", 5.0)["host"]["window"]["shown"] == true
        });
        assert!(on, "status: shown again");
        assert!(w.alive(), "{}", w.out());
        assert!(w.close().success(), "{}", w.out());
        a.kind("headless", 20.0);
        let v = a.ok("job_status", json!({ "job": j }));
        assert_eq!(v["note"], "x5desk's window closed", "{v}");
        assert!(a.close().success(), "{}", a.stderr());
    }

    /// Quit when done answered, then the window minimised (`min=`, some seconds after the answer): the wait goes on
    /// while it draws no UI pass (`status`: not shown; the export still running), and once the agent cancelled its
    /// export the window closes by itself still minimised (its logic pass looks every 250 ms, hidden too: no "shown
    /// again"), then hands back, the job the agent's cancel and not the window's close.
    fn hidden_wait() {
        // seconds from the window's start: past the ask's answer, before the export ends (it outlasts a case)
        const MIN: u64 = 15;
        let t = Tmp::new("hiddenwd");
        let d = t.d.clone();
        let src = long(&d);
        let ep = t.sock("e1");
        let mut w = asking(&t, "hiddenwd", &ep, "when-done", &format!(",min={MIN}"));
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let mut a = t.mcp(&ep, &d, false);
        a.kind("window", 30.0);
        let j = exporting(&mut a, &src);
        ask(&t);
        let o = w.said("x5desk: quit: answered when-done", 30.0);
        assert!(
            !o.contains("x5desk: window: hidden after"),
            "answered before it hid (min={MIN} too soon here): {o}"
        );
        let o = w.said("x5desk: window: hidden after ", 60.0);
        println!("  hidden after {} UI passes", passes(&o, "hidden").unwrap());
        let s = a.kind("window", 5.0);
        assert_eq!(s["host"]["window"]["shown"], false, "{s}");
        let v = a.ok("job_status", json!({ "job": j }));
        assert_eq!(v["state"], "running", "the export outlasts the hide: {v}");
        println!(
            "  the export at {} frames as the window hid",
            v["frames_done"]
        );
        let t0 = Instant::now();
        a.ok("job_cancel", json!({ "job": j }));
        let x = w.wait(Duration::from_secs(20) + END);
        let o = w.out();
        assert!(x.success(), "{x:?}:\n{o}");
        println!("  closed by itself {} after the agent's cancel", secs(t0));
        let at = |s: &str| o.find(s).unwrap_or_else(|| panic!("no {s:?}: {o}"));
        assert!(
            at("x5desk: window: hidden after") < at("x5desk: quit: the work is done; closing"),
            "{o}"
        );
        assert!(
            !o.contains("x5desk: window: shown again"),
            "closed while hidden: {o}"
        );
        at("x5desk: agents: the endpoint handed back in");
        a.kind("headless", 20.0);
        let v = a.ok("job_status", json!({ "job": j }));
        assert_eq!(v["state"], "cancelled", "{v}");
        assert_ne!(v["note"], "x5desk's window closed", "{v}");
        assert!(a.close().success(), "{}", a.stderr());
    }

    /// macOS: the app menu's Quit, pressed as Cmd-Q presses it (`askquit=`, from the main thread's run loop), asks, and
    /// so does its item performed through the menu bar (`menu=app.quit`: the bar's Quit, rerouted); so does a plain
    /// kAEQuitApplication to the window's pid (the window's own, `aequit=`, through the Apple event
    /// manager as the Dock's; and the test's, where sending one needs no consent prompt), also while the app is hidden
    /// (`hide=`, as by Cmd-H: it is unhidden to ask); each such quit's handler says what it did to show the window
    /// (`x5desk: finder: quit: …`: unhidden only the hidden app). A kAEOpenDocuments (`aeopen=`) still reaches the
    /// window beside the quit handler; once the Library is idle with that file, and the window then minimised with
    /// another app in front (`minfile=`'s `away`), one whose reason is a logout (kAEReallyLogOut) goes on to AppKit's
    /// quit without asking and without the handler that shows the window (no handler's line), `on_exit` handing the
    /// endpoint back and settling the agent's export as the window's close.
    #[cfg(target_os = "macos")]
    fn reroute() {
        let t = Tmp::new("reroute");
        let d = t.d.clone();
        let src = long(&d);
        let ep = t.sock("e1");
        let (menu, ev, hide) = (t.t.join("menu"), t.t.join("ev"), t.t.join("hide"));
        let (open, min, bar) = (t.t.join("open"), t.t.join("min"), t.t.join("bar"));
        let more = format!(
            ",askquit={},aequit={},hide={},aeopen={},minfile={},menu={}",
            menu.display(),
            ev.display(),
            hide.display(),
            open.display(),
            min.display(),
            bar.display()
        );
        let mut w = asking(&t, "reroute", &ep, "cancel", &more);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let mut a = t.mcp(&ep, &d, false);
        a.kind("window", 30.0);
        let j = exporting(&mut a, &src);
        let n = |w: &Win| w.out().matches("x5desk: quit: answered cancel").count();
        // the hook's event, its reason `why`: the file written whole (the hook reads and removes what it finds)
        let event = |why: &[u8]| {
            let tmp = t.t.join("ev.tmp");
            std::fs::write(&tmp, why).unwrap();
            std::fs::rename(&tmp, &ev).unwrap();
        };
        std::fs::write(&menu, b"").unwrap();
        assert!(
            until(30.0, || n(&w) == 1),
            "the menu's Quit asks:\n{}",
            w.out()
        );
        // the bar's Quit performed as a click performs it (`menu=`): the same rerouted item
        put(&bar, b"app.quit");
        assert!(
            until(30.0, || n(&w) == 2),
            "the bar's Quit asks:\n{}",
            w.out()
        );
        event(b"");
        assert!(
            until(30.0, || n(&w) == 3),
            "a plain quit event asks:\n{}",
            w.out()
        );
        let mut asks = 3;
        match ae::quit(w.pid(), None) {
            Err(e) => println!("  the test's own Apple event left out: {e}"),
            Ok(()) => {
                asks += 1;
                assert!(
                    until(30.0, || n(&w) == 4),
                    "the test's plain quit asks:\n{}",
                    w.out()
                );
            }
        }
        // the app hidden (Cmd-H): the Dock's Quit, a plain quit event, unhides it to ask (`hide:` from the main
        // thread's run loop always hides an app in a GUI session, so its line missing is a failure)
        std::fs::write(&hide, b"").unwrap();
        let hid = "x5desk: window: the app hidden";
        assert!(
            until(10.0, || w.out().contains(hid)),
            "the app hidden:\n{}",
            w.out()
        );
        let at = w.out().find(hid).unwrap();
        event(b"");
        asks += 1;
        assert!(
            until(30.0, || n(&w) == asks),
            "the hidden app's quit asks:\n{}",
            w.out()
        );
        let shown = until(10.0, || {
            (w.out()[at..]).contains("x5desk: window: the app shown")
        });
        assert!(shown, "the app unhidden to ask:\n{}", w.out());
        assert_eq!(asked(&w.out()).len(), asks, "{}", w.out());
        // each quit's handler: the hidden app's last
        let mut f = vec!["unhidden false, restored 0, the app activated"; asks - 1];
        f.push("unhidden true, restored 0, the app activated");
        assert_eq!(quits(&w.out()), f, "{}", w.out());
        assert!(w.alive());
        // Finder's Open: the file the agent exports, opened in the window (its handler kept beside the quit's); the
        // logout once the Library is idle with it (a close during the player's first RAFT stitch can outlast the
        // exit's bound in the teardown: TODO)
        let tmp = t.t.join("open.tmp");
        std::fs::write(&tmp, src.to_str().unwrap()).unwrap();
        std::fs::rename(&tmp, &open).unwrap();
        w.said(
            &format!("x5desk: finder: asked to open {}", src.display()),
            30.0,
        );
        let t1 = Instant::now();
        w.said(
            &format!("x5desk: finder: {} shown, the Library idle", src.display()),
            90.0,
        );
        println!(
            "  the Library idle with Finder's file {} after it opened",
            secs(t1)
        );
        // the logout with the window minimised and another app in front, as the pass sees it
        let at = w.out().len();
        put(&min, b"away");
        let m = "x5desk: minfile: windows miniaturized: 1; the app inactive";
        let shows = [
            "x5desk: window: hidden after",
            "x5desk: window: shown again",
        ];
        let app = [
            "x5desk: window: the app inactive",
            "x5desk: window: the app active",
        ];
        let ok = until(20.0, || w.out()[at..].contains(m))
            && until(10.0, || {
                let o = w.out();
                last_of(&o, &shows) == Some(shows[0]) && last_of(&o, &app) == Some(app[0])
            });
        assert!(
            ok,
            "the logout's window minimised, another app in front:\n{}",
            w.out()
        );
        let at = w.out().len();
        event(b"rlgo");
        let x = w.wait(END);
        let o = w.out();
        println!("  the logout's quit: {x:?}");
        // a session's end goes by no `finder::close`: no handler's line. (Restore code elsewhere goes unseen: AppKit
        // restores and activates after the process has ended, and winit closes the windows before `on_exit`.)
        assert!(
            !o[at..].contains("x5desk: finder: quit: "),
            "no handler at the logout: {o}"
        );
        assert!(
            o.contains("x5desk: quit: the session ends (rlgo): x5desk quits without asking"),
            "{o}"
        );
        assert_eq!(asked(&o).len(), asks, "no question at the logout: {o}");
        assert!(
            o.contains("x5desk: agents: the endpoint handed back in"),
            "{o}"
        );
        assert!(x.success(), "{x:?}:\n{o}");
        a.kind("headless", 20.0);
        let v = a.ok("job_status", json!({ "job": j }));
        assert_eq!(v["note"], "x5desk's window closed", "{v}");
        assert!(a.close().success(), "{}", a.stderr());
    }

    #[cfg(not(target_os = "macos"))]
    fn reroute() {
        println!("  macOS only");
    }

    /// macOS: a plain Quit while the window is minimised as by its yellow button (`minfile=`, AppKit's own minimise,
    /// which egui does not hear of) and an agent's export runs: the question is drawn (its lines said) and answered by
    /// its own buttons (`press=`). The pass's half is checked on its own (`askclose=`); the handler's here by its
    /// line, by its effects in `quithand`. The Dock's Quit (a plain kAEQuitApplication, the window's own by
    /// `aequit=`) with another app in front (`away`, seen by the pass first)
    /// and the app menu's Quit (Cmd-Q, `askquit=`) with x5desk in front have their handler restore the window and
    /// activate the app at once, work being unfinished (`x5desk: finder: quit: unhidden false, restored 1, …`, before
    /// the question's lines); a close the handler never saw (`askclose=`, the inbox's close alone) is restored by the
    /// pass, which asks AppKit whether the window is minimised (the window focused once it shows, which only that
    /// restore asks for). Answered Cancel twice: the window and the export stay, `status` says it is shown again, after
    /// the Dock's Quit the app is active again; then Quit now: the window closes, the export settled as its close, the
    /// endpoint handed back. Before, the pass held the close up but never restored the window (S9's check by hand:
    /// nothing happened until the user did). A locked screen or a sleeping display keeps the app from becoming active
    /// (x5desk in front for Cmd-Q, active again after the Dock's Quit): those two are then "not reached" ([`reached`]),
    /// the rest still checked.
    #[cfg(target_os = "macos")]
    fn quit_min() {
        let t = Tmp::new("quitmin");
        let d = t.d.clone();
        let src = long(&d);
        let ep = t.sock("e1");
        let (ev, menu) = (t.t.join("ev"), t.t.join("menu"));
        let (ask, min) = (t.t.join("ask"), t.t.join("min"));
        let more = format!(
            ",aequit={},askquit={},askclose={},minfile={}{}",
            ev.display(),
            menu.display(),
            ask.display(),
            min.display(),
            presses(&t)
        );
        let mut w = t.window_with("quitmin", &ep, &d, &d, &more);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let mut a = t.mcp(&ep, &d, false);
        a.kind("window", 30.0);
        let j = exporting(&mut a, &src);
        // what the hook says of its minimise a second later, from the main thread's run loop
        let said = |w: &Win| {
            let o = w.out();
            let v = o.lines().filter(|l| l.starts_with("x5desk: minfile: "));
            v.map(String::from).collect::<Vec<_>>()
        };
        let shown = |a: &mut Kid, on: bool| {
            until(10.0, || {
                a.kind("window", 5.0)["host"]["window"]["shown"] == on
            })
        };
        let app = [
            "x5desk: window: the app inactive",
            "x5desk: window: the app active",
        ];
        // each round: another app in front, the quit (the Dock's, the inbox's close alone, the menu's), the answer
        let rounds = [
            (true, "dock", "cancel"),
            (false, "close", "cancel"),
            (false, "menu", "now"),
        ];
        for (away, quit, answer) in rounds {
            let before = said(&w).len();
            put(&min, if away { b"away" } else { b"" });
            let done = until(20.0, || said(&w).len() > before);
            let l = said(&w).pop().unwrap_or_default();
            assert!(
                done && l.starts_with("x5desk: minfile: windows miniaturized: 1; the app "),
                "{quit}: minimised: {l:?}:\n{}",
                w.out()
            );
            let front = l.ends_with(" active");
            match quit {
                // another app in front, as the pass sees it: "the app active" after the quit is then news
                "dock" => {
                    assert!(!front, "another app in front: {}", w.out());
                    let ok = until(10.0, || last_of(&w.out(), &app) == Some(app[0]));
                    assert!(
                        ok,
                        "{quit}: the pass sees another app in front:\n{}",
                        w.out()
                    );
                }
                // x5desk in front as Cmd-Q comes: not so on a screen that shows nothing (not reached, the round runs)
                "menu" => reached(front, &format!("{quit}: x5desk in front: {l:?}"), &w),
                _ => {}
            }
            assert!(
                shown(&mut a, false),
                "{quit}: status: not shown:\n{}",
                w.out()
            );
            let (asks, t0, at) = (asked(&w.out()).len(), Instant::now(), w.out().len());
            match quit {
                "dock" => put(&ev, b""),
                "close" => std::fs::write(&ask, b"").unwrap(),
                _ => std::fs::write(&menu, b"").unwrap(),
            }
            // the handler says what it did at once, before the question is drawn
            if quit != "close" {
                let ok = until(10.0, || !quits(&w.out()[at..]).is_empty());
                let o = w.out();
                assert!(ok, "{quit}: no handler's line:\n{o}");
                let f = ["unhidden false, restored 1, the app activated"];
                assert_eq!(quits(&o[at..]), f, "{quit}: {o}");
            }
            let ok = until(30.0, || asked(&w.out()).len() > asks);
            let o = w.out();
            assert!(ok, "{quit}: a quit on the minimised window asks:\n{o}");
            println!("  {quit}: the question drawn {} after the quit", secs(t0));
            let q = asked(&o);
            assert!(
                q.len() == asks + 1 && q[asks].starts_with("An agent's export synth1800"),
                "{o}"
            );
            let o = &o[at..];
            match quit {
                // no handler: the pass restored the window, and focuses it once it shows
                "close" => {
                    assert!(quits(o).is_empty(), "{quit}: no handler: {o}");
                    let f = "x5desk: window: focused again once restored";
                    let ok = until(10.0, || w.out()[at..].contains(f));
                    assert!(ok, "{quit}: the pass restored it:\n{}", w.out());
                }
                _ => {
                    let fa = o.find("x5desk: finder: quit: ").unwrap();
                    let qa = o.find(&format!("x5desk: quit: {}", q[asks])).unwrap();
                    assert!(fa < qa, "{quit}: restored before it asks: {o}");
                }
            }
            let p = format!("quit-{answer}");
            assert!(pressed(&t, &w, &p), "{quit}: {p} not pressed:\n{}", w.out());
            // said by the pass that took the press
            let s = format!("x5desk: quit: answered {answer}");
            let ok = until(10.0, || w.out()[at..].contains(&s));
            assert!(ok, "{quit}: answered {answer}:\n{}", w.out());
            if answer == "cancel" {
                assert!(w.alive(), "{}", w.out());
                let v = a.ok("job_status", json!({ "job": j }));
                assert_eq!(v["state"], "running", "the export goes on: {v}");
                assert!(
                    shown(&mut a, true),
                    "{quit}: status: shown again:\n{}",
                    w.out()
                );
                // a screen that shows nothing keeps the app behind: not reached, the rounds after still run
                let ok = !away || until(10.0, || w.out()[at..].contains(app[1]));
                reached(ok, &format!("{quit}: the app active again"), &w);
            }
        }
        let x = w.wait(END);
        let o = w.out();
        assert!(x.success(), "{x:?}:\n{o}");
        assert!(
            o.contains("x5desk: agents: the endpoint handed back in"),
            "{o}"
        );
        a.kind("headless", 20.0);
        let v = a.ok("job_status", json!({ "job": j }));
        assert_eq!(v["note"], "x5desk's window closed", "{v}");
        assert!(a.close().success(), "{}", a.stderr());
    }

    #[cfg(not(target_os = "macos"))]
    fn quit_min() {
        println!("  macOS only");
    }

    /// macOS: the window with nothing unfinished (an agent attached, no job of its). Minimised by the hook's `min=`
    /// (egui's own `Minimized`, which egui then goes on believing) and restored as from the Dock (`minfile=`'s
    /// `restore`: AppKit's, egui not told): shown again, `status` too, as the pass reads AppKit's minimise, and drawn
    /// again (a rail place pressed: only a UI pass takes it), as the pass puts egui's flag right. Then minimised as by
    /// its yellow button with another app in front, and the Dock's Quit (`aequit=`): its handler leaves the window as
    /// it is (`x5desk: finder: quit: nothing unfinished, …`), and the window closes unseen (not shown again) with no
    /// question, handing the endpoint back.
    #[cfg(target_os = "macos")]
    fn min_idle() {
        let t = Tmp::new("minidle");
        let d = t.d.clone();
        let ep = t.sock("e1");
        let (ev, min) = (t.t.join("ev"), t.t.join("min"));
        let more = format!(
            ",min=2,aequit={},minfile={}{}",
            ev.display(),
            min.display(),
            presses(&t)
        );
        let mut w = t.window_with("minidle", &ep, &d, &d, &more);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let mut a = t.mcp(&ep, &d, false);
        a.kind("window", 30.0);
        let shown = |a: &mut Kid, on: bool| {
            until(10.0, || {
                a.kind("window", 5.0)["host"]["window"]["shown"] == on
            })
        };
        let hid = [
            "x5desk: window: hidden after",
            "x5desk: window: shown again",
        ];
        let ok = until(30.0, || last_of(&w.out(), &hid) == Some(hid[0]));
        assert!(
            ok && shown(&mut a, false),
            "minimised by `min=`:\n{}",
            w.out()
        );
        let at = w.out().len();
        put(&min, b"restore");
        let back = "x5desk: minfile: windows miniaturized: 0; ";
        let ok = until(20.0, || w.out()[at..].contains(back));
        assert!(ok, "restored as from the Dock:\n{}", w.out());
        let ok = until(10.0, || last_of(&w.out(), &hid) == Some(hid[1]));
        assert!(
            ok && shown(&mut a, true),
            "shown again once restored:\n{}",
            w.out()
        );
        // drawn again: a press is taken by a UI pass alone (eframe draws by egui's flag)
        let p = pressed(&t, &w, "rail-library");
        assert!(p, "a UI pass once restored:\n{}", w.out());
        let at = w.out().len();
        put(&min, b"away");
        let m = "x5desk: minfile: windows miniaturized: 1; the app inactive";
        let ok = until(20.0, || w.out()[at..].contains(m));
        assert!(ok, "minimised, another app in front:\n{}", w.out());
        let ok = until(10.0, || last_of(&w.out(), &hid) == Some(hid[0]));
        assert!(ok && shown(&mut a, false), "hidden again:\n{}", w.out());
        let (at, t0) = (w.out().len(), Instant::now());
        put(&ev, b"");
        let x = w.wait(END);
        let o = w.out();
        assert!(x.success(), "{x:?}:\n{o}");
        println!("  closed {} after the Dock's Quit", secs(t0));
        let f = ["nothing unfinished, the window left as it is"];
        assert_eq!(quits(&o[at..]), f, "{o}");
        assert!(!o[at..].contains(hid[1]), "closed unseen: {o}");
        assert!(asked(&o).is_empty(), "nothing to ask: {o}");
        assert!(
            o.contains("x5desk: agents: the endpoint handed back in"),
            "{o}"
        );
        a.kind("headless", 20.0);
        assert!(a.close().success(), "{}", a.stderr());
    }

    #[cfg(not(target_os = "macos"))]
    fn min_idle() {
        println!("  macOS only");
    }

    /// macOS: what a plain Quit's handler does, each seen by its effect: the pass shows nothing of a close it holds up
    /// (the hook's `norestore`), and only the user's own export runs (`export=` of synth1800; an agent attached with no
    /// job), which the handler knows from the passes (`finder::ASKS`, the pass's word, which counts the user's
    /// exports). The Dock's Quit (`aequit=`) on the window minimised as by its yellow button with another app in front
    /// (`minfile=`'s `away`): the handler's line `unhidden false, restored 1, …` (not `nothing unfinished`), the
    /// question listing the export, `status` shown again (the handler's `deminiaturize:` alone), the app active again
    /// (its activation alone; not reached on a screen that shows nothing, [`reached`], nor where macOS's cooperative
    /// activation refuses the app's own quit event on an unlocked screen, [`reached_or`]: by hand on 2026-12-14 the
    /// Dock's real Quit activated x5desk); Cancel. Then the Dock's Quit on the app hidden as by Cmd-H (`hide=`):
    /// `unhidden true, restored 0, …`, the question, the pass saying the app shown (the handler's unhide, or its
    /// activation, which unhides a hidden app too, also on a locked screen where it stays inactive); Quit now: the
    /// window closes, the export cancelled (nothing in its folder), the endpoint handed back.
    #[cfg(target_os = "macos")]
    fn quit_hand() {
        let t = Tmp::new("quithand");
        let d = t.d.clone();
        let src = long(&d);
        let ep = t.sock("e1");
        let (go, out) = (t.t.join("go"), t.t.join("out"));
        std::fs::create_dir_all(&out).unwrap();
        let (ev, hide, min) = (t.t.join("ev"), t.t.join("hide"), t.t.join("min"));
        let more = format!(
            ",norestore,aequit={},hide={},minfile={},stab=off,export=flat1080,exportfile={},dest={}{}",
            ev.display(),
            hide.display(),
            min.display(),
            go.display(),
            out.display(),
            presses(&t)
        );
        let mut w = t.window_at("quithand", Some(&ep), &d, &d, &more, &[&src]);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let mut a = t.mcp(&ep, &d, false);
        a.kind("window", 30.0);
        w.said("x5desk: exportfile: the exports wait for", 60.0);
        std::fs::write(&go, b"").unwrap();
        w.said("x5desk: exportfile: queued, 1 running or waiting", 30.0);
        let shown = |a: &mut Kid, on: bool| {
            until(10.0, || {
                a.kind("window", 5.0)["host"]["window"]["shown"] == on
            })
        };
        let app = [
            "x5desk: window: the app inactive",
            "x5desk: window: the app active",
        ];
        let at = w.out().len();
        put(&min, b"away");
        let m = "x5desk: minfile: windows miniaturized: 1; the app inactive";
        let ok = until(20.0, || w.out()[at..].contains(m))
            && until(10.0, || last_of(&w.out(), &app) == Some(app[0]));
        assert!(
            ok && shown(&mut a, false),
            "minimised, another app in front:\n{}",
            w.out()
        );
        // each Dock's Quit: the handler's line at once, then the question (the user's export alone)
        let quit = |w: &Win, round: &str, line: &str| {
            let (t0, at) = (Instant::now(), w.out().len());
            put(&ev, b"");
            let ok = until(10.0, || !quits(&w.out()[at..]).is_empty());
            let o = w.out();
            assert!(ok, "{round}: no handler's line:\n{o}");
            assert_eq!(quits(&o[at..]), [line], "{round}: {o}");
            let ok = until(30.0, || !asked(&w.out()[at..]).is_empty());
            let o = w.out();
            assert!(ok, "{round}: the question:\n{o}");
            println!("  {round}: the question drawn {} after the quit", secs(t0));
            assert_eq!(asked(&o[at..]), ["Your export: 1 running"], "{round}: {o}");
            at
        };
        let at = quit(&w, "dock", "unhidden false, restored 1, the app activated");
        assert!(
            shown(&mut a, true),
            "dock: restored by the handler alone:\n{}",
            w.out()
        );
        // the hook's Quit is the app's own Apple event (`aequit=`), and macOS's cooperative activation refuses an app
        // that activates itself while another is in front on an unlocked screen; the Dock's real Quit (unsaved project,
        // window minimised, another app in front) restored the window, activated x5desk and asked, by hand on
        // 2026-12-14: not reached then, with why
        let ok = until(10.0, || w.out()[at..].contains(app[1]));
        let why = "activation refused (the quit event is the app's own, `aequit=`: macOS's cooperative activation)";
        reached_or(ok, "dock: the app activated by the handler alone", &w, why);
        assert!(pressed(&t, &w, "quit-cancel"), "{}", w.out());
        w.said("x5desk: quit: answered cancel", 10.0);
        assert!(w.alive(), "{}", w.out());
        // the app hidden as by Cmd-H (its windows ordered out)
        let at = w.out().len();
        std::fs::write(&hide, b"").unwrap();
        let ok = until(10.0, || {
            w.out()[at..].contains("x5desk: window: the app hidden")
        });
        assert!(ok, "the app hidden:\n{}", w.out());
        let at = quit(&w, "hidden", "unhidden true, restored 0, the app activated");
        let ok = until(10.0, || {
            w.out()[at..].contains("x5desk: window: the app shown")
        });
        assert!(ok, "hidden: unhidden by the handler:\n{}", w.out());
        assert!(pressed(&t, &w, "quit-now"), "{}", w.out());
        let x = w.wait(END);
        let o = w.out();
        assert!(x.success(), "{x:?}:\n{o}");
        assert!(o.contains("x5desk: quit: answered now"), "{o}");
        assert!(!o.contains("x5desk export:"), "cancelled, no end said: {o}");
        let left: Vec<_> = (std::fs::read_dir(&out).unwrap().flatten())
            .map(|e| e.path())
            .collect();
        assert!(left.is_empty(), "nothing of the export left: {left:?}");
        assert!(
            o.contains("x5desk: agents: the endpoint handed back in"),
            "{o}"
        );
        a.kind("headless", 20.0);
        assert!(a.close().success(), "{}", a.stderr());
    }

    #[cfg(not(target_os = "macos"))]
    fn quit_hand() {
        println!("  macOS only");
    }

    /// The window's lines `x5desk: unsaved: <s>` in its output `o` (the unsaved project's question asked and answered).
    fn unsaved_said(o: &str, s: &str) -> usize {
        o.matches(&format!("x5desk: unsaved: {s}\n")).count()
    }

    /// The unsaved project's question and live outputs as work (the menus' stage 1). A synthetic recording on the
    /// timeline (`clip=`) leaves the project with changes not saved. A close by the hook's `askclose=` (repeatable)
    /// asks about them first, not about work (the Project popup opened under the question takes no press of its New or
    /// Open…): Cancel keeps the window; the Project popup's New (`press=project`, `project-new`) and Open…
    /// (`project-open`) ask too, and Cancel keeps the clips (New asks again); a close while New's question is up takes
    /// it over (asked close again), and its Don't Save closes (nothing runs: no quit question; New's Don't Save would
    /// have kept the window). Save on a titled project (saved with the clip by `esave=`, opened by `project=` with a
    /// second) asked from the Library: the Edit place shown again, the file written with both clips, the window closed.
    /// The screens' keys under the question (`keys=`): S and F10 do nothing, nor does the logo; once cancelled F10
    /// opens the logo's popup, under which S does nothing, and closes it, S splits; Cmd/Ctrl+W asks as a close does,
    /// off macOS Ctrl+Q too, and Cmd/Ctrl+N and the popup's Open Project… (`menu=`) ask first, Cancel keeping the
    /// project (the keymap's layer and the popup, `menubar=off`; on macOS through the bar in case `unsavedbar`,
    /// [`unsaved_bar`]). With an agent's export running, Don't Save goes on to the quit question, under which F10
    /// and Cmd/Ctrl+1 do nothing, and whose Cancel keeps the window and the changes (the next close asks again). A
    /// saved project (`esave=`) with an agent's export: the quit question alone; the project changed under it
    /// (`pedit=`): a close meanwhile raises no second question, its Quit now asks about the change first, the window
    /// kept, Don't Save brings the quit question back and its Quit now closes; the end of Quit when done's wait (the
    /// agent's cancel) asks first likewise, and Don't Save closes, nothing running. With only a live output (`rtmp=`,
    /// Go live on) a close asks the quit question with the outputs' line and no Quit when done. On macOS, with the
    /// pass's own restore left out (`norestore`, as `quithand`): the Dock's Quit on the window minimised with another
    /// app in front has its handler restore it for the live output alone and for the unsaved project alone
    /// (`finder::ASKS`), Cmd-Q on the app hidden unhide it; the session's end (a logout, `rlgo`) quits without asking,
    /// the changes lost, by no handler that shows the window; and the hook's change (`pedit=`) waits for a UI pass
    /// while the window is minimised, as the user's do ([`unsaved_mac`]).
    fn unsaved() {
        let t = Tmp::new("unsaved");
        let d = t.d.clone();
        let rec = short(&d);
        let ep = t.sock("e1");
        let asking = t.t.join("ask");
        // the keys as egui's events, the keymap's (`menubar=off`: macOS's bar would take Cmd-W and Cmd-Q, and leave
        // F10)
        let more = format!(
            ",clip={},askclose={},keys={},menubar=off{}",
            rec.display(),
            asking.display(),
            t.t.join("keys").display(),
            presses(&t)
        );
        // the clip on the timeline: the project modified
        let mut w = t.window_with("unsaved", &ep, &d, &d, &more);
        // set up, and its first RAFT stitch done: a close's teardown never waits for that past its bound
        w.said("x5desk editor: 1 clips", 60.0);
        w.said("x5desk editor: settled", 120.0);
        let asks = |w: &Win| unsaved_said(&w.out(), "asked close");
        ask(&t);
        assert!(until(30.0, || asks(&w) == 1), "{}", w.out());
        // New and Open… wait for its answer: the Project popup opens under it, they take no press
        press(&t, &w, &["project"]);
        unpressed(&t, &w, "project-new");
        unpressed(&t, &w, "project-open");
        assert_eq!(unsaved_said(&w.out(), "asked new"), 0, "{}", w.out());
        assert_eq!(unsaved_said(&w.out(), "asked open"), 0, "{}", w.out());
        press(&t, &w, &["unsaved-cancel"]);
        w.said("x5desk: unsaved: answered cancel", 10.0);
        // New, then Open…, from the Project popup: each asks, and Cancel keeps the clips
        press(&t, &w, &["project", "project-new"]);
        w.said("x5desk: unsaved: asked new", 10.0);
        press(&t, &w, &["unsaved-cancel"]);
        assert!(until(10.0, || unsaved_said(&w.out(), "answered cancel") == 2));
        press(&t, &w, &["project", "project-open"]);
        w.said("x5desk: unsaved: asked open", 10.0);
        press(&t, &w, &["unsaved-cancel"]);
        assert!(until(10.0, || unsaved_said(&w.out(), "answered cancel") == 3));
        assert!(w.alive(), "{}", w.out());
        // the clip kept: New asks again; a close while it is up takes it over (said again), and its Don't Save then
        // closes, nothing running (New's would have made a new project and kept the window)
        press(&t, &w, &["project", "project-new"]);
        let ok = until(10.0, || unsaved_said(&w.out(), "asked new") == 2);
        assert!(ok, "New asks again:\n{}", w.out());
        ask(&t);
        assert!(until(30.0, || asks(&w) == 2), "taken over:\n{}", w.out());
        press(&t, &w, &["unsaved-dont"]);
        let x = w.wait(END);
        let o = w.out();
        assert!(x.success(), "{x:?}:\n{o}");
        assert!(asked(&o).is_empty(), "no quit question: {o}");
        assert_eq!(unsaved_said(&o, "answered dont"), 1, "{o}");
        assert!(
            o.contains("x5desk: agents: the endpoint handed back in"),
            "{o}"
        );
        drop(w);
        println!("  a close over New's question, closed by Don't Save");

        // the screens' keys under the question (`keys=`, egui's layer): S splits nothing while it asks and F10 and the
        // logo open nothing; once cancelled F10 opens the popup, S splits nothing under it and splits once it is closed
        // (the playhead inside the clip, `at=1`: none at its start); then Cmd/Ctrl+W asks as a close does (Decision 3),
        // and off macOS Ctrl+Q too; the menus' New Project (Cmd/Ctrl+N) and Open Project… (the popup's, `menu=`) ask
        // first (Decision 1), Cancel keeping the project
        let keys = format!(
            ",clip={},at=1,askclose={},keys={},menu={},menubar=off{}",
            rec.display(),
            asking.display(),
            t.t.join("keys").display(),
            t.t.join("menu").display(),
            presses(&t)
        );
        let mut w = t.window_with("unsaved-k", &ep, &d, &d, &keys);
        w.said("x5desk editor: 1 clips", 60.0);
        w.said("x5desk editor: settled", 120.0);
        w.said("x5desk: editor: history 1/0\n", 10.0);
        ask(&t);
        assert!(until(30.0, || asks(&w) == 1), "{}", w.out());
        keyed(&t, &w, "s");
        keyed(&t, &w, "f10");
        std::thread::sleep(Duration::from_secs(1));
        let o = w.out();
        let history = |o: &str| o.matches("x5desk: editor: history ").count();
        assert_eq!(history(&o), 1, "S taken by the question: {o}");
        assert!(
            !o.contains("x5desk: menu: f10"),
            "F10 under a question: {o}"
        );
        unpressed(&t, &w, "logo");
        unpressed(&t, &w, "menu-file");
        press(&t, &w, &["unsaved-cancel"]);
        w.said("x5desk: unsaved: answered cancel", 10.0);
        // F10 opens the logo's popup, which holds the screens' keys; F10 again closes it, and S splits (after it: S
        // twice at one place splits once anyway)
        keyed(&t, &w, "f10");
        w.said("x5desk: menu: f10\n", 10.0);
        w.said("x5desk: keys: down (f10)\n", 10.0);
        press(&t, &w, &["menu-file"]);
        keyed(&t, &w, "s");
        std::thread::sleep(Duration::from_secs(1));
        assert_eq!(history(&w.out()), 1, "S under the popup: {}", w.out());
        keyed(&t, &w, "f10");
        unpressed(&t, &w, "menu-file");
        keyed(&t, &w, "s");
        w.said("x5desk: editor: history 2/0\n", 10.0);
        // Close Window's Cmd/Ctrl+W (no field focused) closes as the close button does: the question first
        keyed(&t, &w, "cmd+w");
        assert!(until(30.0, || asks(&w) == 2), "Close Window:\n{}", w.out());
        press(&t, &w, &["unsaved-cancel"]);
        assert!(until(10.0, || unsaved_said(&w.out(), "answered cancel") == 2));
        // Quit's key: off macOS Ctrl+Q, the keymap's, likewise; on macOS Cmd-Q is winit's menu's (finder's reroute),
        // never the keymap's, so as an egui event alone it does nothing
        keyed(&t, &w, "cmd+q");
        #[cfg(not(target_os = "macos"))]
        {
            assert!(until(30.0, || asks(&w) == 3), "Quit:\n{}", w.out());
            press(&t, &w, &["unsaved-cancel"]);
            assert!(until(10.0, || unsaved_said(&w.out(), "answered cancel") == 3));
        }
        #[cfg(target_os = "macos")]
        {
            std::thread::sleep(Duration::from_secs(1));
            assert_eq!(asks(&w), 2, "Cmd-Q no key of the keymap's:\n{}", w.out());
        }
        // New Project's Cmd/Ctrl+N and Open Project… through the popup: the question first, Cancel keeping the
        // project (no new one: its history would be 0/0) and opening no dialog
        for (how, route, id) in [
            ("key", "new", "file.new"),
            ("item", "open", "file.openproject"),
        ] {
            let n = unsaved_said(&w.out(), "answered cancel");
            match how {
                "key" => keyed(&t, &w, "cmd+n"),
                _ => item(&t, id),
            }
            let ok = until(30.0, || {
                unsaved_said(&w.out(), &format!("asked {route}")) == 1
            });
            assert!(ok, "{id}: asked first:\n{}", w.out());
            press(&t, &w, &["unsaved-cancel"]);
            let ok = until(10.0, || unsaved_said(&w.out(), "answered cancel") == n + 1);
            assert!(ok, "{id}: cancelled:\n{}", w.out());
            assert_eq!(ran(&w.out(), id), 1, "{}", w.out());
        }
        std::thread::sleep(Duration::from_secs(1));
        let o = w.out();
        assert_eq!(history(&o), 2, "the project kept: {o}");
        assert!(!o.contains("x5desk: editor: history 0/0"), "{o}");
        assert_eq!(ran(&o, "file.close"), 1, "{o}");
        assert!(w.close().success(), "{}", w.out());
        drop(w);
        println!(
            "  the screens' keys under the question, Close Window's, Quit's, New Project's and Open Project…'s"
        );

        // Save on a titled project (saved with the clip, opened with a second one) from another place: the Edit place
        // shown again, the file written, the close going on, nothing running
        let p = t.t.join("p.x5edit");
        let clips = |p: &Path| {
            (std::fs::read_to_string(p).unwrap())
                .matches("{\"file\": ")
                .count()
        };
        let saving = format!(",clip={},esave={}", rec.display(), p.display());
        let mut w = t.window_with("unsaved-s0", &ep, &d, &d, &saving);
        w.said("x5desk editor: 1 clips", 60.0);
        w.said("x5desk editor: settled", 120.0);
        assert!(w.close().success(), "{}", w.out());
        assert_eq!(clips(&p), 1, "saved by the hook");
        let titled = format!(
            ",project={},clip={},askclose={}{}",
            p.display(),
            rec.display(),
            asking.display(),
            presses(&t)
        );
        let mut w = t.window_with("unsaved-s", &ep, &d, &d, &titled);
        w.said("x5desk editor: 2 clips", 60.0);
        w.said("x5desk editor: settled", 120.0);
        press(&t, &w, &["rail-library"]);
        w.said("x5desk: tab: library", 10.0);
        ask(&t);
        assert!(until(30.0, || asks(&w) == 1), "{}", w.out());
        press(&t, &w, &["unsaved-save"]);
        let x = w.wait(END);
        let o = w.out();
        assert!(x.success(), "{x:?}:\n{o}");
        let edit = o.matches("x5desk: tab: editor\n").count();
        assert_eq!(edit, 2, "the Edit place shown again: {o}");
        assert!(asked(&o).is_empty(), "no quit question: {o}");
        assert_eq!(unsaved_said(&o, "answered save"), 1, "{o}");
        assert_eq!(clips(&p), 2, "saved to its file");
        drop(w);
        println!("  Save on a titled project");

        // an agent's export: Don't Save, then the quit question; its Cancel keeps the window and the changes
        let src = long(&d);
        let mut w = t.window_with("unsaved-x", &ep, &d, &d, &more);
        // set up, and its first RAFT stitch done: a close's teardown never waits for that past its bound
        w.said("x5desk editor: 1 clips", 60.0);
        w.said("x5desk editor: settled", 120.0);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let mut a = t.mcp(&ep, &d, false);
        a.kind("window", 30.0);
        let j = exporting(&mut a, &src);
        ask(&t);
        assert!(until(30.0, || asks(&w) == 1), "{}", w.out());
        assert!(
            asked(&w.out()).is_empty(),
            "the unsaved question first: {}",
            w.out()
        );
        press(&t, &w, &["unsaved-dont"]);
        let ok = until(30.0, || asked(&w.out()).len() == 1);
        let o = w.out();
        assert!(ok, "the quit question after Don't Save:\n{o}");
        assert!(
            asked(&o)[0].starts_with("An agent's export synth1800"),
            "{o}"
        );
        // the quit question is a modal state of the menus': F10 opens nothing, Cmd/Ctrl+1 runs nothing
        let at = w.out().len();
        keyed(&t, &w, "f10");
        keyed(&t, &w, "cmd+1");
        std::thread::sleep(Duration::from_secs(1));
        let o = w.out();
        let menus = [
            "x5desk: menu: f10",
            "x5desk: menu: ran",
            "x5desk: tab: library",
        ];
        let m: Vec<_> = menus.iter().filter(|m| o[at..].contains(**m)).collect();
        assert!(m.is_empty(), "under the quit question, {m:?}: {o}");
        unpressed(&t, &w, "menu-file");
        press(&t, &w, &["quit-cancel"]);
        w.said("x5desk: quit: answered cancel", 10.0);
        ask(&t);
        assert!(until(30.0, || asks(&w) == 2), "asks again: {}", w.out());
        press(&t, &w, &["unsaved-cancel"]);
        assert!(until(10.0, || unsaved_said(&w.out(), "answered cancel") == 1));
        assert!(w.alive(), "{}", w.out());
        assert!(w.close().success(), "{}", w.out());
        a.kind("headless", 20.0);
        let v = a.ok("job_status", json!({ "job": j }));
        assert_eq!(v["note"], "x5desk's window closed", "{v}");
        assert!(a.close().success(), "{}", a.stderr());
        println!("  the quit question after Don't Save");

        // the project changed under the quit question: a close meanwhile raises no second question; Quit now asks about
        // the change first (`App::quit_close`), the window kept; Don't Save, then the quit question again, whose Quit
        // now closes
        let (mut w, mut a, j) = changed_under_quit(&t, "unsaved-q", &ep, &rec, &src);
        let closes = |w: &Win| w.out().matches("x5desk: askclose=").count();
        let n = closes(&w);
        ask(&t);
        assert!(until(10.0, || closes(&w) > n), "{}", w.out());
        std::thread::sleep(Duration::from_secs(3));
        assert_eq!(asks(&w), 0, "no second question: {}", w.out());
        press(&t, &w, &["quit-now"]);
        assert!(
            until(30.0, || asks(&w) == 1),
            "Quit now asks first:\n{}",
            w.out()
        );
        assert!(w.alive(), "{}", w.out());
        press(&t, &w, &["unsaved-dont"]);
        let ok = until(30.0, || asked(&w.out()).len() == 2);
        assert!(ok, "the quit question again:\n{}", w.out());
        press(&t, &w, &["quit-now"]);
        let x = w.wait(END);
        let o = w.out();
        assert!(x.success(), "{x:?}:\n{o}");
        assert_eq!(unsaved_said(&o, "asked close"), 1, "{o}");
        drop(w);
        a.kind("headless", 20.0);
        let v = a.ok("job_status", json!({ "job": j }));
        assert_eq!(v["note"], "x5desk's window closed", "{v}");
        assert!(a.close().success(), "{}", a.stderr());
        println!("  a change under the quit question, then Quit now");

        // likewise Quit when done: its wait over (the agent's cancel) asks about the change first, the window kept;
        // Don't Save then closes, nothing running
        let (mut w, mut a, j) = changed_under_quit(&t, "unsaved-w", &ep, &rec, &src);
        press(&t, &w, &["quit-when-done"]);
        w.said("x5desk: quit: waiting: ", 10.0);
        a.ok("job_cancel", json!({ "job": j }));
        assert!(
            until(30.0, || asks(&w) == 1),
            "the wait's end asks first:\n{}",
            w.out()
        );
        assert!(w.alive(), "{}", w.out());
        press(&t, &w, &["unsaved-dont"]);
        let x = w.wait(END);
        let o = w.out();
        assert!(x.success(), "{x:?}:\n{o}");
        assert_eq!(asked(&o).len(), 1, "no quit question again: {o}");
        assert!(
            !o.contains("x5desk: quit: the work is done; closing"),
            "{o}"
        );
        drop(w);
        a.kind("headless", 20.0);
        assert!(a.close().success(), "{}", a.stderr());
        println!("  a change under Quit when done's wait");

        // a live output alone (Go live on with RTMP to a port nothing listens on): the quit question, no Quit when done
        let port = (std::net::TcpListener::bind("127.0.0.1:0").unwrap())
            .local_addr()
            .unwrap()
            .port();
        #[cfg(target_os = "macos")]
        let (min, ev) = (t.t.join("min"), t.t.join("ev"));
        #[cfg(target_os = "macos")]
        let mac = format!(
            ",norestore,minfile={},aequit={}",
            min.display(),
            ev.display()
        );
        #[cfg(not(target_os = "macos"))]
        let mac = String::new();
        let live = format!(
            ",rtmp=rtmp://127.0.0.1:{port}/live/k,askclose={}{}{mac}",
            asking.display(),
            presses(&t)
        );
        let mut w = t.window_with("unsaved-l", &ep, &d, &d, &live);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let outs = "Live outputs: they stop";
        ask(&t);
        assert!(until(30.0, || asked(&w.out()).len() == 1), "{}", w.out());
        assert_eq!(asked(&w.out()), [outs], "{}", w.out());
        unpressed(&t, &w, "quit-when-done");
        press(&t, &w, &["quit-cancel"]);
        w.said("x5desk: quit: answered cancel", 10.0);
        // macOS: minimised with another app in front, the Dock's Quit: its handler restores it for the output alone
        #[cfg(target_os = "macos")]
        {
            let m = "x5desk: minfile: windows miniaturized: 1; the app inactive";
            let at = w.out().len();
            put(&min, b"away");
            assert!(until(20.0, || w.out()[at..].contains(m)), "{}", w.out());
            let at = w.out().len();
            put(&ev, b"");
            let ok = until(10.0, || !quits(&w.out()[at..]).is_empty());
            let o = w.out();
            assert!(ok, "no handler's line:\n{o}");
            let f = ["unhidden false, restored 1, the app activated"];
            assert_eq!(quits(&o[at..]), f, "{o}");
            assert!(until(30.0, || asked(&w.out()).len() == 2), "{}", w.out());
            assert_eq!(asked(&w.out())[1], outs, "{}", w.out());
            press(&t, &w, &["quit-cancel"]);
            assert!(until(10.0, || {
                w.out().matches("x5desk: quit: answered cancel").count() == 2
            }));
        }
        assert!(unsaved_said(&w.out(), "asked close") == 0, "{}", w.out());
        assert!(w.close().success(), "{}", w.out());
        println!("  a live output alone");
        #[cfg(target_os = "macos")]
        unsaved_mac(&t, &ep, &rec);
    }

    /// [`unsaved`]'s New Project, Open Project… and Close Window through macOS's bar (no `menubar=off`), the project
    /// changed (`clip=`): New Project's and Open Project…'s items (`menu=`, performed as clicks; they show something,
    /// so no key window is needed) ask first, then Close Window's item (on the window's content: the window key, else
    /// not reached); on a US layout ([`layout`]) Cmd-N and Cmd-W too (`keys=`, real presses); each run once, Cancel
    /// keeping the project (its history as it was, no new one). A step not reached ends the case there.
    #[cfg(target_os = "macos")]
    fn unsaved_bar() {
        let t = Tmp::new("unsavedbar");
        let d = t.d.clone();
        let rec = short(&d);
        let ep = t.sock("e1");
        let more = format!(
            ",clip={},keys={},menu={}{}",
            rec.display(),
            t.t.join("keys").display(),
            t.t.join("menu").display(),
            presses(&t)
        );
        let mut w = t.window_with("unsavedbar", &ep, &d, &d, &more);
        w.said("x5desk editor: 1 clips", 60.0);
        w.said("x5desk editor: settled", 120.0);
        w.said("x5desk: editor: history 1/0\n", 10.0);
        let asked = |w: &Win, r: &str| unsaved_said(&w.out(), &format!("asked {r}"));
        let cancels = |w: &Win| unsaved_said(&w.out(), "answered cancel");
        let steps = [
            ("item", "new", "file.new"),
            ("item", "open", "file.openproject"),
            ("item", "close", "file.close"),
            ("cmd+n", "new", "file.new"),
            ("cmd+w", "close", "file.close"),
        ];
        let mut done = 0;
        for (how, route, id) in steps {
            if how != "item" && !layout(&w) {
                break;
            }
            let (at, n) = (w.out().len(), cancels(&w));
            let (a, r) = (asked(&w, route), ran(&w.out(), id));
            match how {
                "item" => item(&t, id),
                k => keyed(&t, &w, k),
            }
            let ok = until(30.0, || asked(&w, route) == a + 1);
            if route == "close" && !keyed_check(ok, &format!("{id} by {how}"), &w, at) {
                break;
            }
            assert!(ok, "{id} by {how}: asked first:\n{}", w.out());
            press(&t, &w, &["unsaved-cancel"]);
            let ok = until(10.0, || cancels(&w) == n + 1);
            assert!(ok, "{id} by {how}: cancelled:\n{}", w.out());
            assert_eq!(ran(&w.out(), id), r + 1, "{id} by {how}: {}", w.out());
            done += 1;
        }
        std::thread::sleep(Duration::from_secs(1));
        let o = w.out();
        let history = o.matches("x5desk: editor: history ").count();
        assert_eq!(history, 1, "the project kept: {o}");
        assert!(w.close().success(), "{}", w.out());
        if done == steps.len() {
            println!("  New Project, Open Project… and Close Window through the bar");
        }
    }

    #[cfg(not(target_os = "macos"))]
    fn unsaved_bar() {
        println!("  macOS only");
    }

    /// [`unsaved`]'s macOS part: the unsaved project alone, the pass's own restore left out (`norestore`). The Dock's
    /// Quit on the window minimised with another app in front: the handler restores it (`restored 1`, not `nothing
    /// unfinished`: `finder::ASKS` counts the changes), then the question; Cmd-Q (`askquit=`) on the app hidden
    /// (`hide=`): `unhidden true`, the question; each Cancel. Then the session's end (`aequit=` with `rlgo`, as
    /// `reroute`'s logout): no question, no handler's line, the session's line, a clean exit. Then a saved project
    /// (`esave=`) and the window minimised by egui (`min=`): the hook's change (`pedit=`) waits for a UI pass (none
    /// said while it is minimised), is made once it is restored (`minfile=`'s `restore`), the close button's dot with
    /// it, and the Dock's Quit on the window minimised again has the handler restore it for the change (`restored 1`),
    /// then the question, whose Don't Save closes.
    #[cfg(target_os = "macos")]
    fn unsaved_mac(t: &Tmp, ep: &Path, rec: &Path) {
        let d = &t.d;
        let (min, ev, hide, menu) = (
            t.t.join("min"),
            t.t.join("ev"),
            t.t.join("hide"),
            t.t.join("menu"),
        );
        let more = format!(
            ",norestore,clip={},minfile={},aequit={},hide={},askquit={}{}",
            rec.display(),
            min.display(),
            ev.display(),
            hide.display(),
            menu.display(),
            presses(t)
        );
        let mut w = t.window_with("unsaved-m", ep, d, d, &more);
        // set up, and its first RAFT stitch done: a close's teardown never waits for that past its bound
        w.said("x5desk editor: 1 clips", 60.0);
        w.said("x5desk editor: settled", 120.0);
        // a pass that ended with the clip on the timeline stores the word
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let asks = |w: &Win| unsaved_said(&w.out(), "asked close");
        let m = "x5desk: minfile: windows miniaturized: 1; the app inactive";
        let at = w.out().len();
        put(&min, b"away");
        assert!(until(20.0, || w.out()[at..].contains(m)), "{}", w.out());
        // each quit: the handler's line at once, then the question
        let quit = |w: &Win, round: &str, line: &str, n: usize| {
            let at = w.out().len();
            match round {
                "dock" => put(&ev, b""),
                _ => std::fs::write(&menu, b"").unwrap(),
            }
            let ok = until(10.0, || !quits(&w.out()[at..]).is_empty());
            let o = w.out();
            assert!(ok, "{round}: no handler's line:\n{o}");
            assert_eq!(quits(&o[at..]), [line], "{round}: {o}");
            assert!(until(30.0, || asks(w) == n), "{round}: {}", w.out());
            assert!(asked(&w.out()).is_empty(), "{round}: {}", w.out());
        };
        quit(
            &w,
            "dock",
            "unhidden false, restored 1, the app activated",
            1,
        );
        press(t, &w, &["unsaved-cancel"]);
        w.said("x5desk: unsaved: answered cancel", 10.0);
        let at = w.out().len();
        std::fs::write(&hide, b"").unwrap();
        let hid = "x5desk: window: the app hidden";
        assert!(until(10.0, || w.out()[at..].contains(hid)), "{}", w.out());
        quit(
            &w,
            "hidden",
            "unhidden true, restored 0, the app activated",
            2,
        );
        press(t, &w, &["unsaved-cancel"]);
        assert!(until(10.0, || unsaved_said(&w.out(), "answered cancel") == 2));
        // the session's end: quits without asking, the changes lost
        let at = w.out().len();
        put(&ev, b"rlgo");
        let x = w.wait(END);
        let o = w.out();
        assert!(x.success(), "{x:?}:\n{o}");
        let o = &o[at..];
        assert!(!o.contains("x5desk: unsaved: asked"), "no question: {o}");
        assert!(!o.contains("x5desk: finder: quit: "), "no handler: {o}");
        assert!(
            o.contains("x5desk: quit: the session ends (rlgo): x5desk quits without asking"),
            "{o}"
        );
        println!("  macOS: the handler for the project alone; the session's end");
        drop(w);

        // the hook's change (`pedit=`) on a saved project while the window is minimised waits for a UI pass, as the
        // user's own edits do: once restored the change is made, and the Dock's Quit on the window minimised again has
        // its handler show it for the change (the pass's word, from the end of the last UI pass, misses no edit).
        // Minimised by egui's own `Minimized` (`min=`, after the set-up's UI pass), so eframe runs logic-only passes
        // alone: AppKit's minimise (`minfile=`) may still get UI passes where eframe hears of no occlusion (a locked
        // screen's window is covered from its start)
        let pedit = t.t.join("pedit");
        let more = format!(
            ",norestore,clip={},esave={},min=3,pedit={},minfile={},aequit={}{}",
            rec.display(),
            t.t.join("unsaved-p.x5edit").display(),
            pedit.display(),
            min.display(),
            ev.display(),
            presses(t)
        );
        let mut w = t.window_with("unsaved-p", ep, d, d, &more);
        w.said("x5desk editor: 1 clips", 60.0);
        let hidden = [
            "x5desk: window: hidden after",
            "x5desk: window: shown again",
        ];
        let ok = until(30.0, || last_of(&w.out(), &hidden) == Some(hidden[0]));
        assert!(ok, "minimised by `min=`:\n{}", w.out());
        let changed = "x5desk: pedit: the project changed";
        let at = w.out().len();
        std::fs::write(&pedit, b"").unwrap();
        let ok = until(10.0, || w.out()[at..].contains("x5desk: pedit="));
        assert!(ok, "pedit= not taken:\n{}", w.out());
        // the watcher's passes for 2 s, logic-only ones
        std::thread::sleep(Duration::from_secs(3));
        assert!(
            !w.out()[at..].contains(changed),
            "changed by no logic-only pass:\n{}",
            w.out()
        );
        put(&min, b"restore");
        let back = "x5desk: minfile: windows miniaturized: 0; ";
        assert!(until(20.0, || w.out()[at..].contains(back)), "{}", w.out());
        let ok = until(10.0, || w.out()[at..].contains(changed));
        assert!(ok, "changed by the UI pass once restored:\n{}", w.out());
        // and the close button's dot with it
        let dot = "x5desk: window: the unsaved dot on\n";
        let ok = until(10.0, || w.out()[at..].contains(dot));
        assert!(ok, "the dot once changed:\n{}", w.out());
        // its first RAFT stitch done: a close's teardown never waits for that past its bound
        w.said("x5desk editor: settled", 120.0);
        let at = w.out().len();
        put(&min, b"away");
        assert!(until(20.0, || w.out()[at..].contains(m)), "{}", w.out());
        let at = w.out().len();
        put(&ev, b"");
        let ok = until(10.0, || !quits(&w.out()[at..]).is_empty());
        let o = w.out();
        assert!(ok, "no handler's line:\n{o}");
        let f = ["unhidden false, restored 1, the app activated"];
        assert_eq!(quits(&o[at..]), f, "{o}");
        assert!(until(30.0, || asks(&w) == 1), "{}", w.out());
        press(t, &w, &["unsaved-dont"]);
        let x = w.wait(END);
        let o = w.out();
        assert!(x.success(), "{x:?}:\n{o}");
        assert!(asked(&o).is_empty(), "no quit question: {o}");
        assert_eq!(o.matches(changed).count(), 1, "{o}");
        println!("  macOS: the hook's change waits for a UI pass");
    }

    /// [`unsaved`]'s window `name` on a project saved as it is (`clip=`, then `esave=`) with an agent's export of
    /// `src` running: a close asks the quit question alone; then the project changed under it (`pedit=`).
    fn changed_under_quit(
        t: &Tmp,
        name: &str,
        ep: &Path,
        rec: &Path,
        src: &Path,
    ) -> (Win, Kid, Value) {
        let d = &t.d;
        let more = format!(
            ",clip={},esave={},askclose={},pedit={}{}",
            rec.display(),
            t.t.join(format!("{name}.x5edit")).display(),
            t.t.join("ask").display(),
            t.t.join("pedit").display(),
            presses(t)
        );
        let w = t.window_with(name, ep, d, d, &more);
        w.said("x5desk editor: 1 clips", 60.0);
        w.said("x5desk editor: settled", 120.0);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let mut a = t.mcp(ep, d, false);
        a.kind("window", 30.0);
        let j = exporting(&mut a, src);
        ask(t);
        assert!(until(30.0, || asked(&w.out()).len() == 1), "{}", w.out());
        let o = w.out();
        assert!(
            asked(&o)[0].starts_with("An agent's export synth1800"),
            "{o}"
        );
        let n = unsaved_said(&o, "asked close");
        assert_eq!(n, 0, "saved: the quit question alone: {o}");
        std::fs::write(t.t.join("pedit"), b"").unwrap();
        w.said("x5desk: pedit: the project changed", 10.0);
        (w, a, j)
    }

    /// Presses the window's buttons `names` by name (the hook's `press=<t>/press`), one after another ([`pressed`]).
    fn press(t: &Tmp, w: &Win, names: &[&str]) {
        for n in names {
            assert!(pressed(t, w, n), "{n} not pressed:\n{}", w.out());
        }
    }

    /// Presses the window's button `n` by name: written once the hook took the last one (a rename: whole); whether the
    /// window said within 15 s that it was taken.
    fn pressed(t: &Tmp, w: &Win, n: &str) -> bool {
        let (p, tmp) = (t.t.join("press"), t.t.join("press.tmp"));
        assert!(until(10.0, || !p.exists()), "the last press not taken");
        let said = format!("x5desk: press: {n}\n");
        let before = w.out().matches(&said).count();
        std::fs::write(&tmp, n).unwrap();
        std::fs::rename(&tmp, &p).unwrap();
        until(15.0, || w.out().matches(&said).count() > before)
    }

    /// Offers the window's button `n` by name as [`pressed`] does, in a pass that draws no button taking it: said so
    /// within 15 s (`x5desk: press: <n>: not shown`).
    fn unpressed(t: &Tmp, w: &Win, n: &str) {
        let (p, tmp) = (t.t.join("press"), t.t.join("press.tmp"));
        assert!(until(10.0, || !p.exists()), "the last press not taken");
        let said = format!("x5desk: press: {n}: not shown\n");
        let before = w.out().matches(&said).count();
        std::fs::write(&tmp, n).unwrap();
        std::fs::rename(&tmp, &p).unwrap();
        let ok = until(15.0, || w.out().matches(&said).count() > before);
        assert!(ok, "{n} taken:\n{}", w.out());
    }

    /// The hook's `press=` token for case `t`.
    fn presses(t: &Tmp) -> String {
        format!(",press={}", t.t.join("press").display())
    }

    /// The hook's file `p` written whole once the hook took the last one ([`put`]).
    fn hand(p: &Path, b: &[u8]) {
        assert!(until(10.0, || !p.exists()), "{} not taken", p.display());
        put(p, b)
    }

    /// Presses key spec `s` as egui-winit would (`keys=<t>/keys`, one spec a line): once the window said it delivered
    /// it (`x5desk: keys: <s>`).
    fn keyed(t: &Tmp, w: &Win, s: &str) {
        let said = format!("x5desk: keys: {s}\n");
        let n = w.out().matches(&said).count();
        hand(&t.t.join("keys"), s.as_bytes());
        let ok = until(15.0, || w.out().matches(&said).count() > n);
        assert!(ok, "{s} not delivered:\n{}", w.out());
    }

    /// Asks for menu item `id` as the menus ask (`menu=<t>/menu`).
    fn item(t: &Tmp, id: &str) {
        hand(&t.t.join("menu"), id.as_bytes())
    }

    /// Item `id`'s line of the table as the last UI pass's state has it (`menudump=<t>/dump`), after `want ` (the
    /// table's side alone: macOS's bar adds ` | got …`, [`got`]).
    fn dumped(t: &Tmp, w: &Win, id: &str) -> String {
        let l = dump_of(t, w, id);
        l.split(" | got ").next().unwrap().to_string()
    }

    /// Item `id`'s line of the dump whole (`menudump=`), after `want `.
    fn dump_of(t: &Tmp, w: &Win, id: &str) -> String {
        let at = w.out().len();
        hand(&t.t.join("dump"), b"");
        let last = "x5desk: menu: help.keys | want ";
        let ok = until(15.0, || w.out()[at..].contains(last));
        assert!(ok, "no dump:\n{}", w.out());
        let o = w.out();
        let p = format!("x5desk: menu: {id} | want ");
        let l = o[at..].lines().find_map(|l| l.strip_prefix(p.as_str()));
        l.unwrap_or_else(|| panic!("no {id}:\n{o}")).to_string()
    }

    /// macOS's bar: item `id` as AppKit holds it (`menudump=`, after ` | got `): its title, action, key, mask, `on` or
    /// `off` as validated (a command on the window's content off while the window is not key; AppKit's own items
    /// `appkit-on` or `appkit-off`), checkmark, `shown` or `hidden` (`hidden when-hidden`: its key still matched).
    #[cfg(target_os = "macos")]
    fn got(t: &Tmp, w: &Win, id: &str) -> String {
        let l = dump_of(t, w, id);
        let g = l.split_once(" | got ").map(|g| g.1.to_string());
        g.unwrap_or_else(|| panic!("{id}: no bar's side: {l}"))
    }

    /// The commands run, `x5desk: menu: ran <id>` (every id with none).
    fn ran(o: &str, id: &str) -> usize {
        o.matches(&format!("x5desk: menu: ran {id}")).count()
    }

    /// A modal state of the menus' (a question, the Export sheet, the lost GPU alert) in the window: once the state
    /// published has it (`menudump=`: the place item `id` off), the place's key `k` (`keys=`) runs nothing; once
    /// `answer` ended it (`id` on again), the key runs `id`.
    fn held(t: &Tmp, w: &Win, id: &str, k: &str, answer: impl FnOnce()) {
        let ok = until(30.0, || dumped(t, w, id).contains(" off "));
        assert!(ok, "{id} not held:\n{}", w.out());
        let n = ran(&w.out(), "");
        keyed(t, w, k);
        std::thread::sleep(Duration::from_secs(1));
        let o = w.out();
        assert_eq!(ran(&o, ""), n, "{k} under the modal state: {o}");
        answer();
        let ok = until(10.0, || dumped(t, w, id).contains(" on "));
        assert!(ok, "{id} not on again:\n{}", w.out());
        let n = ran(&w.out(), id);
        keyed(t, w, k);
        let ok = until(10.0, || ran(&w.out(), id) == n + 1);
        assert!(ok, "{k} once answered:\n{}", w.out());
    }

    /// The hook's tokens for [`held`] in case `t`: `keys=`, `menudump=`, `menubar=off`.
    fn holds(t: &Tmp) -> String {
        format!(
            ",keys={},menudump={},menubar=off",
            t.t.join("keys").display(),
            t.t.join("dump").display()
        )
    }

    /// The menus' keys through the keymap, as egui-winit sends them (`keys=`, egui's layer; `menubar=off`): with a clip
    /// on the timeline (undo 1, redo 0) Cmd/Ctrl+Shift+Z runs nothing and leaves the history (no Undo for it); Cmd/
    /// Ctrl+Z undoes the editor's step and Cmd/Ctrl+Y redoes it, the table's Undo and Redo; Cmd/Ctrl+1 and +2 each run
    /// their place once; Cmd/Ctrl+E opens the Export sheet, under which Cmd/Ctrl+1 runs nothing, and once Escape closed
    /// it the Library; Cmd/Ctrl+1 and Cmd/Ctrl+E typed together (one UI pass) on the Edit place: the Library shown,
    /// then Export… checked against the state as it runs, the Library's with nothing open (a state taken once, Edit's
    /// with its clip, opens the sheet); in the Library's search field (`press=search`) Cmd/Ctrl+Z undoes the typing,
    /// not the editor's step (timing-proof: TextEdit makes an undo point once its text was the same for 1 s), and on
    /// Linux Ctrl+W deletes the word before the cursor, the window kept. Eight commands run in all. The close waits for
    /// the picture search the typing started ([`searched`]).
    fn menu_keys() {
        let t = Tmp::new("menukeys");
        let d = t.d.clone();
        let rec = short(&d);
        let ep = t.sock("e1");
        let more = format!(",clip={}{}{}", rec.display(), holds(&t), presses(&t));
        let mut w = t.window_with("menukeys", &ep, &d, &d, &more);
        w.said("x5desk editor: 1 clips", 60.0);
        w.said("x5desk editor: settled", 120.0);
        w.said("x5desk: editor: history 1/0\n", 10.0);
        let history = |w: &Win| w.out().matches("x5desk: editor: history ").count();
        keyed(&t, &w, "cmd+shift+z");
        std::thread::sleep(Duration::from_secs(1));
        let o = w.out();
        assert_eq!((ran(&o, ""), history(&w)), (0, 1), "nothing to redo: {o}");
        // the editor's Undo and Redo, the table's now: Cmd/Ctrl+Z, then Redo's second key, Cmd/Ctrl+Y
        keyed(&t, &w, "cmd+z");
        w.said("x5desk: editor: history 0/1\n", 10.0);
        keyed(&t, &w, "cmd+y");
        let redone = |w: &Win| w.out().matches("x5desk: editor: history 1/0\n").count();
        assert!(until(10.0, || redone(&w) == 2), "redone:\n{}", w.out());
        let o = w.out();
        let undo = (ran(&o, "edit.undo"), ran(&o, "edit.redo"), history(&w));
        assert_eq!(undo, (1, 1, 3), "{o}");
        let tab = |w: &Win, s: &str| w.out().matches(&format!("x5desk: tab: {s}\n")).count();
        keyed(&t, &w, "cmd+1");
        assert!(until(10.0, || tab(&w, "library") == 1), "{}", w.out());
        keyed(&t, &w, "cmd+2");
        assert!(until(10.0, || tab(&w, "editor") == 2), "{}", w.out());
        // the Export sheet holds the menus' keys until Escape closes it: Cmd/Ctrl+1 then runs
        keyed(&t, &w, "cmd+e");
        w.said("x5desk: menu: ran file.export", 10.0);
        held(&t, &w, "view.library", "cmd+1", || keyed(&t, &w, "escape"));
        assert!(until(10.0, || tab(&w, "library") == 2), "{}", w.out());
        let o = w.out();
        assert_eq!(
            (ran(&o, "view.library"), ran(&o, "view.edit")),
            (2, 1),
            "{o}"
        );
        // two keys in one UI pass, each command checked against the state as it runs: Export… on the Library, which the
        // first showed, is off
        keyed(&t, &w, "cmd+2");
        assert!(until(10.0, || tab(&w, "editor") == 3), "{}", w.out());
        let at = w.out().len();
        keyed(&t, &w, "cmd+1 cmd+e");
        let off = "x5desk: menu: file.export: disabled";
        assert!(until(10.0, || w.out()[at..].contains(off)), "{}", w.out());
        assert!(until(10.0, || tab(&w, "library") == 3), "{}", w.out());
        assert_eq!(ran(&w.out(), "file.export"), 1, "{}", w.out());
        // the search field's own undo
        press(&t, &w, &["search"]);
        keyed(&t, &w, "text:a b");
        w.said("x5desk: library: search: a b\n", 10.0);
        std::thread::sleep(Duration::from_millis(1200));
        keyed(&t, &w, "text:x");
        w.said("x5desk: library: search: a bx\n", 10.0);
        std::thread::sleep(Duration::from_millis(1200));
        keyed(&t, &w, "cmd+z");
        let undone = |w: &Win| w.out().matches("x5desk: library: search: a b\n").count();
        assert!(until(10.0, || undone(&w) == 2), "undone:\n{}", w.out());
        #[cfg(not(target_os = "macos"))]
        {
            keyed(&t, &w, "ctrl+w");
            w.said("x5desk: library: search: a \n", 10.0);
            assert!(w.alive(), "Ctrl+W in a field closes nothing:\n{}", w.out());
        }
        let o = w.out();
        assert_eq!((ran(&o, ""), history(&w)), (8, 3), "{o}");
        searched(&w);
        assert!(w.close().success(), "{}", w.out());
    }

    /// The picture search that typed words started is done (its last word so): a close before it waits for it, past the
    /// exit's bound on a busy machine.
    fn searched(w: &Win) {
        let p = "x5desk: library: picture search: ";
        let done = |o: &str| {
            o.rfind(p)
                .is_some_and(|i| o[i + p.len()..].starts_with("done\n"))
        };
        assert!(until(120.0, || done(&w.out())), "{}", w.out());
    }

    /// The logo's popup (`menubar=off` on macOS, as on Linux; `keys=`, egui's layer). First in a window lower than the
    /// rail's full height, whose logo is the small one (`zoom=2`: the app's 900 points are 450). Over the Viewer its
    /// keys act in it alone ([`popup_viewer`]). The logo opens it (`press=logo`) and View's Edit runs through it once
    /// (`menu=`, the item's press names; the logo's opens, never closes), showing the Edit place; a disabled item is
    /// said so and runs nothing, macOS's own are not in it. By keyboard: F10, its own ↓ (`keys: down (f10)`), → and
    /// Enter run File's New Project once; Cmd/Ctrl+2 typed while it is open shows its place once and closes it. In a
    /// window with a clip on the timeline Cmd/Ctrl+Alt+S (AltGr) runs nothing, S splits nothing while it is open, its
    /// Undo and Redo are the editor's; on the Library with a text field focused they are the field's ([`popup_field`]),
    /// until Cmd/Ctrl+2 shows the Edit place: a Cmd/Ctrl+Z in the next pass is the editor's.
    fn popup() {
        let t = Tmp::new("popup");
        let d = t.d.clone();
        let rec = short(&d);
        let ep = t.sock("e1");
        let uopen = t.t.join("uopen");
        let more = format!(
            ",stab=off,zoom=2,uopen={},menu={}{}{}",
            uopen.display(),
            t.t.join("menu").display(),
            holds(&t),
            presses(&t)
        );
        let mut w = t.window_with("popup", &ep, &d, &d, &more);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        w.said("x5desk: tab: library\n", 30.0);
        w.said("x5desk: window: zoom 2.0\n", 10.0);
        // over the Viewer first, so its RAFT stitch is loaded long before the close
        put(&uopen, rec.display().to_string().as_bytes());
        popup_viewer(&t, &w);
        println!("  over the Viewer");
        let tab = |w: &Win, s: &str| w.out().matches(&format!("x5desk: tab: {s}\n")).count();
        press(&t, &w, &["logo", "menu-view"]);
        item(&t, "view.edit");
        assert!(until(10.0, || tab(&w, "editor") == 1), "{}", w.out());
        // with the Viewer's three
        assert_eq!(ran(&w.out(), ""), 4, "{}", w.out());
        unpressed(&t, &w, "menu-view");
        item(&t, "edit.undo window.min");
        w.said("x5desk: menu: edit.undo: disabled\n", 10.0);
        w.said("x5desk: menu: window.min: not in the popup\n", 10.0);
        // a disabled item leaves it open
        press(&t, &w, &["menu-file"]);
        keyed(&t, &w, "escape");
        unpressed(&t, &w, "menu-file");
        keyed(&t, &w, "cmd+1");
        assert!(until(10.0, || tab(&w, "library") == 2), "{}", w.out());
        assert_eq!(ran(&w.out(), "edit."), 0, "{}", w.out());
        f10(&t, &w);
        keyed(&t, &w, "right");
        keyed(&t, &w, "enter");
        assert!(until(10.0, || tab(&w, "editor") == 2), "{}", w.out());
        assert_eq!(ran(&w.out(), "file."), 1, "{}", w.out());
        assert_eq!(ran(&w.out(), "file.new"), 1, "{}", w.out());
        keyed(&t, &w, "cmd+1");
        assert!(until(10.0, || tab(&w, "library") == 3), "{}", w.out());
        f10(&t, &w);
        keyed(&t, &w, "cmd+2");
        assert!(until(10.0, || tab(&w, "editor") == 3), "{}", w.out());
        unpressed(&t, &w, "menu-file");
        assert_eq!(ran(&w.out(), "view.edit"), 2, "{}", w.out());
        println!("  clicks and keys");
        assert!(w.close().success(), "{}", w.out());
        drop(w);

        let clip = format!(
            ",clip={},at=1,menu={}{}{}",
            rec.display(),
            t.t.join("menu").display(),
            holds(&t),
            presses(&t)
        );
        let mut w = t.window_with("popup-c", &ep, &d, &d, &clip);
        w.said("x5desk editor: 1 clips", 60.0);
        w.said("x5desk editor: settled", 120.0);
        w.said("x5desk: editor: history 1/0\n", 10.0);
        let history = |w: &Win| w.out().matches("x5desk: editor: history ").count();
        keyed(&t, &w, "cmd+alt+s");
        f10(&t, &w);
        keyed(&t, &w, "s");
        std::thread::sleep(Duration::from_secs(1));
        let o = w.out();
        assert_eq!((ran(&o, ""), history(&w)), (0, 1), "{o}");
        keyed(&t, &w, "escape");
        item(&t, "edit.undo");
        w.said("x5desk: editor: history 0/1\n", 10.0);
        item(&t, "edit.redo");
        let redone = |w: &Win| w.out().matches("x5desk: editor: history 1/0\n").count();
        assert!(until(10.0, || redone(&w) == 2), "redone:\n{}", w.out());
        let o = w.out();
        let runs = (ran(&o, ""), ran(&o, "edit.undo"), ran(&o, "edit.redo"));
        assert_eq!(runs, (2, 1, 1), "{o}");
        println!("  the editor's Undo and Redo");
        // (the Library lists no recording here, whose pictures the search would still read as the window closes)
        keyed(&t, &w, "cmd+1");
        w.said("x5desk: tab: library\n", 10.0);
        popup_field(&t, &w);
        assert_eq!(history(&w), 3, "the editor's steps kept: {}", w.out());
        println!("  a text field's focus");
        // Cmd/Ctrl+2 with the search field focused, and Cmd/Ctrl+Z in the very next pass: the field is gone with its
        // place, so the key is the editor's
        hand(&t.t.join("keys"), b"cmd+2\ncmd+z");
        let undone = |w: &Win| w.out().matches("x5desk: editor: history 0/1\n").count();
        assert!(until(10.0, || undone(&w) == 2), "undone:\n{}", w.out());
        assert!(w.close().success(), "{}", w.out());
    }

    /// F10, the popup opened by it, its own ↓ delivered (egui keeps only the last arrow of a pass).
    fn f10(t: &Tmp, w: &Win) {
        f10_by(t, w, "f10")
    }

    /// [`f10`] by key spec `s`, which may have other keys in F10's pass.
    fn f10_by(t: &Tmp, w: &Win, s: &str) {
        let down = |w: &Win| w.out().matches("x5desk: keys: down (f10)\n").count();
        let n = down(w);
        keyed(t, w, s);
        assert!(until(10.0, || down(w) == n + 1), "no ↓:\n{}", w.out());
    }

    /// [`popup`] with the Library's search field focused (`press=search`), emptied before each step: after F10 and
    /// Escape typing goes on in it, over what was selected (egui drops a field's selection with its focus); Undo picked
    /// by F10, ↓, → and Enter undoes the typing (timing-proof, as `menukeys`), the Enter ending nothing and the
    /// editor's step untouched, and typing goes on; so does Cmd/Ctrl+Z typed while the popup is open, no command of the
    /// menus'; Undo and Redo asked for in one `menu=` file undo and redo the typing, each once; Select All by its item
    /// selects its text; on Linux Ctrl+W deletes the word before the cursor.
    fn popup_field(t: &Tmp, w: &Win) {
        let search = |s: &str| format!("x5desk: library: search: {s}\n");
        // `what` typed as `keys` say, and the search's words then
        let words = |keys: &[&str], s: &str| {
            let at = w.out().len();
            keys.iter().for_each(|k| keyed(t, w, k));
            let ok = until(10.0, || w.out()[at..].contains(&search(s)));
            assert!(ok, "{keys:?}: no {s:?}:\n{}", &w.out()[at..]);
        };
        let empty = || {
            press(t, w, &["search"]);
            keyed(t, w, "cmd+a");
            keyed(t, w, "backspace");
        };
        empty();
        words(&["text:a"], "a");
        f10(t, w);
        words(&["escape", "text:c"], "ac");
        keyed(t, w, "cmd+a");
        f10(t, w);
        words(&["escape", "text:b"], "b");
        // Undo picked, then its key typed with the popup open, which runs no command
        let n = ran(&w.out(), "edit.undo") + 1;
        for undo in [["down", "right", "enter"].as_slice(), &["cmd+z"]] {
            empty();
            words(&["text:a b"], "a b");
            std::thread::sleep(Duration::from_millis(1200));
            words(&["text:x"], "a bx");
            std::thread::sleep(Duration::from_millis(1200));
            f10(t, w);
            words(undo, "a b");
            assert_eq!(ran(&w.out(), "edit.undo"), n, "{undo:?}: {}", w.out());
            unpressed(t, w, "menu-file");
            words(&["text:c"], "a bc");
        }
        std::thread::sleep(Duration::from_millis(1200));
        let redo = ran(&w.out(), "edit.redo") + 1;
        let at = w.out().len();
        item(t, "edit.undo edit.redo");
        let back = |o: &str| {
            o.find(&search("a b"))
                .is_some_and(|i| o[i..].contains(&search("a bc")))
        };
        let ok = until(10.0, || back(&w.out()[at..]));
        assert!(ok, "Undo, then Redo:\n{}", &w.out()[at..]);
        let o = w.out();
        let runs = (ran(&o, "edit.undo"), ran(&o, "edit.redo"));
        assert_eq!(runs, (n + 1, redo), "{o}");
        item(t, "edit.selectall");
        let ok = until(10.0, || ran(&w.out(), "edit.selectall") == 1);
        assert!(ok, "Select All:\n{}", w.out());
        words(&["text:z"], "z");
        #[cfg(not(target_os = "macos"))]
        {
            empty();
            words(&["text:a b"], "a b");
            words(&["ctrl+w"], "a ");
        }
    }

    /// [`popup`] over the Viewer with a recording open, paused: F10, ↓, →, ← and Escape, and Space on nothing in a
    /// popup the logo's press opened, neither step nor play it, nor does Space in the pass of the Escape that closes it
    /// (an arrow in F10's pass left it open); its Next Frame and Play do, as → does once it is closed; Back to Browser
    /// then. Each of the three ran once.
    fn popup_viewer(t: &Tmp, w: &Win) {
        w.said("x5desk: viewer: paused\n", 60.0);
        w.said("x5desk: viewer: frame 0\n", 10.0);
        let viewer = |w: &Win| w.out().matches("x5desk: viewer: ").count();
        let n = viewer(w);
        f10(t, w);
        for k in ["down", "right", "left", "escape"] {
            keyed(t, w, k);
        }
        press(t, w, &["logo"]);
        for k in ["space", "right"] {
            keyed(t, w, k);
        }
        keyed(t, w, "escape");
        f10_by(t, w, "f10 down");
        press(t, w, &["menu-file"]);
        keyed(t, w, "escape space");
        std::thread::sleep(Duration::from_secs(1));
        assert_eq!(viewer(w), n, "{}", w.out());
        unpressed(t, w, "menu-file");
        keyed(t, w, "right");
        w.said("x5desk: viewer: frame 1\n", 20.0);
        item(t, "play.next");
        w.said("x5desk: viewer: frame 2\n", 20.0);
        item(t, "play.play");
        w.said("x5desk: viewer: playing\n", 20.0);
        item(t, "view.browser");
        let ok = until(10.0, || ran(&w.out(), "view.browser") == 1);
        assert!(ok, "Back to Browser:\n{}", w.out());
        let o = w.out();
        let runs = ["", "play.next", "play.play"].map(|i| ran(&o, i));
        assert_eq!(runs, [3, 1, 1], "each once: {o}");
    }

    /// The photos on the simulated camera's shared card (`album.json`'s files, `.insp`).
    fn photos(d: &Path) -> usize {
        let s = std::fs::read_to_string(d.join("album.json")).unwrap_or_default();
        let v: Value = serde_json::from_str(&s).unwrap_or(Value::Null);
        (v["uris"].as_array().into_iter().flatten())
            .filter(|u| u.as_str().is_some_and(|u| u.ends_with(".insp")))
            .count()
    }

    /// The menus' shutter and Mark Highlight on the simulated camera (`msim=`) through the logo's popup (`menu=` with
    /// no bar of the table's, `menubar=off`: the item's press names, the shutter's state as its title showed it; on
    /// macOS through the bar's items in case `menushutterbar`, [`menu_shutter_bar`]). On the Camera place in Photo mode
    /// the shutter takes one photo (on the shared card); picked, then the rail's Library pressed in the pass the press
    /// waits in (`press=`'s names, one a pass), it is dropped at that pass's end (`not drawn`) and the shutter drawn
    /// again takes none; on another place it is disabled and takes none, the popup left open. Space typed with the
    /// popup open over the drawn shutter, nothing focused in it, takes none (`keys=`). Recording in Video mode, Mark
    /// Highlight runs once, the window shown: a popup shows in no minimised window. Through the bar the window is
    /// minimised first (`minfile=`, as the user minimises it): Mark Highlight runs within 2 s of its item, the window
    /// left so, as it needs none (`logic` runs it); Undo's item is disabled then (no key window) and runs neither then
    /// nor once the window shows; the Library's shows the window first (`run:`, `… window shown first`), has it focused
    /// once shown and runs once.
    fn menu_shutter() {
        menu_shutter_on(false)
    }

    /// [`menu_shutter`] through macOS's bar (`menu=` with the bar: `run:`, the state the item was validated with; the
    /// shutter on the window's content, so the window key, else not reached and its Photo part ends there; the
    /// minimised part needs none), the Library's item saying the window shown first by `run:` and focused for that
    /// (`refocus fronted`).
    #[cfg(target_os = "macos")]
    fn menu_shutter_bar() {
        menu_shutter_on(true)
    }

    #[cfg(not(target_os = "macos"))]
    fn menu_shutter_bar() {
        println!("  macOS only");
    }

    /// [`menu_shutter`] with macOS's bar (`bar`), else through the popup (`menubar=off`).
    fn menu_shutter_on(bar: bool) {
        let name = ["menushutter", "menushutterbar"][bar as usize];
        let t = Tmp::new(name);
        let d = t.d.clone();
        let ep = t.sock("e1");
        let off = format!(",keys={},menubar=off", t.t.join("keys").display());
        let hooks = format!(
            ",menu={},menudump={}{}{}",
            t.t.join("menu").display(),
            t.t.join("dump").display(),
            presses(&t),
            if bar { "" } else { &off }
        );
        shutter_photo(&t, name, &hooks, bar);
        // through the bar minimised on demand once recording shows (AppKit's own minimise)
        let min = t.t.join("min");
        let more = format!(
            ",capture,cmode=VIDEO_NORMAL,crec{hooks},minfile={}",
            min.display()
        );
        let mut w = t.window_with(&format!("{name}-h"), &ep, &d, &d, &more);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let ok = until(90.0, || dumped(&t, &w, "camera.highlight").contains(" on "));
        assert!(ok, "recording in a mode that marks:\n{}", w.out());
        if !bar {
            item(&t, "camera.highlight");
            let ok = until(10.0, || ran(&w.out(), "camera.highlight") == 1);
            assert!(ok, "through the popup:\n{}", w.out());
            assert!(w.close().success(), "{}", w.out());
            assert_eq!(ran(&w.out(), "camera.highlight"), 1, "{}", w.out());
            println!("  Mark Highlight, the window shown");
            return;
        }
        let at = w.out().len();
        put(&min, b"");
        let m = "x5desk: minfile: windows miniaturized: 1";
        assert!(until(20.0, || w.out()[at..].contains(m)), "{}", w.out());
        w.said("x5desk: window: hidden after", 40.0);
        let at = w.out().len();
        item(&t, "camera.highlight");
        let ok = until(2.0, || ran(&w.out()[at..], "camera.highlight") == 1);
        let o = w.out();
        assert!(ok, "run while minimised:\n{o}");
        assert!(!o[at..].contains("x5desk: window: shown again"), "{o}");
        println!("  Mark Highlight, minimised");
        // a command on the window's content is disabled while it is hidden (no key window), and does not run once it
        // shows again
        item(&t, "edit.undo");
        w.said("x5desk: menu: edit.undo: disabled", 10.0);
        // one that shows something brings it back (`run:` first, `finder::front`), focuses it once shown and runs there
        // (AppKit restores and the window draws on a locked screen too)
        item(&t, "view.library");
        let o = w.said("x5desk: window: focused again once restored", 30.0);
        for l in [
            "x5desk: window: shown again",
            "x5desk: menu: view.library: window shown first",
            "x5desk: menu: view.library: refocus fronted",
        ] {
            assert!(o[at..].contains(l), "{l}: {o}");
        }
        assert!(
            until(10.0, || ran(&w.out(), "view.library") == 1),
            "{}",
            w.out()
        );
        w.said("x5desk: tab: library\n", 10.0);
        std::thread::sleep(Duration::from_secs(1));
        let o = w.out();
        assert_eq!(
            (ran(&o, "edit.undo"), ran(&o, "view.library")),
            (0, 1),
            "{o}"
        );
        assert!(w.close().success(), "{}", w.out());
        println!("  minimised: Undo disabled, the Library shown");
    }

    /// [`menu_shutter_on`]'s shutter in Photo mode (its window `name`, hooks `hooks`); through the bar (`bar`) the
    /// window key, else not reached, and the rest left out.
    fn shutter_photo(t: &Tmp, name: &str, hooks: &str, bar: bool) {
        // (no bar off macOS)
        #[cfg(not(target_os = "macos"))]
        let _ = bar;
        let (d, ep) = (t.d.clone(), t.sock("e1"));
        let more = format!(",capture,cmode=PHOTO_SINGLE{hooks}");
        let mut w = t.window_with(name, &ep, &d, &d, &more);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let photo = "\"Take Photo\" run: \"-\" 0x0 on ";
        let ok = until(90.0, || dumped(&t, &w, "camera.shutter").starts_with(photo));
        assert!(ok, "the shutter drawn, in Photo mode:\n{}", w.out());
        let n = photos(&d);
        // Space in the popup, nothing focused in it, is none of the shutter's
        if !bar {
            press(&t, &w, &["logo"]);
            keyed(&t, &w, "space");
            keyed(&t, &w, "escape");
            let more = until(5.0, || photos(&d) != n);
            assert!(!more, "Space in the popup took a photo:\n{}", w.out());
        }
        let at = w.out().len();
        item(&t, "camera.shutter");
        let ok = until(10.0, || ran(&w.out()[at..], "camera.shutter") == 1);
        #[cfg(target_os = "macos")]
        if bar && !keyed_check(ok, "the shutter's item", &w, at) {
            assert!(w.close().success(), "{}", w.out());
            return;
        }
        assert!(ok, "the shutter's item:\n{}", w.out());
        assert!(
            until(30.0, || photos(&d) == n + 1),
            "one photo:\n{}",
            w.out()
        );
        // a press no shutter takes, the place changed in its pass: dropped at the pass's end, so the shutter drawn
        // again takes no photo. The bar's items of one file run in one UI pass; the popup's pick runs in the pass after
        // it, in which the rail's Library is pressed (one name a pass)
        let ok = until(10.0, || dumped(&t, &w, "camera.shutter").starts_with(photo));
        assert!(ok, "the shutter usable again:\n{}", w.out());
        let at = w.out().len();
        match bar {
            true => item(&t, "camera.shutter view.library"),
            false => {
                let p = b"logo menu-camera menu-camera.shutter rail-library";
                hand(&t.t.join("press"), p)
            }
        }
        let ok = until(10.0, || {
            w.out()[at..].contains("x5desk: menu: camera.shutter: not drawn")
        });
        #[cfg(target_os = "macos")]
        if bar && !keyed_check(ok, "the shutter with the Library", &w, at) {
            assert!(w.close().success(), "{}", w.out());
            return;
        }
        assert!(ok, "not drawn:\n{}", w.out());
        let o = w.out();
        let runs = (ran(&o, "camera.shutter"), ran(&o, "view.library"));
        assert_eq!(runs, (2, bar as usize), "{o}");
        press(&t, &w, &["rail-camera"]);
        let ok = until(10.0, || dumped(&t, &w, "camera.shutter").starts_with(photo));
        assert!(ok, "the shutter drawn again:\n{}", w.out());
        let more = until(5.0, || photos(&d) != n + 1);
        assert!(!more, "no photo of the press dropped:\n{}", w.out());
        press(&t, &w, &["rail-library"]);
        let elsewhere = |w: &Win| w.out().matches("x5desk: tab: library\n").count() == 2;
        assert!(until(10.0, || elsewhere(&w)), "{}", w.out());
        let ok = until(10.0, || dumped(&t, &w, "camera.shutter").contains(" off "));
        assert!(ok, "off elsewhere:\n{}", w.out());
        // the bar's item off too (its side of the dump)
        #[cfg(target_os = "macos")]
        if bar {
            let g = got(&t, &w, "camera.shutter");
            assert!(g.contains(" off "), "the bar's item off elsewhere: {g}");
        }
        let at = w.out().len();
        item(&t, "camera.shutter");
        let off = "x5desk: menu: camera.shutter: disabled";
        assert!(until(10.0, || w.out()[at..].contains(off)), "{}", w.out());
        std::thread::sleep(Duration::from_secs(2));
        let o = w.out();
        assert_eq!((photos(&d), ran(&o, "camera.shutter")), (n + 1, 2), "{o}");
        // through the bar, the hook found the item disabled and performed nothing (a performed one would have said
        // `enabled`, the run then refusing it in the same words)
        assert!(
            !bar || !o[at..].contains("x5desk: menu: camera.shutter: enabled"),
            "{o}"
        );
        assert!(w.close().success(), "{}", w.out());
        drop(w);
        println!("  the shutter, and a press dropped");
    }

    /// What the window's last hook line since `at` said of the egui window (macOS's bar: `x5desk: menu: key …`,
    /// `x5desk: keys: key …`): `yes`, `no (app active)`, `no (app inactive)`; empty for no such line.
    #[cfg(target_os = "macos")]
    fn key_since(w: &Win, at: usize) -> String {
        let o = w.out();
        let o = &o[at.min(o.len())..];
        let k = (o.lines().rev()).find_map(|l| {
            (l.strip_prefix("x5desk: menu: key ")).or_else(|| l.strip_prefix("x5desk: keys: key "))
        });
        k.unwrap_or_default().to_string()
    }

    /// A check of macOS's bar that needs the egui window key (a command on the window's content, a key its view
    /// gets): `ok`; else, when the hooks found it not key since `at` (they activated the app and waited 2 s) because
    /// the screen shows nothing ([`screen_off`]) or the app was not activated (macOS's cooperative activation: another
    /// app in front), not reached (said, [`UNREACHED`]) and false, the case to stop there; else (the window key, the
    /// app active without it, or no hook's line) a failure.
    #[cfg(target_os = "macos")]
    fn keyed_check(ok: bool, what: &str, w: &Win, at: usize) -> bool {
        if ok {
            return true;
        }
        let k = key_since(w, at);
        let why = match (k.as_str(), screen_off()) {
            ("no (app active)" | "no (app inactive)", Some(off)) => format!("{off}: {what}"),
            ("no (app inactive)", None) => {
                format!(
                    "the app not activated (another app in front: macOS's cooperative activation): {what}"
                )
            }
            _ => panic!("{what} (the window key: {k:?}):\n{}", w.out()),
        };
        println!("  not reached: {why}");
        UNREACHED.lock().unwrap().push(why);
        false
    }

    /// Whether macOS's bar cases can run their keys here: the window's keyboard layout (`x5desk: menu: layout <id>`,
    /// said once the bar is up) one whose keys are the cases' (`menu::mac::cg_key`'s US ANSI codes, the dump's keys as
    /// the table writes them, which AppKit localises for other layouts): US or ABC; else not reached (said,
    /// [`UNREACHED`]) and false, the case to stop there.
    #[cfg(target_os = "macos")]
    fn layout(w: &Win) -> bool {
        let p = "x5desk: menu: layout ";
        let o = w.said(p, 60.0);
        let id = o
            .lines()
            .find_map(|l| l.strip_prefix(p))
            .unwrap_or_default();
        if ["com.apple.keylayout.US", "com.apple.keylayout.ABC"].contains(&id) {
            return true;
        }
        let why = format!("the keyboard layout is {id}: the cases' keys are a US layout's");
        println!("  not reached: {why}");
        UNREACHED.lock().unwrap().push(why);
        false
    }

    /// macOS's bar: a whole dump (`menudump=`), the window's output from its first line to its last, the last's newline
    /// included ([`bar_dump_with`]).
    #[cfg(target_os = "macos")]
    fn bar_dump(t: &Tmp, w: &Win) -> String {
        bar_dump_with(t, w, "")
    }

    /// [`bar_dump`] with the dump's steps `steps` taken first (`menu::mac::step`, one a line: `open <menu id>`, `close
    /// <menu id>`, `title <identifier> <title>`, `validate <identifier>`, `unchain`), each said, `x5desk: menu: dump:
    /// <step>: <what it did>`; waited for whole, to the last line's newline.
    #[cfg(target_os = "macos")]
    fn bar_dump_with(t: &Tmp, w: &Win, steps: &str) -> String {
        let at = w.out().len();
        hand(&t.t.join("dump"), steps.as_bytes());
        let end = "x5desk: menu: dump: services ";
        let whole = |o: &str| {
            let e = at + o[at..].find(end)?;
            o[e..].find('\n').map(|n| e + n + 1)
        };
        assert!(
            until(20.0, || whole(&w.out()).is_some()),
            "no dump:\n{}",
            w.out()
        );
        let o = w.out();
        o[at..whole(&o).unwrap()].to_string()
    }

    /// How many of [`bar_dump_with`]'s `title` steps said `done`, by the steps' own lines: the window's other lines
    /// land among them too, and some end so (the Library's `picture search: done`).
    #[cfg(target_os = "macos")]
    fn titled(o: &str) -> usize {
        let step = |l: &&str| l.starts_with("x5desk: menu: dump: title ") && l.ends_with(": done");
        o.lines().filter(step).count()
    }

    /// macOS's menu bar as built from the table (`menudump=`: the table's side and AppKit's, `menu::mac::dump`): no
    /// mismatch (the keys' case exact); Quit last in the app menu, built as `terminate:` and rerouted to the handler's
    /// `quit:`, the only item with either; Close Window ours (`run:`); Redo's Cmd-Y and Zoom In's Cmd-= hidden items
    /// with their keys, matched while hidden (`allowsKeyEquivalentWhenHidden`: by hand AppKit's second pass gives Cmd-=
    /// to Cmd-+ without it, so `menuplaces`' Cmd-= cannot tell); the plain keys' items with no key while their menus
    /// are closed; the full-screen item ours with Control-Cmd-F shown, Fn-F on AppKit's own, hidden; the Services,
    /// Windows and Help menus registered ours; no Edit extras of AppKit's (Emoji & Symbols, Dictation, AutoFill: the
    /// registered defaults); in View no Enter Full Screen of AppKit's beside ours and no tab items, none in Window
    /// (Show Tab Bar, Merge All Windows: tabbing off); each menu with plain keys opened, as AppKit tells its delegate
    /// (the dump's `open <menu>`): those keys shown with their masks, no mismatch, and closed (`close <menu>`): keyless
    /// again; the Edit responder in its slot (winit's view's next responder, the window its own), and taken out (the
    /// dump's `unchain`) back after the next pass (`rechain`); the logo the picture it is on macOS, no button
    /// (`press=logo` finds none) and no popup of the menus under it; and no defaults file of x5desk's in the home's
    /// Preferences afterwards (the registration domain only).
    #[cfg(target_os = "macos")]
    fn menu_bar() {
        let t = Tmp::new("menubar");
        let d = t.d.clone();
        let ep = t.sock("e1");
        let more = format!(",menudump={}{}", t.t.join("dump").display(), presses(&t));
        let mut w = t.window_with("menubar", &ep, &d, &d, &more);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        if !layout(&w) {
            assert!(w.close().success(), "{}", w.out());
            return;
        }
        let o = bar_dump(&t, &w);
        let o = o.as_str();
        for l in [
            "x5desk: menu: dump: 0 mismatches\n",
            "x5desk: menu: dump: edit extras: none\n",
            "x5desk: menu: dump: fn-f on\n",
            "x5desk: menu: dump: view extras: none\n",
            "x5desk: menu: dump: window tabbing off\n",
            "x5desk: menu: dump: responder ours\n",
            "x5desk: menu: dump: services ours, windows ours, help ours\n",
        ] {
            assert!(o.contains(l), "{l}: {o}");
        }
        // no tab items in Window either (tabbing off; AppKit adds none to a bar set after launch with no window key,
        // hence the setting's own line): AppKit's window tiling may add its own
        let p = "x5desk: menu: dump: window extras: ";
        let extras = o.lines().find_map(|l| l.strip_prefix(p));
        let extras = extras.unwrap_or_else(|| panic!("no window extras: {o}"));
        assert!(
            !extras.contains("Tab") && !extras.contains("Merge All Windows"),
            "{extras}"
        );
        let lines: Vec<&str> = o.lines().filter(|l| l.contains(" | got ")).collect();
        let of = |id: &str| -> Vec<&str> {
            let p = format!("x5desk: menu: {id} | ");
            lines
                .iter()
                .filter(|l| l.starts_with(&p))
                .copied()
                .collect()
        };
        let got = |l: &str| l.split_once(" | got ").unwrap().1.to_string();
        // Quit last in the app menu, rerouted; the only item with `terminate:` or `quit:`
        let app: Vec<&str> = (lines.iter())
            .skip_while(|l| !l.starts_with("x5desk: menu: app |"))
            .skip(1)
            .take_while(|l| !l.starts_with("x5desk: menu: file |"))
            .copied()
            .collect();
        let quit = app.last().copied().unwrap_or_default();
        assert!(
            quit.starts_with(
                "x5desk: menu: app.quit | want \"Quit x5desk\" terminate: \"q\" 0x100000"
            ) && got(quit).starts_with("\"Quit x5desk\" quit: \"q\" 0x100000 on "),
            "{quit}"
        );
        let quits = (lines.iter()).filter(|l| {
            let g = got(l);
            g.contains(" quit: ") || g.contains(" terminate: ")
        });
        assert_eq!(quits.count(), 1, "{o}");
        assert!(got(of("file.close")[0]).starts_with("\"Close Window\" run: \"w\" 0x100000 "));
        // the second keys: hidden items
        let hidden = |id: &str, k: &str| {
            let l = of(id);
            assert_eq!(l.len(), 2, "{id}: {l:?}");
            let g = got(l[1]);
            // hidden, its key still matched (`allowsKeyEquivalentWhenHidden`)
            assert!(
                g.contains(&format!("{k} 0x100000 ")) && g.ends_with(" hidden when-hidden"),
                "{id}: {g}"
            );
            assert!(got(l[0]).ends_with(" shown"), "{id}: {l:?}");
        };
        hidden("edit.redo", "\"y\"");
        hidden("view.zoomin", "\"=\"");
        // plain keys: none while their menus are closed
        for id in [
            "play.play",
            "play.prev",
            "play.next",
            "play.back",
            "play.fwd",
            "clip.split",
            "clip.key",
            "edit.delete",
            "camera.shutter",
        ] {
            let l = of(id);
            assert!(l[0].contains(" run: \"-\" 0x0 "), "{id}: {l:?}");
            assert!(got(l[0]).contains(" run: - 0x0 "), "{id}: {l:?}");
        }
        let full = got(of("view.full")[0]);
        assert!(
            full.starts_with("\"Enter Full Screen\" run: \"f\" 0x140000 ")
                && full.ends_with(" shown"),
            "{full}"
        );
        // Undo and Redo retitled as a native panel's window leaves them ("Undo Typing"), then validated by the Edit
        // responder as AppKit asks it while the egui window is key (here asked directly: no key window needed): ours
        // again, the hidden Cmd-Y item's too
        let steps = ["edit.undo Undo", "edit.redo Redo", "edit.redo.1 Redo"];
        let steps = (steps.map(|x| format!("title x5.{x} Typing")).into_iter())
            .chain(["edit.undo", "edit.redo", "edit.redo.1"].map(|x| format!("validate x5.{x}")))
            .collect::<Vec<_>>()
            .join("\n");
        let o = bar_dump_with(&t, &w, &steps);
        assert_eq!(titled(&o), 3, "{o}");
        assert!(
            o.contains("x5desk: menu: dump: 0 mismatches\n"),
            "titles: {o}"
        );
        for (id, title) in [("edit.undo", "Undo"), ("edit.redo", "Redo")] {
            let p = format!("x5desk: menu: {id} | ");
            for l in o.lines().filter(|l| l.starts_with(&p)) {
                assert!(got(l).starts_with(&format!("\"{title}\" ")), "{l}");
            }
        }
        // the plain keys while their menu is open (the delegate's `menuWillOpen:`), none once it closed
        // (`menuDidClose:`): the dump wants them so
        let (shift, q) = (0x20000, |c: &str| format!("{c:?}"));
        let open = [
            (
                "play",
                vec![
                    ("play.play", q(" "), 0),
                    ("play.prev", q("\u{f702}"), 0),
                    ("play.next", q("\u{f703}"), 0),
                    ("play.back", q("\u{f702}"), shift),
                    ("play.fwd", q("\u{f703}"), shift),
                ],
            ),
            (
                "clip",
                vec![("clip.split", q("s"), 0), ("clip.key", q("k"), 0)],
            ),
            ("edit", vec![("edit.delete", q("\u{8}"), 0)]),
            ("camera", vec![("camera.shutter", q(" "), 0)]),
        ];
        for (menu, keys) in open {
            for step in ["open", "close"] {
                let o = bar_dump_with(&t, &w, &format!("{step} {menu}"));
                for l in [
                    format!("x5desk: menu: dump: {step} {menu}: done\n"),
                    "x5desk: menu: dump: 0 mismatches\n".into(),
                ] {
                    assert!(o.contains(&l), "{step} {menu}: {l}: {o}");
                }
                for (id, c, mask) in &keys {
                    let p = format!("x5desk: menu: {id} | ");
                    let l = o.lines().find(|l| l.starts_with(&p)).unwrap_or_default();
                    let k = match step {
                        "open" => format!(" run: {c} {mask:#x} "),
                        _ => " run: - 0x0 ".into(),
                    };
                    assert!(got(l).contains(&k), "{step} {menu}: {k}: {l}");
                }
            }
        }
        // the Edit responder out of its slot (`unchain`: winit's view's next responder the window again, as winit may
        // leave it): the next pass's `logic` puts it back (`menu::mac::rechain`)
        let o = bar_dump_with(&t, &w, "unchain");
        for l in [
            "x5desk: menu: dump: unchain: done\n",
            "x5desk: menu: dump: responder not ours\n",
        ] {
            assert!(o.contains(l), "{l}: {o}");
        }
        let ok = until(10.0, || {
            bar_dump(&t, &w).contains("x5desk: menu: dump: responder ours\n")
        });
        assert!(ok, "the responder back in its slot:\n{}", w.out());
        // the menus are the bar's alone: the logo takes no press, nothing of its popup is drawn
        unpressed(&t, &w, "logo");
        unpressed(&t, &w, "menu-file");
        assert!(w.close().success(), "{}", w.out());
        // nothing of x5desk's in the defaults: the extras' keys are registered, never written
        let prefs = t.t.join("home").join("Library").join("Preferences");
        let mine: Vec<_> = (std::fs::read_dir(&prefs).into_iter().flatten().flatten())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.to_lowercase().contains("x5desk"))
            .collect();
        assert!(mine.is_empty(), "{mine:?}");
    }

    #[cfg(not(target_os = "macos"))]
    fn menu_bar() {
        println!("  macOS only");
    }

    /// macOS's bar, the places and sizes (`keys=` as real presses, `menu=` as clicks): from Settings, Cmd-1 to Cmd-5
    /// and Cmd-, each run their item once and show their place (they show something: no key window needed); then the
    /// same items, and x5desk Help, by `menu=`; About's item shows Help's About page, Keyboard Shortcuts its Keys page.
    /// (Cmd-? is a by-hand check: on a US layout the system's Show Help menu takes it.) The window key (else not
    /// reached): Cmd-+, the hidden Cmd-=, Cmd-− and Cmd-0 size the interface, 1.1, 1.2, 1.1, 1.0, each once (egui's own
    /// zoom keys off); a US layout's Shift-Cmd-0 matches no item and runs nothing (egui's then; German and Swedish
    /// Shift-Cmd-0, their "=", as egui gets it is `menu::tests::keymap`'s), and Cmd-0 then is Actual Size's, once; the
    /// full-screen item ours and enabled (`X5_MENU_FULLSCREEN=1`: Control-Cmd-F on and off again, then Fn-F, its title
    /// following, then Control-Cmd-F twice at once, whose second press is dropped, and a held key's repeats, dropped
    /// too; each moves the window to a Space of its own and back).
    #[cfg(target_os = "macos")]
    fn menu_places() {
        let t = Tmp::new("menuplaces");
        let d = t.d.clone();
        let ep = t.sock("e1");
        let more = format!(
            ",settings,keys={},menu={},menudump={}",
            t.t.join("keys").display(),
            t.t.join("menu").display(),
            t.t.join("dump").display()
        );
        let mut w = t.window_with("menuplaces", &ep, &d, &d, &more);
        w.said("x5desk: tab: settings\n", 60.0);
        if !layout(&w) {
            assert!(w.close().success(), "{}", w.out());
            return;
        }
        let tab = |w: &Win, s: &str| w.out().matches(&format!("x5desk: tab: {s}\n")).count();
        let places = [
            ("cmd+1", "view.library", "library"),
            ("cmd+2", "view.edit", "editor"),
            ("cmd+3", "view.camera", "camera"),
            ("cmd+4", "view.stream", "live"),
            ("cmd+5", "view.activity", "activity"),
            ("cmd+comma", "app.settings", "settings"),
        ];
        for (k, id, p) in places {
            let (n, m) = (ran(&w.out(), id), tab(&w, p));
            keyed(&t, &w, k);
            let ok = until(10.0, || ran(&w.out(), id) == n + 1 && tab(&w, p) == m + 1);
            assert!(ok, "{k}: {id}:\n{}", w.out());
        }
        let items = places
            .iter()
            .map(|x| (x.1, x.2))
            .chain([("help.help", "help")]);
        for (id, p) in items {
            let (n, m) = (ran(&w.out(), id), tab(&w, p));
            item(&t, id);
            let ok = until(10.0, || ran(&w.out(), id) == n + 1 && tab(&w, p) == m + 1);
            assert!(ok, "{id}:\n{}", w.out());
        }
        item(&t, "app.about");
        w.said("x5desk: help: page about\n", 10.0);
        item(&t, "help.keys");
        let ok = until(10.0, || {
            w.out().matches("x5desk: help: page keys\n").count() == 2
        });
        assert!(ok, "{}", w.out());
        assert_eq!(ran(&w.out(), ""), 15, "{}", w.out());
        // the interface's size: on the window's content, so the window key
        for (k, id, z) in [
            ("cmd+plus", "view.zoomin", "1.1"),
            ("cmd+equals", "view.zoomin", "1.2"),
            ("cmd+minus", "view.zoomout", "1.1"),
            ("cmd+0", "view.actual", "1.0"),
            ("cmd+plus", "view.zoomin", "1.1"),
        ] {
            let at = w.out().len();
            keyed(&t, &w, k);
            let said = format!("x5desk: window: zoom {z}\n");
            let ok = until(10.0, || w.out()[at..].contains(&said));
            if !keyed_check(ok, k, &w, at) {
                assert!(w.close().success(), "{}", w.out());
                return;
            }
            assert_eq!(ran(&w.out()[at..], id), 1, "{k}: {}", w.out());
        }
        // Shift-Cmd-0: no item's, so egui's, which runs nothing; Actual Size stays Cmd-0's (at 1.1: the last key's)
        let at = w.out().len();
        keyed(&t, &w, "cmd+shift+0");
        std::thread::sleep(Duration::from_secs(1));
        let o = w.out();
        assert!(
            !o[at..].contains("x5desk: menu: ran") && !o[at..].contains("x5desk: window: zoom"),
            "Shift-Cmd-0: {o}"
        );
        let (at, n) = (w.out().len(), ran(&w.out(), "view.actual"));
        keyed(&t, &w, "cmd+0");
        let ok = until(10.0, || {
            let o = w.out();
            ran(&o, "view.actual") == n + 1 && o[at..].contains("x5desk: window: zoom 1.0\n")
        });
        if !keyed_check(ok, "cmd+0 after Shift-Cmd-0", &w, at) {
            assert!(w.close().success(), "{}", w.out());
            return;
        }
        // full screen: enabled with the window key
        let g = got(&t, &w, "view.full");
        assert!(g.contains(" run: ") && g.contains(" on "), "{g}");
        if std::env::var_os("X5_MENU_FULLSCREEN").is_some_and(|v| v == "1") {
            for key in ["ctrl+cmd+f", "fn+f"] {
                for (on, title) in [("on", "Exit"), ("off", "Enter")] {
                    let at = w.out().len();
                    keyed(&t, &w, key);
                    let l = format!("x5desk: window: full screen {on}\n");
                    let ok = until(20.0, || w.out()[at..].contains(&l));
                    assert!(ok, "{key}: {on}:\n{}", w.out());
                    // the move to the Space over, the next key acts
                    std::thread::sleep(Duration::from_secs(2));
                    let g = got(&t, &w, "view.full");
                    assert!(g.starts_with(&format!("\"{title} Full Screen\"")), "{g}");
                }
                // Fn-F is AppKit's own item's
                assert_eq!(ran(&w.out(), "view.full"), 2, "{key}: {}", w.out());
            }
            // a second press while the window moves to its Space finds the item off (the window not key): dropped; a
            // held key's repeats once it is there are too
            let full = ["on", "off"].map(|x| format!("x5desk: window: full screen {x}\n"));
            let full = [full[0].as_str(), full[1].as_str()];
            let at = w.out().len();
            hand(&t.t.join("keys"), b"ctrl+cmd+f\nctrl+cmd+f");
            let ok = until(20.0, || {
                let o = &w.out()[at..];
                o.matches("x5desk: keys: ctrl+cmd+f\n").count() == 2 && o.contains(full[0])
            });
            assert!(ok, "pressed twice:\n{}", w.out());
            std::thread::sleep(Duration::from_secs(3));
            hand(&t.t.join("keys"), b"repeat:ctrl+cmd+f\nrepeat:ctrl+cmd+f");
            let dropped = "x5desk: menu: view.full: a repeat, dropped\n";
            let ok = until(20.0, || w.out()[at..].matches(dropped).count() == 2);
            assert!(ok, "two repeats dropped:\n{}", w.out());
            std::thread::sleep(Duration::from_secs(2));
            let o = w.out();
            assert_eq!(last_of(&o[at..], &full), Some(full[0]), "{o}");
            assert_eq!(ran(&o[at..], "view.full"), 1, "{o}");
            // off by AppKit's item: the hook sends a press past the queue, so NSApp's current event, which ours reads
            // for a repeat, stays the last repeat (a real press always comes through the queue)
            keyed(&t, &w, "fn+f");
            let ok = until(20.0, || last_of(&w.out()[at..], &full) == Some(full[1]));
            assert!(ok, "off again:\n{}", w.out());
        }
        assert!(w.close().success(), "{}", w.out());
    }

    #[cfg(not(target_os = "macos"))]
    fn menu_places() {
        println!("  macOS only");
    }

    /// macOS's bar and a text field (`keys=` as real presses; the window key, else not reached). On the Library with
    /// the editor's step to undo (`clip=`), Cmd-Z's item is disabled (no text field, not the Edit place: the dump's
    /// `off`): AppKit leaves the key to the view, egui, which runs nothing (the editor's step stays, and Undo's action
    /// never ran: no `edit.undo: disabled` of the run's; by hand a disabled item takes no key on macOS 27). In the
    /// search field (`press=search`), timing-proof as `menukeys`: Cmd-Z is the bar's Undo, the field's own undo (the
    /// responder's `undo:`, an injected Cmd-Z). Undo and Redo retitled as a native panel's window retitles them while
    /// it is key (the dump's `title` steps, "Undo Typing"): the next validation puts ours back, the hidden Cmd-Y item's
    /// too. Playback opened and closed again (the dump's `open play`, `close play`, as AppKit tells its delegate), ←
    /// through AppKit (arrows go to the menus first) moves the field's cursor (Previous Frame is disabled here, and a
    /// disabled item leaves its key alone, so whether Playback's closing cleared ← is `menuedit`'s → to show). With
    /// `X5_MENU_CLIPBOARD=1` (it uses the general pasteboard): Cmd-A, Cmd-X, then Cmd-V twice through the bar's items.
    /// Cmd-A is the bar's Select All (the responder's `selectAll:`, run once), what is typed next replacing the text.
    /// Then, settled, the commands run in all: Undo and Select All once each (and the clipboard's; none late of a key
    /// that runs none).
    #[cfg(target_os = "macos")]
    fn menu_text() {
        let t = Tmp::new("menutext");
        let d = t.d.clone();
        let rec = short(&d);
        let ep = t.sock("e1");
        let more = format!(
            ",clip={},keys={},menu={},menudump={}{}",
            rec.display(),
            t.t.join("keys").display(),
            t.t.join("menu").display(),
            t.t.join("dump").display(),
            presses(&t)
        );
        let mut w = t.window_with("menutext", &ep, &d, &d, &more);
        w.said("x5desk editor: settled", 120.0);
        w.said("x5desk: editor: history 1/0\n", 10.0);
        if !layout(&w) {
            assert!(w.close().success(), "{}", w.out());
            return;
        }
        press(&t, &w, &["rail-library"]);
        w.said("x5desk: tab: library\n", 10.0);
        let history = |w: &Win| w.out().matches("x5desk: editor: history ").count();
        let g = got(&t, &w, "edit.undo");
        assert!(g.contains(" off "), "Undo off on the Library: {g}");
        let at = w.out().len();
        keyed(&t, &w, "cmd+z");
        std::thread::sleep(Duration::from_secs(1));
        let o = w.out();
        assert_eq!(
            (ran(&o, ""), history(&w)),
            (0, 1),
            "the disabled Undo's key: {o}"
        );
        // AppKit performed no Undo (its `undo:` would ask, and the run say it refused)
        assert!(
            !o[at..].contains("x5desk: menu: edit.undo: disabled"),
            "the disabled Undo's action: {o}"
        );
        if key_since(&w, at) != "yes" {
            keyed_check(false, "Cmd-Z with Undo disabled", &w, at);
            assert!(w.close().success(), "{}", w.out());
            return;
        }
        press(&t, &w, &["search"]);
        keyed(&t, &w, "text:a b");
        w.said("x5desk: library: search: a b\n", 10.0);
        std::thread::sleep(Duration::from_millis(1200));
        keyed(&t, &w, "text:x");
        w.said("x5desk: library: search: a bx\n", 10.0);
        std::thread::sleep(Duration::from_millis(1200));
        let at = w.out().len();
        keyed(&t, &w, "cmd+z");
        let undone = |w: &Win| w.out().matches("x5desk: library: search: a b\n").count();
        let ok = until(10.0, || undone(&w) == 2);
        if !keyed_check(ok, "Cmd-Z in the field", &w, at) {
            assert!(w.close().success(), "{}", w.out());
            return;
        }
        let o = w.out();
        assert_eq!((ran(&o[at..], "edit.undo"), history(&w)), (1, 1), "{o}");
        // Undo and Redo as a native panel's window leaves them: ours again at the next validation
        let at = w.out().len();
        let steps = ["edit.undo Undo", "edit.redo Redo", "edit.redo.1 Redo"]
            .map(|x| format!("title x5.{x} Typing"))
            .join("\n");
        let o = bar_dump_with(&t, &w, &steps);
        let titles = ["edit.undo", "edit.redo"].iter().all(|id| {
            let p = format!("x5desk: menu: {id} | want ");
            let want = format!("\"{}\" ", if *id == "edit.undo" { "Undo" } else { "Redo" });
            let l: Vec<&str> = o.lines().filter(|l| l.starts_with(&p)).collect();
            l.len() == [1, 2][(*id == "edit.redo") as usize]
                && l.iter().all(|l| {
                    l.split_once(" | got ")
                        .is_some_and(|g| g.1.starts_with(&want))
                })
        });
        let ok = titles && o.contains("x5desk: menu: dump: 0 mismatches\n");
        if !keyed_check(ok, "Undo's and Redo's titles ours again", &w, at) {
            assert!(w.close().success(), "{}", w.out());
            return;
        }
        assert_eq!(titled(&o), 3, "{o}");
        // Playback opened and closed again (← reaches the field whatever: Previous Frame is off here)
        for s in ["open play", "close play"] {
            bar_dump_with(&t, &w, s);
        }
        let at = w.out().len();
        keyed(&t, &w, "left");
        keyed(&t, &w, "text:x");
        let ok = until(10.0, || w.out().contains("x5desk: library: search: a xb\n"));
        if !keyed_check(ok, "← in the field", &w, at) {
            assert!(w.close().success(), "{}", w.out());
            return;
        }
        if std::env::var_os("X5_MENU_CLIPBOARD").is_some_and(|v| v == "1") {
            for k in ["cmd+a", "cmd+x"] {
                keyed(&t, &w, k)
            }
            w.said("x5desk: library: search: \n", 10.0);
            for k in ["cmd+v", "cmd+v"] {
                keyed(&t, &w, k)
            }
            w.said("x5desk: library: search: a xba xb\n", 10.0);
            let o = w.out();
            let n = ["edit.selectall", "edit.cut", "edit.paste"].map(|i| ran(&o, i));
            assert_eq!(n, [1, 1, 2], "{o}");
        }
        // Cmd-A: the bar's Select All (the responder's `selectAll:`, an injected Cmd-A), so what is typed next replaces
        // the field's text
        let at = w.out().len();
        keyed(&t, &w, "cmd+a");
        keyed(&t, &w, "text:z");
        let ok = until(10.0, || {
            let o = w.out();
            o[at..].contains("x5desk: library: search: z\n") && ran(&o[at..], "edit.selectall") == 1
        });
        if !keyed_check(ok, "Cmd-A in the field", &w, at) {
            assert!(w.close().success(), "{}", w.out());
            return;
        }
        // every command run, counted once it all settled: none of a key that should have run none (the disabled
        // Undo's Cmd-Z, ← with Previous Frame off), however late
        std::thread::sleep(Duration::from_secs(1));
        let o = w.out();
        let clip = std::env::var_os("X5_MENU_CLIPBOARD").is_some_and(|v| v == "1") as usize;
        let runs = ["edit.undo", "edit.selectall", "edit.cut", "edit.paste"].map(|i| ran(&o, i));
        let want = ([1, 1 + clip, clip, 2 * clip], 2 + 4 * clip);
        assert_eq!((runs, ran(&o, "")), want, "{o}");
        assert!(w.close().success(), "{}", w.out());
    }

    #[cfg(not(target_os = "macos"))]
    fn menu_text() {
        println!("  macOS only");
    }

    /// macOS's bar on the Edit place (`keys=` as real presses; the window key, else not reached): a clip (`clip=`,
    /// undo 1), the playhead inside it (`at=1`: a split on a cut is refused), the project saved (`esave=`). Clip and
    /// Playback opened and closed again first (the dump's `open`, `close`, as AppKit tells their delegate), so S and →
    /// find no item left holding them. S, a plain key no item holds while Clip is closed, splits (the editor's own, no
    /// item run); Cmd-Z undoes, Shift-Cmd-Z redoes (('z', Shift-Cmd) matches it), Cmd-Z, then the hidden Cmd-Y
    /// redoes; with nothing to redo Shift-Cmd-Z's item is disabled (the dump's `off`) and its key reaches egui, which
    /// runs nothing (the history kept, and Redo's action never ran: no `edit.redo: disabled` of the run's); → moves the
    /// playhead off the cut, and Split Clip's item (`menu=`) splits again; Cmd-S writes the project with its clips and
    /// the close button's dot goes; ⌫ deletes the clip selected, the dot back. Then, settled, the commands run in all:
    /// Undo and Redo twice each, Split Clip and Save once (none late of a key that runs none).
    #[cfg(target_os = "macos")]
    fn menu_edit() {
        let t = Tmp::new("menuedit");
        let d = t.d.clone();
        let rec = short(&d);
        let ep = t.sock("e1");
        let p = t.t.join("p.x5edit");
        let more = format!(
            ",clip={},at=1,sel=0,esave={},keys={},menu={},menudump={}",
            rec.display(),
            p.display(),
            t.t.join("keys").display(),
            t.t.join("menu").display(),
            t.t.join("dump").display()
        );
        let mut w = t.window_with("menuedit", &ep, &d, &d, &more);
        w.said("x5desk editor: settled", 120.0);
        w.said("x5desk: editor: history 1/0\n", 10.0);
        if !layout(&w) {
            assert!(w.close().success(), "{}", w.out());
            return;
        }
        // Clip and Playback opened and closed: their plain keys gone again
        for s in ["open clip", "close clip", "open play", "close play"] {
            bar_dump_with(&t, &w, s);
        }
        let clips = |p: &Path| {
            (std::fs::read_to_string(p).unwrap_or_default())
                .matches("{\"file\": ")
                .count()
        };
        assert_eq!(clips(&p), 1, "saved by the hook");
        let h = |w: &Win, s: &str| {
            w.out()
                .matches(&format!("x5desk: editor: history {s}\n"))
                .count()
        };
        // each key, and the history line it gives (a count of that line), the item it runs
        let steps: [(&str, &str, usize, Option<&str>); 6] = [
            ("s", "2/0", 1, None),
            ("cmd+z", "1/1", 1, Some("edit.undo")),
            ("cmd+shift+z", "2/0", 2, Some("edit.redo")),
            ("cmd+z", "1/1", 2, Some("edit.undo")),
            ("cmd+y", "2/0", 3, Some("edit.redo")),
            ("right", "", 0, None),
        ];
        for (k, hist, n, id) in steps {
            let (at, r) = (w.out().len(), ran(&w.out(), ""));
            keyed(&t, &w, k);
            let ok = match hist {
                "" => {
                    std::thread::sleep(Duration::from_millis(500));
                    true
                }
                s => until(10.0, || h(&w, s) == n),
            };
            if !keyed_check(ok, k, &w, at) {
                assert!(w.close().success(), "{}", w.out());
                return;
            }
            let o = w.out();
            let want = id.map_or(0, |i| ran(&o[at..], i));
            assert_eq!(ran(&o, ""), r + id.is_some() as usize, "{k}: {o}");
            assert_eq!(want, id.is_some() as usize, "{k}: {o}");
        }
        // nothing to redo: Redo's item disabled, its key egui's, which runs nothing; AppKit performed no Redo (its
        // `redo:` would ask, and the run say it refused)
        let g = got(&t, &w, "edit.redo");
        assert!(g.contains(" off "), "Redo off: {g}");
        let (at, n) = (
            w.out().len(),
            w.out().matches("x5desk: editor: history ").count(),
        );
        keyed(&t, &w, "cmd+shift+z");
        std::thread::sleep(Duration::from_secs(1));
        let o = w.out();
        let m = o.matches("x5desk: editor: history ").count();
        assert!(
            !o[at..].contains("x5desk: menu: ran")
                && !o[at..].contains("x5desk: menu: edit.redo: disabled")
                && m == n,
            "nothing to redo: {o}"
        );
        // the key reached the window, else it proved nothing
        if key_since(&w, at) != "yes" {
            keyed_check(false, "Shift-Cmd-Z with Redo disabled", &w, at);
            assert!(w.close().success(), "{}", w.out());
            return;
        }
        // off the cut, Split Clip's item splits again
        let at = w.out().len();
        item(&t, "clip.split");
        let ok = until(10.0, || {
            h(&w, "3/0") == 1 && ran(&w.out(), "clip.split") == 1
        });
        if !keyed_check(ok, "Split Clip's item", &w, at) {
            assert!(w.close().success(), "{}", w.out());
            return;
        }
        // Cmd-S: the project written again, its three clips; the close button's dot, up for the splits, gone
        let dots = ["on", "off"].map(|s| format!("x5desk: window: the unsaved dot {s}\n"));
        let dots = [dots[0].as_str(), dots[1].as_str()];
        assert_eq!(last_of(&w.out(), &dots), Some(dots[0]), "{}", w.out());
        keyed(&t, &w, "cmd+s");
        w.said("x5desk: menu: ran file.save", 10.0);
        assert!(until(10.0, || clips(&p) == 3), "saved: {}", clips(&p));
        let ok = until(10.0, || last_of(&w.out(), &dots) == Some(dots[1]));
        assert!(ok, "the dot gone once saved:\n{}", w.out());
        // ⌫: the editor's own (an item shows it only while Edit is open), the clip selected deleted; the dot again
        keyed(&t, &w, "backspace");
        assert!(until(10.0, || h(&w, "4/0") == 1), "{}", w.out());
        let ok = until(10.0, || last_of(&w.out(), &dots) == Some(dots[0]));
        assert!(ok, "the dot for the change:\n{}", w.out());
        // every command run, counted once it all settled: a late run of a key that should have run none (→ as Next
        // Frame, a disabled Redo's Shift-Cmd-Z) shows here, past its step's own wait
        std::thread::sleep(Duration::from_secs(1));
        let o = w.out();
        let runs = ["edit.undo", "edit.redo", "clip.split", "file.save"].map(|i| ran(&o, i));
        assert_eq!((runs, ran(&o, "")), ([2, 2, 1, 1], 6), "{o}");
        assert!(w.close().success(), "{}", w.out());
    }

    #[cfg(not(target_os = "macos"))]
    fn menu_edit() {
        println!("  macOS only");
    }

    /// macOS's bar with the window minimised as by its yellow button (`minfile=`, AppKit's own): the window key, the
    /// dump has Zoom In (on the window's content) enabled; minimised, disabled (no key window); Settings' item (it
    /// shows something) brings the window back first (`… window shown first`), runs, and the window is shown and
    /// focused once restored for that (`refocus fronted`; `logic` ran while minimised); Zoom In enabled again; Cmd-M
    /// (`window.min`, AppKit's `performMiniaturize:`) minimises it again. A locked screen restores and draws too; only
    /// the key window's parts are not reached there.
    #[cfg(target_os = "macos")]
    fn menu_min() {
        let t = Tmp::new("menumin");
        let d = t.d.clone();
        let ep = t.sock("e1");
        let min = t.t.join("min");
        let more = format!(
            ",keys={},menu={},menudump={},minfile={}",
            t.t.join("keys").display(),
            t.t.join("menu").display(),
            t.t.join("dump").display(),
            min.display()
        );
        let mut w = t.window_with("menumin", &ep, &d, &d, &more);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        w.said("x5desk: tab: library\n", 30.0);
        let at = w.out().len();
        let key = got(&t, &w, "view.zoomin").contains(" on ");
        let key = keyed_check(key, "Zoom In enabled, the window key", &w, at);
        let at = w.out().len();
        put(&min, b"");
        w.said("x5desk: minfile: windows miniaturized: 1", 20.0);
        let ok = until(40.0, || {
            w.out()[at..].contains("x5desk: window: hidden after")
        });
        assert!(ok, "{}", w.out());
        assert!(got(&t, &w, "view.zoomin").contains(" off "), "{}", w.out());
        let at = w.out().len();
        item(&t, "app.settings");
        let o = w.said("x5desk: window: focused again once restored", 30.0);
        // focused for `run:`'s restore (`fronted`), which may land before the pass that takes the ask: then that pass
        // finds the window no longer minimised
        for l in [
            "x5desk: menu: app.settings: window shown first",
            "x5desk: menu: app.settings: refocus fronted",
            "x5desk: window: shown again",
            "x5desk: tab: settings",
        ] {
            assert!(o[at..].contains(l), "{l}: {o}");
        }
        assert_eq!(ran(&o[at..], "app.settings"), 1, "{o}");
        if !key {
            assert!(w.close().success(), "{}", w.out());
            return;
        }
        let at = w.out().len();
        let ok = until(10.0, || got(&t, &w, "view.zoomin").contains(" on "));
        if !keyed_check(ok, "Zoom In enabled again", &w, at) {
            assert!(w.close().success(), "{}", w.out());
            return;
        }
        if !layout(&w) {
            assert!(w.close().success(), "{}", w.out());
            return;
        }
        let at = w.out().len();
        keyed(&t, &w, "cmd+m");
        let ok = until(10.0, || {
            w.out()[at..].contains("x5desk: window: hidden after")
        });
        keyed_check(ok, "Cmd-M", &w, at);
        assert!(w.close().success(), "{}", w.out());
    }

    #[cfg(not(target_os = "macos"))]
    fn menu_min() {
        println!("  macOS only");
    }

    /// macOS's bar under the quit question (an agent's export running, a close by `askclose=`; no `quitq=`, which
    /// would answer it in the pass it shows): the dump has the places, the file and the content items off, Quit on,
    /// AppKit's Hide on, zoom by the window key (it stays on under a question), and with the window key (else not
    /// reached) AppKit's Minimize and our full screen on; Cmd-1 runs nothing, the Library's item never performed; the
    /// question's Cancel (`press=quit-cancel`) and the items are on again.
    #[cfg(target_os = "macos")]
    fn menu_modal() {
        let t = Tmp::new("menumodal");
        let d = t.d.clone();
        let src = long(&d);
        let ep = t.sock("e1");
        let more = format!(
            ",askclose={},keys={},menudump={}{}",
            t.t.join("ask").display(),
            t.t.join("keys").display(),
            t.t.join("dump").display(),
            presses(&t)
        );
        let mut w = t.window_with("menumodal", &ep, &d, &d, &more);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        if !layout(&w) {
            assert!(w.close().success(), "{}", w.out());
            return;
        }
        let mut a = t.mcp(&ep, &d, false);
        a.kind("window", 30.0);
        let _j = exporting(&mut a, &src);
        ask(&t);
        assert!(until(30.0, || asked(&w.out()).len() == 1), "{}", w.out());
        let ok = until(30.0, || dumped(&t, &w, "view.library").contains(" off "));
        assert!(ok, "the places held:\n{}", w.out());
        let at = w.out().len();
        let o = bar_dump(&t, &w);
        let o = o.as_str();
        let got_of = |id: &str| {
            let p = format!("x5desk: menu: {id} | want ");
            let l = o
                .lines()
                .find(|l| l.starts_with(&p))
                .unwrap_or_else(|| panic!("{id}: {o}"));
            l.split_once(" | got ").unwrap().1.to_string()
        };
        for id in [
            "view.library",
            "app.settings",
            "file.new",
            "file.close",
            "clip.split",
        ] {
            assert!(got_of(id).contains(" off "), "{id}: {o}");
        }
        assert!(got_of("app.quit").contains(" on "), "{o}");
        // AppKit's own as AppKit validates them: Hide always, Minimize with the window key, as full screen (the egui
        // question is no sheet of AppKit's)
        assert!(got_of("app.hide").contains(" appkit-on "), "{o}");
        let on =
            got_of("window.min").contains(" appkit-on ") && got_of("view.full").contains(" on ");
        keyed_check(on, "Minimize and full screen on under the question", &w, at);
        assert!(o.contains("x5desk: menu: dump: 0 mismatches\n"), "{o}");
        let at = w.out().len();
        keyed(&t, &w, "cmd+1");
        std::thread::sleep(Duration::from_secs(1));
        let o = w.out();
        // no item performed (its `run:` would ask, and the run say it refused)
        for no in [
            "x5desk: menu: ran",
            "x5desk: tab: library",
            "x5desk: menu: view.library: disabled",
        ] {
            assert!(!o[at..].contains(no), "Cmd-1 under the question: {no}: {o}");
        }
        press(&t, &w, &["quit-cancel"]);
        w.said("x5desk: quit: answered cancel", 10.0);
        let ok = until(10.0, || got(&t, &w, "view.library").contains(" on "));
        assert!(ok, "the places on again:\n{}", w.out());
        assert!(w.close().success(), "{}", w.out());
        assert!(a.close().success(), "{}", a.stderr());
    }

    #[cfg(not(target_os = "macos"))]
    fn menu_modal() {
        println!("  macOS only");
    }

    /// macOS's bar in British English: a start with `lang=en-GB` has Minimise (the bar's item as AppKit holds it); a
    /// start in US English (the hook's without `lang=`: the source's, whatever the system's, `Prefs::locale`) has
    /// Minimize, and after the hook's `setlang=en-GB` the end of the next UI pass retitles the bar
    /// (`menu::mac::retitle`, from inside a pass): Minimise, the window alive. Each window's first dump waits for the
    /// bar (`x5desk: menu: layout`, said once it is up): one read before would have the table's side alone.
    #[cfg(target_os = "macos")]
    fn menu_gb() {
        let t = Tmp::new("menugb");
        let d = t.d.clone();
        let ep = t.sock("e1");
        let hooks = format!(",menudump={}", t.t.join("dump").display());
        let mut w = t.window_with("menugb", &ep, &d, &d, &format!(",lang=en-GB{hooks}"));
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        w.said("x5desk: menu: layout ", 60.0);
        let g = got(&t, &w, "window.min");
        assert!(g.starts_with("\"Minimise\" performMiniaturize: "), "{g}");
        assert!(w.close().success(), "{}", w.out());
        drop(w);
        let lang = t.t.join("lang");
        let more = format!("{hooks},setlang={}", lang.display());
        let mut w = t.window_with("menugb-us", &ep, &d, &d, &more);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        w.said("x5desk: menu: layout ", 60.0);
        let g = got(&t, &w, "window.min");
        assert!(g.starts_with("\"Minimize\" performMiniaturize: "), "{g}");
        hand(&lang, b"en-GB");
        let ok = until(10.0, || {
            got(&t, &w, "window.min").starts_with("\"Minimise\" performMiniaturize: ")
        });
        assert!(ok && w.alive(), "retitled:\n{}", w.out());
        if !layout(&w) {
            assert!(w.close().success(), "{}", w.out());
            return;
        }
        let o = bar_dump(&t, &w);
        assert!(o.contains("x5desk: menu: dump: 0 mismatches\n"), "{o}");
        assert!(w.close().success(), "{}", w.out());
    }

    #[cfg(not(target_os = "macos"))]
    fn menu_gb() {
        println!("  macOS only");
    }

    /// The menus' stage-5 items: on macOS through the bar (`menuextras`), then everywhere through the logo's popup
    /// (`menuextras-p`, `menubar=off` on macOS) ([`extras`]).
    fn menu_extras() {
        #[cfg(target_os = "macos")]
        extras(true);
        extras(false);
    }

    /// File › Open Recent, Edit › Find… and the Stream menu, through macOS's bar (`bar`: `menu=` performs the bar's
    /// items, Open Recent's built first as AppKit builds it, `keys=` real presses) or the logo's popup (its press
    /// names, Open Recent's a submenu of File's; `keys=` egui's). Two synthetic recordings of one name in two folders
    /// opened as the user opens them (`uopen=`); the older one's item, picked on the Edit place before anything built
    /// the bar's Open Recent (no dump yet: `menu=` builds it), opens it (`menu: file.recent.1: opens <it>`), the
    /// Library shown with it (`library: shows: <it>`), through the bar on the window minimised as by its yellow button
    /// (`minfile=`), shown first and focused for that (`refocus fronted`). Open Recent lists them newest first, told
    /// apart by their folders, then Clear Menu, as the dump has them (the bar's side too, no mismatch, its items in
    /// that order). Go Live with RTMP switched on and waiting for it (`notlive`, to a local port nothing listens on: no
    /// network) puts the stream live, Go Live off and Stop Streaming on, and the output thread runs it (its line with
    /// RTMP); Stop Streaming stops it (a line without). A file renamed away is off once the Library's look finds it
    /// gone (the bar's item too) and its item runs nothing (`… disabled`). Clear Menu empties the list: Open Recent
    /// holds Clear Menu alone, off (the bar nothing else), `menu=file.recent.0` finds no item, and the recents are none
    /// at the end, while the editor's media keep the recording opened. Then Cmd/Ctrl+F on the Stream place shows the
    /// Library's browser with its search field focused, no picture search made by it, typing goes there; through the
    /// popup (Escape, Tab to the logo, F10, Edit › Find… by the keys, run once) it ends there too, not on the logo the
    /// popup had found and gives back. The close waits for the picture search the first word typed started (`library:
    /// picture search: done`), which it would wait for itself, past the exit's bound.
    fn extras(bar: bool) {
        let name = ["menuextras-p", "menuextras"][bar as usize];
        let t = Tmp::new(name);
        let d = t.d.clone();
        let ep = t.sock("e1");
        let a = short(&d);
        let b = d.join("other").join("synth72.insv");
        std::fs::create_dir_all(b.parent().unwrap()).unwrap();
        export::synth::insv(&b, 72, 256).unwrap();
        let port = (std::net::TcpListener::bind("127.0.0.1:0").unwrap())
            .local_addr()
            .unwrap()
            .port();
        let (uopen, min) = (t.t.join("uopen"), t.t.join("min"));
        let more = format!(
            ",stab=off,rtmp=rtmp://127.0.0.1:{port}/live/k,notlive,uopen={},menu={},menudump={},keys={}{}{}",
            uopen.display(),
            t.t.join("menu").display(),
            t.t.join("dump").display(),
            t.t.join("keys").display(),
            presses(&t),
            match bar {
                true => format!(",minfile={}", min.display()),
                false => ",menubar=off".into(),
            }
        );
        let mut w = t.window_with(name, &ep, &d, &d, &more);
        w.said("x5desk: tab: library\n", 60.0);
        let canon = |p: &Path| std::fs::canonicalize(p).unwrap().display().to_string();
        let shows = |p: &Path| format!("x5desk: library: shows: {}\n", canon(p));
        let since = |w: &Win, at: usize, l: &str, secs: f64| {
            let ok = until(secs, || w.out()[at..].contains(l));
            assert!(ok, "no {l:?}:\n{}", &w.out()[at..]);
        };
        // the user's opens: Open Recent's items, newest first
        for p in [&a, &b] {
            let at = w.out().len();
            hand(&uopen, p.display().to_string().as_bytes());
            since(&w, at, &shows(p), 60.0);
        }
        // the older file, before any dump built the bar's Open Recent, from another place (the Library shown for it):
        // through the bar on the window minimised as the user minimises it, shown first
        let at = w.out().len();
        item(&t, "view.edit");
        since(&w, at, "x5desk: tab: editor\n", 20.0);
        #[cfg(target_os = "macos")]
        if bar {
            let at = w.out().len();
            put(&min, b"");
            since(&w, at, "x5desk: minfile: windows miniaturized: 1", 20.0);
            since(&w, at, "x5desk: window: hidden after", 40.0);
        }
        let at = w.out().len();
        item(&t, "file.recent.1");
        since(&w, at, "x5desk: tab: library\n", 30.0);
        since(&w, at, &shows(&a), 30.0);
        let o = w.out();
        let opens = format!("x5desk: menu: file.recent.1: opens {}\n", canon(&a));
        assert_eq!(ran(&o[at..], "file.recent.1"), 1, "{o}");
        assert!(o[at..].contains(&opens), "{o}");
        if bar {
            since(&w, at, "x5desk: window: focused again once restored", 30.0);
            let o = w.out();
            for l in [
                "x5desk: menu: file.recent.1: enabled",
                "x5desk: window: shown again",
                "x5desk: menu: file.recent.1: window shown first",
                "x5desk: menu: file.recent.1: refocus fronted",
            ] {
                assert!(o[at..].contains(l), "{l}: {o}");
            }
        }
        println!("  a recent file opened");
        // Open Recent newest first, the file opened now first, by name and folder, then Clear Menu
        let entry =
            |dir: &str, on: &str| format!("\"synth72.insv — {dir}\" run: - 0x0 {on} - shown");
        let clear = |on: &str| format!("\"Clear Menu\" run: - 0x0 {on} - shown");
        let ok = until(10.0, || {
            dumped(&t, &w, "file.recent.0") == entry("agent", "on")
        });
        assert!(ok, "the file opened newest: {}", w.out());
        assert_eq!(dumped(&t, &w, "file.recent.1"), entry("other", "on"));
        assert_eq!(dumped(&t, &w, "file.recent.clear"), clear("on"));
        assert_eq!(
            dumped(&t, &w, "file.recent"),
            "\"Open Recent\" recent - 0x0 on - shown"
        );
        #[cfg(target_os = "macos")]
        if bar {
            let o = bar_dump(&t, &w);
            assert!(o.contains("x5desk: menu: dump: 0 mismatches\n"), "{o}");
            let held = "x5desk: menu: dump: file.recent items: file.recent.0, file.recent.1, separator, \
                        file.recent.clear\n";
            assert!(o.contains(held), "{o}");
            let g = got(&t, &w, "file.recent.0");
            assert!(g.starts_with(&entry("agent", "on")), "the bar's: {g}");
            assert!(got(&t, &w, "file.recent.clear").starts_with(&clear("on")));
        }
        println!("  Open Recent listed");
        // Go Live, then Stop Streaming: the output thread's lines with RTMP, then without
        assert_eq!(
            dumped(&t, &w, "stream.go"),
            "\"Go Live\" run: - 0x0 on - shown"
        );
        assert!(dumped(&t, &w, "stream.stop").contains(" off "));
        let lines = |w: &Win, at: usize| -> Vec<String> {
            (w.out()[at..].lines())
                .filter(|l| l.starts_with("x5desk live: "))
                .map(String::from)
                .collect()
        };
        let at = w.out().len();
        item(&t, "stream.go");
        let ok = until(10.0, || ran(&w.out()[at..], "stream.go") == 1);
        assert!(ok, "Go Live:\n{}", w.out());
        let ok = until(10.0, || {
            dumped(&t, &w, "stream.go").contains(" off ")
                && dumped(&t, &w, "stream.stop").contains(" on ")
        });
        assert!(ok, "live:\n{}", w.out());
        let ok = until(20.0, || lines(&w, at).iter().any(|l| l.contains("; RTMP ")));
        assert!(ok, "the stream runs:\n{}", w.out());
        let at = w.out().len();
        item(&t, "stream.stop");
        let ok = until(10.0, || ran(&w.out()[at..], "stream.stop") == 1);
        assert!(ok, "Stop Streaming:\n{}", w.out());
        let ok = until(10.0, || dumped(&t, &w, "stream.go").contains(" on "));
        assert!(ok, "not live:\n{}", w.out());
        let ok = until(20.0, || {
            lines(&w, at).iter().any(|l| !l.contains("; RTMP "))
        });
        assert!(ok, "the stream stopped:\n{}", w.out());
        println!("  Go Live, Stop Streaming");
        // the other file gone (renamed away): its item off once the Library's look found it so, the bar's too, and
        // runs nothing
        std::fs::rename(&b, b.with_extension("away")).unwrap();
        let ok = until(20.0, || {
            dumped(&t, &w, "file.recent.1") == entry("other", "off")
        });
        assert!(ok, "{}", dump_of(&t, &w, "file.recent.1"));
        #[cfg(target_os = "macos")]
        if bar {
            let o = bar_dump(&t, &w);
            assert!(o.contains("x5desk: menu: dump: 0 mismatches\n"), "{o}");
            let g = got(&t, &w, "file.recent.1");
            assert!(g.starts_with(&entry("other", "off")), "the bar's: {g}");
        }
        let at = w.out().len();
        item(&t, "file.recent.1");
        since(&w, at, "x5desk: menu: file.recent.1: disabled\n", 10.0);
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(ran(&w.out()[at..], "file.recent.1"), 0, "{}", w.out());
        println!("  a gone file's item off");
        // Clear Menu: Clear Menu alone, off (before Find…: the picture search the word typed starts reads the recents'
        // recordings, which would still run as the window closes)
        let at = w.out().len();
        item(&t, "file.recent.clear");
        let ok = until(10.0, || ran(&w.out()[at..], "file.recent.clear") == 1);
        assert!(ok, "Clear Menu:\n{}", w.out());
        let ok = until(10.0, || dumped(&t, &w, "file.recent.clear") == clear("off"));
        assert!(ok, "{}", w.out());
        let o = dump_of(&t, &w, "file.recent.clear");
        let at = w.out().rfind("x5desk: menu: file.recent |").unwrap();
        assert!(
            !w.out()[at..].contains("x5desk: menu: file.recent.0"),
            "{o}"
        );
        // the bar holds Clear Menu alone too, no item of the old list nor a separator
        #[cfg(target_os = "macos")]
        if bar {
            let o = bar_dump(&t, &w);
            assert!(o.contains("x5desk: menu: dump: 0 mismatches\n"), "{o}");
            assert!(!o.contains("x5desk: menu: file.recent.0"), "{o}");
            let held = "x5desk: menu: dump: file.recent items: file.recent.clear\n";
            assert!(o.contains(held), "{o}");
        }
        // and no first file's item to pick
        let at = w.out().len();
        item(&t, "file.recent.0");
        let none = match bar {
            true => "x5desk: menu: file.recent.0: no such item\n",
            false => "x5desk: press: menu-file.recent.0: not shown\n",
        };
        since(&w, at, none, 10.0);
        assert_eq!(ran(&w.out()[at..], "file.recent.0"), 0, "{}", w.out());
        println!("  Clear Menu");
        // Find…: the browser, from another place, typing into its search field
        #[cfg(target_os = "macos")]
        if bar && !layout(&w) {
            assert!(w.close().success(), "{}", w.out());
            return;
        }
        let at = w.out().len();
        item(&t, "view.stream");
        since(&w, at, "x5desk: tab: live\n", 20.0);
        let at = w.out().len();
        keyed(&t, &w, "cmd+f");
        since(&w, at, "x5desk: tab: library\n", 10.0);
        since(&w, at, "x5desk: library: shows: none\n", 10.0);
        keyed(&t, &w, "text:z");
        since(&w, at, "x5desk: library: search: z\n", 10.0);
        let o = w.out();
        assert_eq!(ran(&o[at..], "edit.find"), 1, "{o}");
        // the picture search made by the word typed, not by Find…'s focus (said in Find…'s pass, before the key)
        let z = at + o[at..].find("x5desk: keys: text:z\n").unwrap();
        let p = "x5desk: library: picture search: ";
        assert!(!o[at..z].contains(p) && o[z..].contains(p), "{o}");
        // through the popup, the logo focused when it opened (it gives the focus back to it): the field has it
        if !bar {
            let at = w.out().len();
            keyed(&t, &w, "escape");
            keyed(&t, &w, "tab");
            f10(&t, &w);
            for k in ["down", "right", "enter"] {
                keyed(&t, &w, k)
            }
            since(&w, at, "x5desk: menu: ran edit.find", 10.0);
            keyed(&t, &w, "text:y");
            since(&w, at, "x5desk: library: search: zy\n", 10.0);
            assert_eq!(ran(&w.out()[at..], "edit.find"), 1, "{}", w.out());
        }
        searched(&w);
        println!("  Find…");
        assert!(w.close().success(), "{}", w.out());
        let o = w.out();
        let rec = (o.lines()).find_map(|l| l.strip_prefix("x5desk: library: recent "));
        assert_eq!(rec, Some("[]"), "{o}");
        // not the editor's media: the recording opened last (the two of one name count as one there)
        let media = (o.lines()).find_map(|l| l.strip_prefix("x5desk: library: media "));
        assert_eq!(media, Some(format!("[{:?}]", canon(&a)).as_str()), "{o}");
    }

    /// What Pause, Resume and Stop agents' jobs must leave as it was (they hold in memory only): the agents' tiers
    /// file (`<agents>/mcp`) and every file under the case's config dir, with their bytes.
    fn kept(t: &Tmp) -> Vec<(PathBuf, Option<Vec<u8>>)> {
        fn walk(d: &Path, v: &mut Vec<(PathBuf, Option<Vec<u8>>)>) {
            let Ok(r) = std::fs::read_dir(d) else { return };
            for e in r.flatten() {
                match e.file_type().is_ok_and(|f| f.is_dir()) {
                    true => walk(&e.path(), v),
                    false => v.push((e.path(), std::fs::read(e.path()).ok())),
                }
            }
        }
        let mut v = vec![(t.d.join("mcp"), std::fs::read(t.d.join("mcp")).ok())];
        walk(&t.t.join("cfg"), &mut v);
        v.sort();
        v
    }

    /// The Agents header as the window drew it last (`x5desk: activity: head: …`, its texts and buttons in drawing
    /// order joined by ` | `).
    fn head_of(w: &Win) -> String {
        let o = w.out();
        let mut l = o
            .lines()
            .filter_map(|l| l.strip_prefix("x5desk: activity: head: "));
        l.next_back().unwrap_or_default().to_string()
    }

    /// The Agents header's lines once they hold `s` (up to `secs`).
    fn heads(w: &Win, s: &str, secs: f64) -> String {
        assert!(
            until(secs, || head_of(w).contains(s)),
            "no {s:?} in the header: {}\n{}",
            head_of(w),
            w.out()
        );
        head_of(w)
    }

    /// Activity's Agents header while the window hosts (stage 7b), as drawn: its host line with the agents counted and
    /// what the window lends them, Pause agents while this window is open, Stop agents' jobs, the lasting stop, the
    /// recent calls, Show log, no memory note (the kept files its host's own); an agent's call among the recent calls
    /// with a marker password put through its arguments shown scrubbed (R6: the calls are the log's scrubbed lines),
    /// the marker nowhere in the window's output; Pause refuses the agent's new export in Pause's words (the job tools
    /// still answer) and the header says it is paused, Resume lets the agent on again, both in memory only (the tiers
    /// file and the window's config as they were); Show log names the agents' log (said under the hook instead of
    /// opening a file manager).
    fn head() {
        let t = Tmp::new("head");
        let d = t.d.clone();
        let src = synth(&d);
        let ep = t.sock("e1");
        let more = format!(",activity=agents{}", presses(&t));
        let mut w = t.window_with("head", &ep, &d, &d, &more);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let host = "Agents work through this window: its camera session and GPU";
        heads(&w, &format!("{host} (0 connected)"), 60.0);
        let mut a = t.mcp(&ep, &d, false);
        a.kind("window", 30.0);
        let h = heads(&w, &format!("{host} (1 connected)"), 30.0);
        assert!(
            h.starts_with(&format!(
                "AGENTS | {host} (1 connected) | Pause agents while this window is open | Stop agents' jobs | For a \
                 lasting stop, switch the tiers off in Settings › AI agents. | RECENT CALLS | Show log | "
            )),
            "{h}"
        );
        assert!(
            !h.contains("keeps agents' jobs in memory"),
            "its kept files its own: {h}"
        );
        let p = format!("/{}.insv", mcp::sim::MARKER);
        error(&a.call("file_info", json!({ "path": p })));
        let h = heads(&w, " file_info ", 30.0);
        assert!(
            h.contains("file_info {\"path\":\"/[redacted].insv\"} error: ")
                && !h.contains(mcp::sim::MARKER),
            "{h}"
        );
        // paused: the agent's export refused, the job tools answered; resumed: it goes; in memory only
        let files = kept(&t);
        press(&t, &w, &["pause"]);
        heads(
            &w,
            "Resume | Stop agents' jobs | Paused while this window is open: agents' new calls are refused, what runs \
             goes on.",
            10.0,
        );
        assert_eq!(kept(&t), files, "Pause wrote nothing");
        let x = json!({ "path": src, "preset": "pano57", "raft": false, "stabilisation": "off" });
        let e = error(&a.call_in("export", x.clone(), 30));
        assert!(e.contains("paused agents") && e.contains("Activity"), "{e}");
        a.ok("job_list", json!({}));
        press(&t, &w, &["resume"]);
        heads(&w, "Pause agents while this window is open", 10.0);
        assert_eq!(kept(&t), files, "Pause and Resume wrote nothing");
        let j = a.ok_in("export", x, 120)["job"].clone();
        a.ok("job_cancel", json!({ "job": j }));
        press(&t, &w, &["log"]);
        w.said(
            &format!(
                "x5desk: activity: show log: {}\n",
                d.join("mcp.log").display()
            ),
            10.0,
        );
        assert!(w.close().success(), "{}", w.out());
        assert!(!w.out().contains(mcp::sim::MARKER), "{}", w.out());
        assert!(a.close().success(), "{}", a.stderr());
    }

    /// Stop agents' jobs (stage 7b): with an agent's export, its slow download and its recording running, Stop asks
    /// first, listing them (the menus' keys held meanwhile, `keys=`); Cancel leaves all three running; Stop pauses
    /// agents first (their calls refused but the job tools; the header says so), then cancels the export and the
    /// download and stops the recording (its clip on the card); in memory only (the tiers file and the window's config
    /// as they were).
    fn head_stop() {
        let t = Tmp::new("headstop");
        let d = t.d.clone();
        let src = long(&d);
        let file = src.file_stem().unwrap().to_string_lossy().to_string();
        let ep = t.sock("e1");
        let more = format!(",activity=agents,drate=0.02{}{}", presses(&t), holds(&t));
        let mut w = t.window_with("headstop", &ep, &d, &d, &more);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let mut a = t.mcp(&ep, &d, false);
        a.kind("window", 30.0);
        let j = exporting(&mut a, &src);
        let k = key(&mut a, "VID_20260116_152935_00_603.insv");
        let jd = a.ok("album_download", json!({ "keys": [k] }))["job"].clone();
        a.until(&jd, 30, |v| v["done_bytes"].as_u64().is_some_and(|b| b > 0));
        a.ok("capture_mode", json!({ "mode": "VIDEO_NORMAL" }));
        let before = album_keys(&mut a);
        assert_eq!(
            a.ok("capture_record", json!({ "action": "start" }))["capturing"],
            true
        );
        heads(&w, "Stop agents' jobs", 30.0);
        let files = kept(&t);
        press(&t, &w, &["stop"]);
        w.said("x5desk: activity: stop asked: ", 10.0);
        held(&t, &w, "view.activity", "cmd+5", || {
            press(&t, &w, &["stop-no"])
        });
        let o = w.said("x5desk: activity: stop answered no", 10.0);
        let q = (o.lines())
            .find_map(|l| l.strip_prefix("x5desk: activity: stop asked: "))
            .unwrap();
        println!("  asked: {q}");
        assert!(
            q.starts_with(
                "This cancels agents' renders and downloads and stops a recording an agent started"
            ) && q.contains(&format!("An agent's export {file}_pano57.mp4: "))
                && q.contains("; A recording an agent started: 0:")
                && q.ends_with("; An agent's download: its partial file kept"),
            "{q}"
        );
        assert_eq!(a.ok("job_status", json!({ "job": j }))["state"], "running");
        assert_eq!(a.ok("job_status", json!({ "job": jd }))["finished"], false);
        assert_eq!(a.ok("capture_status", json!({}))["capturing"], true);
        press(&t, &w, &["stop", "stop-yes"]);
        let o = w.said(
            "x5desk: activity: stopped agents' jobs: 2; their recording: ",
            20.0,
        );
        let r = (o.lines())
            .find_map(|l| {
                l.strip_prefix("x5desk: activity: stopped agents' jobs: 2; their recording: ")
            })
            .unwrap();
        assert!(
            r.starts_with("stopped the recording this host started: "),
            "{r}"
        );
        let at = |s: &str| o.find(s).unwrap_or_else(|| panic!("no {s:?}:\n{o}"));
        assert!(
            at("x5desk: activity: stop answered yes") < at("x5desk: activity: stop: agents paused")
                && at("x5desk: activity: stop: agents paused")
                    < at("x5desk: activity: stopped agents' jobs"),
            "paused first: {o}"
        );
        for x in [&j, &jd] {
            let v = a.until(x, 20, |v| v["finished"] == true);
            assert_eq!(v["state"], "cancelled", "{v}");
        }
        let s = a.ok("status", json!({}));
        assert_eq!(s["camera"]["recording"], false, "{s}");
        let e = error(&a.call("camera_status", json!({})));
        assert!(e.contains("paused agents"), "{e}");
        heads(
            &w,
            "Resume | Stop agents' jobs | Paused while this window is open",
            10.0,
        );
        assert_eq!(kept(&t), files, "Stop and its Pause wrote nothing");
        assert!(w.close().success(), "{}", w.out());
        a.kind("headless", 20.0);
        assert_eq!(a.ok("camera_connect", json!({}))["connection"], "on");
        let after = album_keys(&mut a);
        let new: Vec<_> = after.iter().filter(|k| !before.contains(k)).collect();
        assert_eq!(new.len(), 1, "the recording's clip on the card: {new:?}");
        assert!(a.close().success(), "{}", a.stderr());
    }

    /// Take over now from the Agents header, and from Settings' AI agents line (stage 7b): a headless host runs an
    /// agent's export, so the window waits: the header says what for (the export and its share), with Take over now
    /// (Settings' line, with the button); pressed, the export ends with `host::TOOK` and the window hosts.
    fn head_take() {
        for (name, more) in [
            ("headtake", ",activity=agents"),
            ("cardtake", ",settings=agents"),
        ] {
            let t = Tmp::new(name);
            let d = t.d.clone();
            let src = long(&d);
            let ep = t.sock("e1");
            let mut a = t.mcp(&ep, &d, false);
            a.kind("headless", 30.0);
            let j = exporting(&mut a, &src);
            let more = format!("{more}{}", presses(&t));
            let mut w = t.window_with(name, &ep, &d, &d, &more);
            match name {
                "headtake" => {
                    let h = heads(&w, "An agent's x5desk mcp is finishing an export (", 60.0);
                    assert!(
                        h.contains(" %); this window takes over then | Take over now"),
                        "{h}"
                    );
                }
                _ => drop(w.said(
                    "x5desk: settings: agents: An agent's x5desk mcp finishes its jobs first; this window hosts \
                     agents then\n",
                    60.0,
                )),
            }
            assert!(
                until(60.0, || log(&d).contains(&format!("{WAITS} (1 renders)"))),
                "{}",
                log(&d)
            );
            press(&t, &w, &["take"]);
            let t0 = Instant::now();
            a.kind("window", 30.0);
            println!("  {name}: taken over {} after the press", secs(t0));
            let v = a.ok("job_status", json!({ "job": j }));
            assert_eq!(
                (&v["state"], &v["note"]),
                (&json!("cancelled"), &json!(mcp::host::TOOK)),
                "{v}"
            );
            if name == "headtake" {
                heads(&w, "Agents work through this window", 30.0);
            }
            assert!(w.close().success(), "{}", w.out());
            a.kind("headless", 20.0);
            assert!(a.close().success(), "{}", a.stderr());
        }
    }

    /// Retry after a failure, from the Agents header and from Settings' AI agents line (stage 7b): the endpoint's dir
    /// missing, the window cannot host and says why, with Retry; the dir made, Retry hosts (nothing asks again by
    /// itself after a failure), and an agent's client reaches the window's host.
    fn head_retry() {
        for (name, more) in [
            ("headretry", ",activity=agents"),
            ("cardretry", ",settings=agents"),
        ] {
            let t = Tmp::new(name);
            let d = t.d.clone();
            let no = t.t.join("no");
            let ep = no.join("e1.sock");
            let more = format!("{more}{}", presses(&t));
            let mut w = t.window_with(name, &ep, &d, &d, &more);
            let bad = "This window hosts no agents: ";
            match name {
                "headretry" => {
                    let h = heads(&w, bad, 60.0);
                    assert!(h.contains(" | Retry"), "{h}");
                }
                _ => drop(w.said(&format!("x5desk: settings: agents: {bad}"), 60.0)),
            }
            // nothing asks again by itself
            std::fs::create_dir(&no).unwrap();
            std::fs::set_permissions(&no, std::fs::Permissions::from_mode(0o700)).unwrap();
            std::thread::sleep(Duration::from_secs(2));
            assert!(!ep.exists(), "hosting without Retry:\n{}", w.out());
            press(&t, &w, &["retry"]);
            match name {
                "headretry" => drop(heads(
                    &w,
                    "Agents work through this window: its camera session and GPU (0 connected)",
                    60.0,
                )),
                _ => drop(w.said(
                    "x5desk: settings: agents: Agents work through this window: 0 agents connected\n",
                    60.0,
                )),
            }
            let mut a = t.mcp(&ep, &d, false);
            a.kind("window", 30.0);
            assert!(w.close().success(), "{}", w.out());
            a.kind("headless", 20.0);
            assert!(a.close().success(), "{}", a.stderr());
        }
    }

    /// The memory note (stage 7b): another process holds the agents' kept files (here the test, their lock), so the
    /// window's host keeps agents' jobs in memory once its wait for them ran out; the header says so, and why.
    fn head_memory() {
        let t = Tmp::new("headmem");
        let d = t.d.clone();
        let ep = t.sock("e1");
        let l = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(d.join("mcp-downloads.lock"))
            .unwrap();
        l.lock().unwrap();
        let mut w = t.window_with("headmem", &ep, &d, &d, ",activity=agents");
        let h = heads(
            &w,
            "This window's host keeps agents' jobs in memory, so Activity lists none of them and they end with it: ",
            60.0,
        );
        assert!(h.contains("another host holds the download queue"), "{h}");
        assert!(w.close().success(), "{}", w.out());
        drop(l);
    }

    /// A screenshot of the Agents header (stage 7b, `X5DESK_SHOT`): agents paused, an agent's call among the recent
    /// calls, taken once the header said so (the hook's `shotgate=`).
    fn head_shot() {
        let t = Tmp::new("headshot");
        let d = t.d.clone();
        let ep = t.sock("e1");
        let (png, gate) = (t.t.join("h.png"), t.t.join("gate"));
        let env = [("X5DESK_SHOT", png.as_os_str())];
        let more = format!(
            ",activity=agents,shotgate={}{}",
            gate.display(),
            presses(&t)
        );
        let mut w = t.window_env("headshot", Some(&ep), &d, &d, &more, &[], &env);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let mut a = t.mcp(&ep, &d, false);
        a.kind("window", 30.0);
        a.ok("camera_status", json!({}));
        heads(&w, " camera_status {} ok ", 30.0);
        // ready for its screenshot long since by then: only the gate holds it
        std::thread::sleep(Duration::from_secs(3));
        press(&t, &w, &["pause"]);
        heads(
            &w,
            "Resume | Stop agents' jobs | Paused while this window is open",
            10.0,
        );
        std::fs::write(&gate, b"").unwrap();
        let x = w.wait(Duration::from_secs(60) + END);
        let o = w.out();
        assert!(x.success(), "{x:?}:\n{o}");
        let at = |s: &str| o.find(s).unwrap_or_else(|| panic!("no {s:?}:\n{o}"));
        assert!(
            at("| Resume | Stop agents' jobs | Paused while") < at("x5desk: screenshot "),
            "the header said it paused first: {o}"
        );
        shot(&o, &png, "headshot");
        assert!(a.close().success(), "{}", a.stderr());
    }

    /// The screenshot the window said it took (`x5desk: screenshot W × H → <png>`): the PNG there, of that size; kept
    /// as `<X5_WINDOW_SHOTS>/<name>.png` when that is set.
    fn shot(o: &str, png: &Path, name: &str) {
        let l = (o.lines())
            .find_map(|l| l.strip_prefix("x5desk: screenshot "))
            .unwrap_or_else(|| panic!("no screenshot:\n{o}"));
        let (wh, p) = l.split_once(" → ").unwrap();
        let (sw, sh) = wh.split_once(" × ").unwrap();
        assert_eq!(Path::new(p), png, "{o}");
        let b = std::fs::read(png).unwrap();
        assert_eq!(&b[1..4], b"PNG");
        let dim = |i: usize| u32::from_be_bytes(b[i..i + 4].try_into().unwrap());
        assert_eq!(
            (dim(16), dim(20)),
            (sw.parse().unwrap(), sh.parse().unwrap())
        );
        println!("  {name}'s screenshot: {wh}");
        if let Some(k) = std::env::var_os("X5_WINDOW_SHOTS") {
            let k = Path::new(&k).join(format!("{name}.png"));
            std::fs::copy(png, &k).unwrap();
            println!("  kept as {}", k.display());
        }
    }

    /// The Disconnect question (stage 7b, R2): with an agent's recording running on the window's camera, the Camera
    /// place's Disconnect asks first; Cancel leaves it recording and connected; Stop it and disconnect pauses agents
    /// (said before the stop), stops the recording (its clip on the card), then disconnects. Without an agent's
    /// recording Disconnect asks nothing, as before. The menus' keys (`keys=`) are held while the question shows, and
    /// while a camera's own question does (Sync time…, `press=sync-time`, answered by Escape), not once answered; a
    /// recording opened while that one shows (`uopen=`: it is over the Viewer then) neither plays by Space nor steps.
    fn disc() {
        for rec in [true, false] {
            let name = if rec { "disc" } else { "disc-none" };
            let t = Tmp::new(name);
            let d = t.d.clone();
            let ep = t.sock("e1");
            let uopen = t.t.join("uopen");
            let more = format!(
                ",camera=settings,stab=off,uopen={},export=flat1080,exportfile={}{}{}",
                uopen.display(),
                t.t.join("never").display(),
                presses(&t),
                holds(&t)
            );
            let mut w = t.window_with(name, &ep, &d, &d, &more);
            assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
            let mut a = t.mcp(&ep, &d, false);
            a.kind("window", 30.0);
            let conn = |a: &mut Kid| a.ok("status", json!({}))["camera"]["connection"].clone();
            assert!(
                until(30.0, || conn(&mut a) == "on"),
                "the window's own camera"
            );
            if !rec {
                // the camera's question holds the menus' keys while drawn, and not once answered (the window clears
                // what the last pass drew)
                press(&t, &w, &["sync-time"]);
                held(&t, &w, "view.camera", "cmd+3", || keyed(&t, &w, "escape"));
                // asked again, then a recording opened: Space and → are the question's, not the Viewer's under it (once
                // the Library is idle: a close during the player's first RAFT stitch can outlast the exit's bound)
                press(&t, &w, &["sync-time"]);
                hand(&uopen, short(&d).display().to_string().as_bytes());
                w.said("x5desk: viewer: frame 0\n", 60.0);
                w.said("x5desk: exportfile: the exports wait for", 120.0);
                let place = |s: &str| until(30.0, || dumped(&t, &w, "view.camera").contains(s));
                assert!(place(" off "), "the question still up:\n{}", w.out());
                let viewer = |w: &Win| w.out().matches("x5desk: viewer: ").count();
                let n = viewer(&w);
                keyed(&t, &w, "space");
                keyed(&t, &w, "right");
                std::thread::sleep(Duration::from_secs(1));
                assert_eq!(viewer(&w), n, "under the question: {}", w.out());
                keyed(&t, &w, "escape");
                assert!(place(" on "), "answered:\n{}", w.out());
                // a pass later: the one after the answer still finds the question's layer (`menu::busy`)
                unpressed(&t, &w, "disc-no");
                keyed(&t, &w, "right");
                w.said("x5desk: viewer: frame 1\n", 20.0);
                keyed(&t, &w, "space");
                w.said("x5desk: viewer: playing\n", 10.0);
                let n = w.out().matches("x5desk: tab: camera\n").count();
                keyed(&t, &w, "cmd+3");
                let ok = until(10.0, || {
                    w.out().matches("x5desk: tab: camera\n").count() > n
                });
                assert!(ok, "the Camera place:\n{}", w.out());
                press(&t, &w, &["disconnect"]);
                assert!(until(10.0, || conn(&mut a) == "off"), "disconnected");
                assert!(
                    !w.out().contains("x5desk: disconnect: asked"),
                    "{}",
                    w.out()
                );
                a.ok("camera_status", json!({}));
                assert!(w.close().success(), "{}", w.out());
                assert!(a.close().success(), "{}", a.stderr());
                continue;
            }
            a.ok("capture_mode", json!({ "mode": "VIDEO_NORMAL" }));
            let before = album_keys(&mut a);
            assert_eq!(
                a.ok("capture_record", json!({ "action": "start" }))["capturing"],
                true
            );
            press(&t, &w, &["disconnect"]);
            let o = w.said("x5desk: disconnect: asked: ", 10.0);
            let q = o
                .lines()
                .find_map(|l| l.strip_prefix("x5desk: disconnect: asked: "));
            println!("  asked: {q:?}");
            assert!(
                q.is_some_and(|q| q.starts_with("An agent's recording runs on it (0:")
                    && q.ends_with("). Disconnecting stops that recording first, and pauses agents until Resume in \
                                    Activity.")),
                "{o}"
            );
            held(&t, &w, "view.camera", "cmd+3", || {
                press(&t, &w, &["disc-no"])
            });
            w.said("x5desk: disconnect: answered no", 10.0);
            std::thread::sleep(Duration::from_secs(1));
            assert_eq!(a.ok("capture_status", json!({}))["capturing"], true);
            assert_eq!(conn(&mut a), "on");
            press(&t, &w, &["disconnect", "disc-yes"]);
            let o = w.said("; disconnecting", 20.0);
            let r = (o.lines())
                .find_map(|l| l.strip_prefix("x5desk: disconnect: the agent's recording: "))
                .unwrap();
            assert!(
                r.starts_with("stopped the recording this host started: "),
                "{r}"
            );
            let at = |s: &str| o.find(s).unwrap_or_else(|| panic!("no {s:?}:\n{o}"));
            assert!(
                at("x5desk: disconnect: answered yes") < at("x5desk: disconnect: agents paused")
                    && at("x5desk: disconnect: agents paused")
                        < at("x5desk: disconnect: the agent's recording"),
                "paused first: {o}"
            );
            assert!(until(10.0, || conn(&mut a) == "off"), "disconnected");
            assert_eq!(a.ok("status", json!({}))["camera"]["recording"], false);
            let e = error(&a.call("camera_status", json!({})));
            assert!(e.contains("paused agents"), "agents paused: {e}");
            assert!(w.close().success(), "{}", w.out());
            a.kind("headless", 20.0);
            assert_eq!(a.ok("camera_connect", json!({}))["connection"], "on");
            assert_eq!(a.ok("capture_status", json!({}))["capturing"], false);
            let after = album_keys(&mut a);
            let new: Vec<_> = after.iter().filter(|k| !before.contains(k)).collect();
            assert_eq!(new.len(), 1, "the recording's clip on the card: {new:?}");
            assert!(a.close().success(), "{}", a.stderr());
        }
    }

    /// The menus' Disconnect (`menu=`; on macOS the bar's item, performed as a click performs it, the app activated
    /// first) on the Library while an agent records, the recording begun after the window left the Camera place (which
    /// so never read it): it asks all the same, by the hosting's word as the pass ends; Cancel leaves the recording
    /// running and the camera connected. Once the agent stopped it, Disconnect asks nothing and disconnects.
    fn disc_menu() {
        let t = Tmp::new("discmenu");
        let d = t.d.clone();
        let ep = t.sock("e1");
        let menu = t.t.join("menu");
        let more = format!(",camera=settings,menu={}{}", menu.display(), presses(&t));
        let mut w = t.window_with("discmenu", &ep, &d, &d, &more);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let mut a = t.mcp(&ep, &d, false);
        a.kind("window", 30.0);
        let conn = |a: &mut Kid| a.ok("status", json!({}))["camera"]["connection"].clone();
        assert!(
            until(30.0, || conn(&mut a) == "on"),
            "the window's own camera"
        );
        a.ok("capture_mode", json!({ "mode": "VIDEO_NORMAL" }));
        press(&t, &w, &["rail-library"]);
        w.said("x5desk: tab: library\n", 10.0);
        assert_eq!(
            a.ok("capture_record", json!({ "action": "start" }))["capturing"],
            true
        );
        item(&t, "camera.disconnect");
        w.said("x5desk: menu: ran camera.disconnect", 10.0);
        w.said("x5desk: disconnect: asked: ", 10.0);
        press(&t, &w, &["disc-no"]);
        w.said("x5desk: disconnect: answered no", 10.0);
        std::thread::sleep(Duration::from_secs(1));
        assert_eq!(a.ok("capture_status", json!({}))["capturing"], true);
        assert_eq!(conn(&mut a), "on");
        // the agent's own stop: the menus' Disconnect goes at once
        a.ok("capture_record", json!({ "action": "stop" }));
        item(&t, "camera.disconnect");
        assert!(
            until(10.0, || conn(&mut a) == "off"),
            "disconnected:\n{}",
            w.out()
        );
        let o = w.out();
        let n = (
            ran(&o, "camera.disconnect"),
            o.matches("x5desk: disconnect: asked: ").count(),
        );
        assert_eq!(n, (2, 1), "{o}");
        assert_eq!(o.matches("x5desk: tab: ").count(), 2, "the place kept: {o}");
        assert!(w.close().success(), "{}", w.out());
        assert!(a.close().success(), "{}", a.stderr());
    }

    /// The Disconnect question's yes stops the agent's recording before it disconnects (the camera's answer to the
    /// stop 3 s late here, `mslow=`): Disconnect pressed again meanwhile asks nothing more; one stop (the recording
    /// stopped, no failed second stop in the log), then the camera disconnected.
    fn disc_again() {
        let t = Tmp::new("discagain");
        let d = t.d.clone();
        let ep = t.sock("e1");
        let more = format!(",camera=settings,mslow=5/3000{}", presses(&t));
        let mut w = t.window_with("discagain", &ep, &d, &d, &more);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let mut a = t.mcp(&ep, &d, false);
        a.kind("window", 30.0);
        let conn = |a: &mut Kid| a.ok("status", json!({}))["camera"]["connection"].clone();
        assert!(
            until(30.0, || conn(&mut a) == "on"),
            "the window's own camera"
        );
        a.ok("capture_mode", json!({ "mode": "VIDEO_NORMAL" }));
        assert_eq!(
            a.ok("capture_record", json!({ "action": "start" }))["capturing"],
            true
        );
        press(&t, &w, &["disconnect", "disc-yes"]);
        w.said("x5desk: disconnect: agents paused", 10.0);
        press(&t, &w, &["disconnect"]);
        w.said(
            "x5desk: disconnect: pressed again: the agent's recording is being stopped",
            10.0,
        );
        let o = w.said("; disconnecting", 20.0);
        let r = (o.lines())
            .find_map(|l| l.strip_prefix("x5desk: disconnect: the agent's recording: "))
            .unwrap();
        assert!(
            r.starts_with("stopped the recording this host started: "),
            "{r}"
        );
        assert!(until(10.0, || conn(&mut a) == "off"), "disconnected");
        std::thread::sleep(Duration::from_secs(1));
        let o = w.out();
        assert_eq!(o.matches("x5desk: disconnect: asked: ").count(), 1, "{o}");
        assert_eq!(o.matches("; disconnecting").count(), 1, "{o}");
        assert!(!log(&d).contains("may still run"), "{}", log(&d));
        assert!(w.close().success(), "{}", w.out());
        assert!(a.close().success(), "{}", a.stderr());
    }

    /// A screenshot of the Disconnect question (stage 7b, `X5DESK_SHOT`): an agent's recording running, Disconnect
    /// pressed, taken once the question has shown for half a second (the hook's `shotgate=`); the screenshot's close
    /// asks nothing more (no quit question: the hook's closes go through).
    fn disc_shot() {
        let t = Tmp::new("discshot");
        let d = t.d.clone();
        let ep = t.sock("e1");
        let (png, gate) = (t.t.join("d.png"), t.t.join("gate"));
        let env = [("X5DESK_SHOT", png.as_os_str())];
        let more = format!(
            ",camera=settings,shotgate={}{}",
            gate.display(),
            presses(&t)
        );
        let mut w = t.window_env("discshot", Some(&ep), &d, &d, &more, &[], &env);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let mut a = t.mcp(&ep, &d, false);
        a.kind("window", 30.0);
        a.ok("capture_mode", json!({ "mode": "VIDEO_NORMAL" }));
        assert_eq!(
            a.ok("capture_record", json!({ "action": "start" }))["capturing"],
            true
        );
        // ready for its screenshot long since by then: only the gate holds it
        std::thread::sleep(Duration::from_secs(3));
        press(&t, &w, &["disconnect"]);
        w.said("x5desk: disconnect: asked: ", 10.0);
        std::thread::sleep(Duration::from_millis(600));
        std::fs::write(&gate, b"").unwrap();
        let x = w.wait(Duration::from_secs(60) + END);
        let o = w.out();
        assert!(x.success(), "{x:?}:\n{o}");
        assert!(!o.contains("x5desk: disconnect: answered"), "{o}");
        assert!(asked(&o).is_empty(), "no quit question: {o}");
        let at = |s: &str| o.find(s).unwrap_or_else(|| panic!("no {s:?}:\n{o}"));
        assert!(
            at("x5desk: disconnect: asked: ") < at("x5desk: screenshot "),
            "the question shows first: {o}"
        );
        shot(&o, &png, "discshot");
        a.kind("headless", 20.0);
        assert!(a.close().success(), "{}", a.stderr());
    }

    /// The Camera place's text while the window waits to take over (stage 7b): a headless host records, so it keeps
    /// the camera and the window waits; the not-connected Camera place says that host has the camera and what it
    /// finishes, its recording's time following that host's answers with no input, one drawn for each of the window's
    /// asks but the latest (the window repaints as its hosting's state changes); once the recording stopped the window
    /// takes over and connects, and the text is gone.
    fn wait_text() {
        let t = Tmp::new("waittext");
        let d = t.d.clone();
        let ep = t.sock("e1");
        let mut a = t.mcp(&ep, &d, false);
        a.kind("headless", 30.0);
        assert_eq!(a.ok("camera_connect", json!({}))["connection"], "on");
        a.ok("capture_mode", json!({ "mode": "VIDEO_NORMAL" }));
        assert_eq!(
            a.ok("capture_record", json!({ "action": "start" }))["capturing"],
            true
        );
        let mut w = t.window_with("waittext", &ep, &d, &d, ",camera=settings");
        let pre = "x5desk: camera: wait: An agent's x5desk mcp has the camera while it finishes its recording (0:";
        w.said(pre, 60.0);
        // each ask of the window's (the busy host says `endpoint <n> connected`, every 5 s) answered with the
        // recording's time then, drawn as the hosting's state changes with no input: a time drawn for each ask but
        // the latest, perhaps not answered yet (without the wake the window draws only on its own repaints, at 10 s
        // and 20 s of its run here, and falls behind)
        let asks = |d: &Path| {
            (log(d).lines())
                .filter(|l| l.contains(" endpoint ") && l.ends_with(" connected"))
                .count()
        };
        let times = |w: &Win| {
            let o = w.out();
            let v: std::collections::HashSet<String> = (o.lines())
                .filter_map(|l| l.strip_prefix(pre).map(String::from))
                .collect();
            v.len()
        };
        assert!(until(90.0, || asks(&d) >= 8), "{}", log(&d));
        let n = asks(&d);
        let k = times(&w);
        assert!(k + 1 >= n, "{k} times drawn for {n} asks:\n{}", w.out());
        a.ok("capture_record", json!({ "action": "stop" }));
        a.kind("window", 30.0);
        w.said("x5desk: camera: wait: none", 30.0);
        assert!(w.close().success(), "{}", w.out());
        a.kind("headless", 20.0);
        assert!(a.close().success(), "{}", a.stderr());
    }

    /// The Capture screen's "An agent is taking a photo" (stage 7b, R2): the window's simulated camera answers the
    /// shutter 2.5 s late (`mslow=`); while an agent's `capture_photo` waits for it the screen says so, and once the
    /// photo is taken no more.
    fn photo() {
        let t = Tmp::new("photo");
        let d = t.d.clone();
        let ep = t.sock("e1");
        let mut w = t.window_with("photo", &ep, &d, &d, ",capture,mslow=3/2500");
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let mut a = t.mcp(&ep, &d, false);
        a.kind("window", 30.0);
        a.ok("capture_mode", json!({ "mode": "PHOTO_SINGLE" }));
        assert!(!w.out().contains("x5desk: capture: agent:"), "{}", w.out());
        let p = json!({ "name": "capture_photo", "arguments": { "self_timer": false } });
        let id = a.request("tools/call", p);
        w.said("x5desk: capture: agent: An agent is taking a photo\n", 20.0);
        let r = a.answer(id, 30);
        assert_eq!(r["result"]["isError"], false, "{r}");
        assert!(data(&r)["file"].as_str().is_some(), "{r}");
        w.said("x5desk: capture: agent: none\n", 10.0);
        assert!(w.close().success(), "{}", w.out());
        assert!(a.close().success(), "{}", a.stderr());
    }

    /// The Camera place's chip on an agent's delete (stage 7b, R2): the window's simulated camera answers the delete
    /// 3 s late (`mslow=`); while the agent's `camera_delete` of an item of two files waits for it the header says "An
    /// agent is deleting 2 files", and once its outcome came no more.
    fn deleting() {
        let t = Tmp::new("deleting");
        let d = t.d.clone();
        std::fs::write(d.join("mcp"), "tiers = read,local,camera,delete\n").unwrap();
        let ep = t.sock("e1");
        let mut w = t.window_with("deleting", &ep, &d, &d, ",camera=settings,mslow=12/3000");
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let mut a = t.mcp(&ep, &d, false);
        a.kind("window", 30.0);
        let conn = |a: &mut Kid| a.ok("status", json!({}))["camera"]["connection"].clone();
        assert!(
            until(30.0, || conn(&mut a) == "on"),
            "the window's own camera"
        );
        assert!(
            !w.out().contains("x5desk: camera: deleting:"),
            "{}",
            w.out()
        );
        let k = key(&mut a, "IMG_20260116_175112_00_621.jpg");
        let p = json!({ "name": "camera_delete", "arguments": { "keys": [k] } });
        let id = a.request("tools/call", p);
        w.said(
            "x5desk: camera: deleting: An agent is deleting 2 files\n",
            20.0,
        );
        let r = a.answer(id, 60);
        assert_eq!(r["result"]["isError"], false, "{r}");
        assert_eq!(data(&r)["note"], "deleted 2 of 2 files", "{r}");
        w.said("x5desk: camera: deleting: none\n", 10.0);
        assert!(w.close().success(), "{}", w.out());
        assert!(a.close().success(), "{}", a.stderr());
    }

    /// The Library's note on a card an agent opened (stage 7b), as the window's host says (its `card_open`), never for
    /// a card the camera worker shows by itself: first a window without an endpoint (no hosting) and without a camera
    /// (no `msim=`, no `realcam`: no USB bus) with a card mounted at the start (`mount=`), which the album shows with
    /// no note; then the hosting window with the simulated camera's fake card mounted: no note while the camera worker
    /// shows the card by itself, nor once the camera connected; the agent's `card_open` of it: the note, with Back to
    /// the camera; pressed, the album shows the camera's files again and the note is gone.
    fn card_note() {
        {
            let t = Tmp::new("cardmount");
            let card = t.t.join("card");
            let cam = card.join("DCIM/Camera01");
            std::fs::create_dir_all(&cam).unwrap();
            // a recording: the album opens no empty card by itself (`cam::disk`'s `auto_show`)
            std::fs::write(cam.join("VID_20260116_152935_00_603.insv"), b"x").unwrap();
            let close = t.t.join("close");
            let test = format!(
                "lib=album,mount={},close={}",
                card.display(),
                close.display()
            );
            let log = t.t.join("cardmount.log");
            let f = std::fs::File::create(&log).unwrap();
            let mut c = t.cmd(Path::new(""), &test);
            c.env_remove("X5DESK_MCP_ENDPOINT")
                .stdin(Stdio::null())
                .stdout(f.try_clone().unwrap())
                .stderr(f);
            let c = c.spawn().unwrap();
            println!("  window cardmount: pid {}", c.id());
            let mut w = Win { c, log, close };
            w.said("x5desk: album of 1 items listed", 60.0);
            std::thread::sleep(Duration::from_secs(2));
            assert!(!w.out().contains("x5desk: library: note:"), "{}", w.out());
            assert!(w.close().success(), "{}", w.out());
        }
        let t = Tmp::new("cardnote");
        let d = t.d.clone();
        let ep = t.sock("e1");
        let more = format!(
            ",lib=album,mount={}{}",
            d.join("card").display(),
            presses(&t)
        );
        let mut w = t.window_with("cardnote", &ep, &d, &d, &more);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let mut a = t.mcp(&ep, &d, false);
        a.kind("window", 30.0);
        let mut cards = json!([]);
        assert!(
            until(20.0, || {
                cards = a.ok("card_list", json!({}))["cards"].clone();
                cards.as_array().is_some_and(|c| !c.is_empty())
            }),
            "the mounted card: {cards}"
        );
        let conn = |a: &mut Kid| a.ok("status", json!({}))["camera"]["connection"].clone();
        assert!(until(30.0, || conn(&mut a) == "on"), "the window's camera");
        let l = a.ok("card_list", json!({}));
        println!(
            "  the album shows {} before the agent's card_open",
            l["album_source"]
        );
        std::thread::sleep(Duration::from_secs(1));
        assert!(
            !w.out().contains("x5desk: library: note:"),
            "no note before the agent's card_open:\n{}",
            w.out()
        );
        let root = cards[0]["root"].clone();
        a.ok("card_open", json!({ "path": root }));
        let o = w.said("x5desk: library: note: An agent opened card ", 20.0);
        let n = (o.lines())
            .find_map(|l| l.strip_prefix("x5desk: library: note: "))
            .unwrap();
        println!("  note: {n}");
        assert!(n.ends_with(" · Back to the camera"), "{n}");
        press(&t, &w, &["back"]);
        w.said("x5desk: library: note: none", 10.0);
        assert!(
            until(10.0, || a.ok("card_list", json!({}))["album_source"]
                == "camera"),
            "the camera's album"
        );
        assert!(w.close().success(), "{}", w.out());
        assert!(a.close().success(), "{}", a.stderr());
    }

    /// The Disconnect question withdrawn once its premise is gone (stage 7b): asked while an agent's recording runs on
    /// the window's camera, the agent's own stop ends that recording meanwhile; the question goes and the Disconnect
    /// asked for goes as without one, agents not paused.
    fn disc_end() {
        let t = Tmp::new("discend");
        let d = t.d.clone();
        let ep = t.sock("e1");
        let more = format!(",camera=settings{}", presses(&t));
        let mut w = t.window_with("discend", &ep, &d, &d, &more);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let mut a = t.mcp(&ep, &d, false);
        a.kind("window", 30.0);
        let conn = |a: &mut Kid| a.ok("status", json!({}))["camera"]["connection"].clone();
        assert!(
            until(30.0, || conn(&mut a) == "on"),
            "the window's own camera"
        );
        a.ok("capture_mode", json!({ "mode": "VIDEO_NORMAL" }));
        assert_eq!(
            a.ok("capture_record", json!({ "action": "start" }))["capturing"],
            true
        );
        press(&t, &w, &["disconnect"]);
        w.said("x5desk: disconnect: asked: ", 10.0);
        // the camera disconnected at once: the stop's answer waits out its look for the clip in the album (10 s)
        let t0 = Instant::now();
        let r = a.ok("capture_record", json!({ "action": "stop" }));
        println!("  the agent's stop answered after {}: {r}", secs(t0));
        w.said(
            "x5desk: disconnect: withdrawn: the agent's recording ended; disconnecting\n",
            10.0,
        );
        assert!(until(10.0, || conn(&mut a) == "off"), "disconnected");
        a.ok("camera_status", json!({}));
        let o = w.out();
        assert!(
            !o.contains("x5desk: disconnect: answered") && !o.contains("agents paused"),
            "{o}"
        );
        assert!(w.close().success(), "{}", w.out());
        assert!(a.close().success(), "{}", a.stderr());
    }

    /// The player tier on for the window started next (its tiers file, `<agents>/mcp`).
    fn player_tier(t: &Tmp) {
        std::fs::write(t.d.join("mcp"), "tiers = read,local,camera,player\n").unwrap();
    }

    /// An `x5desk mcp --sim` with the player tier in its own tiers too (a headless host's): the player tools' client.
    fn player_kid(t: &Tmp, ep: &Path) -> Kid {
        let mut c = t.cmd(ep, &format!("mcp-sim-dir={}", t.d.display()));
        c.env("X5DESK_MCP_TIERS", "read,local,camera,player")
            .args(["mcp", "--sim"]);
        let mut k = Kid::spawn(c);
        k.init();
        k
    }

    /// `view_frame`'s answer and the JPEG it saved, decoded: RGBA8, its size.
    fn frame(a: &mut Kid) -> (Value, Vec<u8>, [usize; 2]) {
        let r = a.call_in("view_frame", json!({}), 90);
        assert_eq!(r["result"]["isError"], false, "{r}");
        let v = data(&r);
        assert_eq!(r["result"]["content"][1]["type"], "image", "{v}");
        let jpg = std::fs::read(v["path"].as_str().unwrap()).unwrap();
        let mut px = vec![];
        let (w, h) = (media::mjpeg::Mjpeg::default().rgba(&jpg, &mut px))
            .unwrap_or_else(|e| panic!("not a JPEG: {e}: {v}"));
        assert_eq!(
            [v["width"].as_u64(), v["height"].as_u64()],
            [Some(w as u64), Some(h as u64)]
        );
        (v, px, [w, h])
    }

    /// synth300 with its patterns (`export::synth::Look::Pattern`), in the agent folder: lines a view turns (synth's
    /// grey lens pictures come out one grey all round once the stitch's colour fit evened them: every view the same).
    fn patterned(d: &Path) -> PathBuf {
        let p = d.join("agent").join("pattern300.insv");
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        export::synth::insv_as(&p, 300, 256, export::synth::Look::Pattern).unwrap();
        p
    }

    /// A picture's mean colour level (RGBA8: its RGB).
    fn grey(a: &[u8]) -> f64 {
        let n = (a.chunks(4))
            .map(|x| x[..3].iter().map(|&c| c as u64).sum::<u64>())
            .sum::<u64>();
        n as f64 / (a.len() / 4 * 3) as f64
    }

    /// Picture `a` (RGBA8, `w` wide) with its columns shifted `by` to the right, round.
    fn roll(a: &[u8], w: usize, by: usize) -> Vec<u8> {
        let mut b = vec![0; a.len()];
        for (r, s) in a.chunks(w * 4).zip(b.chunks_mut(w * 4)) {
            for x in 0..w {
                let y = (x + by) % w;
                s[y * 4..y * 4 + 4].copy_from_slice(&r[x * 4..x * 4 + 4]);
            }
        }
        b
    }

    /// How far apart two pictures of a size are: the mean of their colours' differences.
    fn apart(a: &[u8], b: &[u8]) -> f64 {
        assert_eq!(a.len(), b.len());
        let n = (a.chunks(4).zip(b.chunks(4)))
            .map(|(x, y)| (0..3).map(|i| x[i].abs_diff(y[i]) as u64).sum::<u64>())
            .sum::<u64>();
        n as f64 / (a.len() / 4 * 3) as f64
    }

    /// The player tools through the window (stage 8b), its tiers with `player`, the window on Settings: an agent's
    /// `open_file` of a patterned synth300 ([`patterned`]) opens it in the Viewer with the window's place unchanged (no
    /// `tab:` line; no raise: `playermin`) and answers its recording (300 frames at 29.97 fps, 10.01 s, its lens
    /// pictures' size, opened by an agent); shown (the rail's Library pressed), the Viewer says "Opened by an agent";
    /// `seek` then `view_frame`: a JPEG of the picture as drawn, another at a time of another GOP (other greys) and one
    /// with `set_view` turned (up and round) each differ; the sphere 2:1, and turned a quarter round by another
    /// `set_view` its picture shifted a quarter of its width (an equirect, not a flat view stretched); `play` and
    /// `pause` play and stop it (its time on); the user's own open of synth72 (the hook's `uopen=`) replaces it, the
    /// label gone (`library: agent: none`), `status` shows that file, not an agent's; at the end the recents hold the
    /// user's open only. Closed, a headless host answers the player tools "needs x5desk's window".
    fn player() {
        let t = Tmp::new("player");
        let d = t.d.clone();
        let (src, other) = (patterned(&d), short(&d));
        let ep = t.sock("e1");
        let uopen = t.t.join("uopen");
        let more = format!(
            ",settings,stab=off,uopen={}{}",
            uopen.display(),
            presses(&t)
        );
        player_tier(&t);
        let mut w = t.window_with("player", &ep, &d, &d, &more);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let mut a = player_kid(&t, &ep);
        a.kind("window", 30.0);
        w.said("x5desk: tab: settings", 30.0);
        let st = a.ok("status", json!({}));
        assert_eq!(st["player"]["available"], true, "{st}");
        assert_eq!(st["player"]["shows"], Value::Null, "{st}");
        let t0 = Instant::now();
        let o = a.ok_in("open_file", json!({ "path": src }), 60);
        println!("  open_file answered in {}: {o}", secs(t0));
        let canon = |p: &Path| std::fs::canonicalize(p).unwrap().display().to_string();
        assert_eq!(o["path"], canon(&src), "{o}");
        assert_eq!(
            (&o["frames"], &o["opened_by_agent"], &o["kind"]),
            (&json!(300), &json!(true), &json!("video"))
        );
        // no size in synth's trailer: its lens pictures'
        assert_eq!(
            (&o["width"], &o["height"]),
            (&json!(512), &json!(256)),
            "{o}"
        );
        assert_eq!(o["playing"], false, "{o}");
        // synth's rate, 29.97 fps
        let per = 1001.0 / 30000.0;
        let (len, fps) = (
            o["duration_s"].as_f64().unwrap(),
            o["fps"].as_f64().unwrap(),
        );
        assert!(
            (len - 300.0 * per).abs() < 0.002 && (fps - 1.0 / per).abs() < 0.002,
            "{o}"
        );
        // the window's place kept (the label is said only while the Library shows: below)
        std::thread::sleep(Duration::from_secs(1));
        let out = w.out();
        assert!(!out.contains("x5desk: tab: library"), "{out}");
        // shown: the Viewer's label
        press(&t, &w, &["rail-library"]);
        w.said("x5desk: tab: library", 10.0);
        w.said("x5desk: library: agent: Opened by an agent", 20.0);
        // seek, then its picture; another GOP's; turned round
        let at = |a: &mut Kid, s: f64| {
            let v = a.ok("seek", json!({ "time_s": s }));
            assert!((v["time_s"].as_f64().unwrap() - s).abs() < 0.05, "{v}");
            frame(a)
        };
        let t1 = Instant::now();
        let (v1, p1, n1) = at(&mut a, 0.5);
        println!("  the first view_frame in {}: {v1}", secs(t1));
        assert_eq!(v1["recording"], canon(&src), "{v1}");
        assert_eq!(v1["raft"], true, "the paused frame's RAFT stitch: {v1}");
        let (v2, p2, n2) = at(&mut a, 5.5);
        assert_eq!(n1, n2);
        assert!(v2["frame"].as_u64() > v1["frame"].as_u64(), "{v1} {v2}");
        let d1 = apart(&p1, &p2);
        println!("  {n1:?}: 0.5 s and 5.5 s {d1:.1} apart");
        assert!(d1 > 10.0, "another time, another picture: {d1}");
        let sv = a.ok("set_view", json!({ "yaw_deg": 90, "pitch_deg": 60 }));
        let turned = (&sv["view"]["yaw_deg"], &sv["view"]["pitch_deg"]);
        assert_eq!(turned, (&json!(90.0), &json!(60.0)), "{sv}");
        let (v3, p3, _) = frame(&mut a);
        assert_eq!(v3["view"], sv["view"], "{v3}");
        let d2 = apart(&p2, &p3);
        println!("  turned: {d2:.1} apart");
        assert!(d2 > 10.0, "another view, another picture: {d2}");
        // the sphere, level; turned a quarter round: the same picture shifted a quarter of its width
        let sv = a.ok(
            "set_view",
            json!({ "view": "equirect", "yaw_deg": 0, "pitch_deg": 0 }),
        );
        assert_eq!(sv["view"]["view"], "equirect", "{sv}");
        let (_, p4, n4) = frame(&mut a);
        assert_eq!(n4, [1568, 784], "the sphere 2:1");
        let sv = a.ok("set_view", json!({ "yaw_deg": 90 }));
        assert_eq!(sv["view"]["yaw_deg"], 90.0, "{sv}");
        let (_, p5, _) = frame(&mut a);
        let d3 = apart(&p4, &p5);
        let shifted = [392, 1568 - 392].map(|by| apart(&roll(&p4, n4[0], by), &p5));
        println!("  the sphere turned: {d3:.1} apart, shifted {shifted:.1?}");
        assert!(d3 > 10.0, "another view, another picture: {d3}");
        let d4 = shifted[0].min(shifted[1]);
        assert!(d4 < 4.0, "an equirect turned: shifted: {shifted:?}");
        // play, pause: its time goes on in between
        let p = a.ok("play", json!({}));
        assert_eq!(p["playing"], true, "{p}");
        let time = |a: &mut Kid| a.ok("status", json!({}))["player"]["shows"]["time_s"].as_f64();
        assert!(until(20.0, || time(&mut a) > Some(5.6)), "played on");
        let p = a.ok("pause", json!({}));
        assert_eq!(p["playing"], false, "{p}");
        assert!(p["time_s"].as_f64().unwrap() > 5.6, "played: {p}");
        // the user's own open: the label gone
        let tmp = t.t.join("uopen.tmp");
        std::fs::write(&tmp, other.display().to_string()).unwrap();
        std::fs::rename(&tmp, &uopen).unwrap();
        w.said("x5desk: library: agent: none", 30.0);
        let st = a.ok("status", json!({}));
        let sh = &st["player"]["shows"];
        assert_eq!(
            (&sh["path"], &sh["opened_by_agent"]),
            (&json!(canon(&other)), &json!(false)),
            "{st}"
        );
        assert!(w.close().success(), "{}", w.out());
        let o = w.out();
        let rec = (o.lines()).find_map(|l| l.strip_prefix("x5desk: library: recent "));
        assert_eq!(rec, Some(format!("[{:?}]", canon(&other)).as_str()), "{o}");
        // a headless host: the player tools need the window
        a.kind("headless", 20.0);
        let e = error(&a.call("open_file", json!({ "path": src })));
        assert!(e.contains("needs x5desk's window"), "{e}");
        let e = error(&a.call("view_frame", json!({})));
        assert!(e.contains("needs x5desk's window"), "{e}");
        assert!(a.close().success(), "{}", a.stderr());
    }

    /// The player tools while the window is minimised (`min=`, before any): `open_file` goes through its pass and
    /// opens synth300 patterned ([`patterned`]) without showing the window again (no raise), `view_frame` settles and
    /// draws it off the screen (16:9: the Viewer never drew; its picture, not black), and again once `set_view` turned
    /// it (another picture: the draw follows the player while hidden), `play` is refused (it would only play sound),
    /// `status` says it is not shown.
    fn player_min() {
        let t = Tmp::new("playermin");
        let d = t.d.clone();
        let src = patterned(&d);
        let ep = t.sock("e1");
        player_tier(&t);
        let mut w = t.window_with("playermin", &ep, &d, &d, ",stab=off,min=2");
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let mut a = player_kid(&t, &ep);
        a.kind("window", 30.0);
        w.said("x5desk: window: hidden after ", 30.0);
        let s = a.kind("window", 5.0);
        assert_eq!(s["host"]["window"]["shown"], false, "{s}");
        let t0 = Instant::now();
        let o = a.ok_in("open_file", json!({ "path": src }), 60);
        println!("  open_file while minimised answered in {}", secs(t0));
        assert_eq!(
            (&o["frames"], &o["opened_by_agent"]),
            (&json!(300), &json!(true)),
            "{o}"
        );
        a.ok("seek", json!({ "time_s": 2 }));
        let (v, p1, n) = frame(&mut a);
        println!("  view_frame while minimised: {v}");
        assert_eq!(n, [1568, 882], "16:9");
        assert!(grey(&p1) > 16.0, "black: {}", grey(&p1));
        a.ok("set_view", json!({ "yaw_deg": 90, "pitch_deg": 60 }));
        let (_, p2, _) = frame(&mut a);
        let d1 = apart(&p1, &p2);
        println!("  turned while minimised: {d1:.1} apart");
        assert!(d1 > 10.0, "another view, another picture: {d1}");
        let e = error(&a.call("play", json!({})));
        assert!(e.starts_with("x5desk's window is not on screen"), "{e}");
        assert_eq!(a.ok("status", json!({}))["player"]["window_shown"], false);
        let o = w.out();
        assert!(
            !o.contains("x5desk: window: shown again"),
            "not raised: {o}"
        );
        assert!(w.close().success(), "{}", w.out());
        assert!(a.close().success(), "{}", a.stderr());
    }

    /// The player tools with the window on the Library's browser: an agent's `open_file` keeps the place (its first
    /// `tab:` line the only one) and shows the file in the Viewer in place of the browser, which says "Opened by an
    /// agent"; the user's own open of that same file (`uopen=`) makes it theirs (the label gone, `status` not an
    /// agent's, the recents get it); then the user's photo (the JPEG `view_frame` saved): no recording for agents
    /// (`status` shows none; `seek`, `set_view` and `view_frame` say so). At the end the recents hold the photo, then
    /// the recording.
    fn player_lib() {
        let t = Tmp::new("playerlib");
        let d = t.d.clone();
        let src = synth(&d);
        let ep = t.sock("e1");
        let uopen = t.t.join("uopen");
        let more = format!(",stab=off,uopen={}", uopen.display());
        player_tier(&t);
        let mut w = t.window_with("playerlib", &ep, &d, &d, &more);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let mut a = player_kid(&t, &ep);
        a.kind("window", 30.0);
        w.said("x5desk: tab: library", 30.0);
        let o = a.ok_in("open_file", json!({ "path": src }), 60);
        assert_eq!(o["opened_by_agent"], true, "{o}");
        w.said("x5desk: library: agent: Opened by an agent", 20.0);
        let (v, _, _) = frame(&mut a);
        let tabs = |w: &Win| w.out().matches("x5desk: tab:").count();
        assert_eq!(tabs(&w), 1, "the place kept: {}", w.out());
        // the user's own open of that file: theirs now
        let user = |p: &Path| {
            let tmp = t.t.join("uopen.tmp");
            std::fs::write(&tmp, p.display().to_string()).unwrap();
            std::fs::rename(&tmp, &uopen).unwrap();
        };
        user(&src);
        w.said("x5desk: library: agent: none", 30.0);
        let canon = |p: &Path| std::fs::canonicalize(p).unwrap().display().to_string();
        let st = a.ok("status", json!({}));
        let sh = &st["player"]["shows"];
        assert_eq!(
            (&sh["path"], &sh["opened_by_agent"]),
            (&json!(canon(&src)), &json!(false)),
            "{st}"
        );
        // the user's photo: no recording for agents
        let jpg = PathBuf::from(v["path"].as_str().unwrap());
        user(&jpg);
        let mut st = json!(null);
        let none = until(30.0, || {
            st = a.ok("status", json!({}));
            st["player"]["shows"].is_null()
        });
        assert!(none, "the photo: {st}");
        let nothing = "x5desk's Viewer shows no X5 recording: open_file opens one";
        assert_eq!(error(&a.call("seek", json!({ "time_s": 1 }))), nothing);
        assert_eq!(
            error(&a.call("set_view", json!({ "yaw_deg": 10 }))),
            nothing
        );
        assert_eq!(error(&a.call("view_frame", json!({}))), nothing);
        assert_eq!(tabs(&w), 1, "the place kept: {}", w.out());
        assert!(w.close().success(), "{}", w.out());
        let o = w.out();
        let rec = (o.lines()).find_map(|l| l.strip_prefix("x5desk: library: recent "));
        let want = format!("[{:?}, {:?}]", canon(&jpg), canon(&src));
        assert_eq!(rec, Some(want.as_str()), "{o}");
        assert!(a.close().success(), "{}", a.stderr());
    }

    /// A live output streams the Viewer (the hook's `rtmp=` to a port nothing listens on: from Go live on, before the
    /// user's file shows, and while its publisher keeps trying): `open_file` and `seek` are refused saying so,
    /// `view_frame` draws the file shown.
    fn player_out() {
        let t = Tmp::new("playerout");
        let d = t.d.clone();
        let (src, other) = (synth(&d), short(&d));
        let ep = t.sock("e1");
        let port = (std::net::TcpListener::bind("127.0.0.1:0").unwrap())
            .local_addr()
            .unwrap()
            .port();
        let more = format!(",stab=off,rtmp=rtmp://127.0.0.1:{port}/live/k");
        player_tier(&t);
        let mut w = t.window_at("playerout", Some(&ep), &d, &d, &more, &[&src]);
        assert!(until(60.0, || ep.exists()), "no socket:\n{}", w.out());
        let mut a = player_kid(&t, &ep);
        a.kind("window", 30.0);
        // streaming from Go live on (the hook's, at the start), before the user's file shows
        let mut st = a.ok("status", json!({}));
        assert_eq!(st["player"]["streaming"], "RTMP", "{st}");
        let on = until(60.0, || {
            st = a.ok("status", json!({}));
            st["player"]["streaming"] == "RTMP" && !st["player"]["shows"].is_null()
        });
        assert!(on, "the stream and the user's file: {st}");
        assert_eq!(st["player"]["shows"]["opened_by_agent"], false, "{st}");
        let e = error(&a.call("open_file", json!({ "path": other })));
        assert_eq!(
            e,
            "x5desk's window is streaming this player; stop the output first (RTMP)"
        );
        let e = error(&a.call("seek", json!({ "time_s": 1 })));
        assert!(
            e.starts_with("x5desk's window is streaming this player"),
            "{e}"
        );
        let (v, _, _) = frame(&mut a);
        let canon = std::fs::canonicalize(&src).unwrap();
        assert_eq!(v["recording"], canon.display().to_string(), "{v}");
        let st = a.ok("status", json!({}));
        assert_eq!(
            st["player"]["shows"]["path"],
            canon.display().to_string(),
            "still the user's: {st}"
        );
        assert!(w.close().success(), "{}", w.out());
        assert!(a.close().success(), "{}", a.stderr());
    }

    /// Apple events to a process the test started (macOS).
    #[cfg(target_os = "macos")]
    mod ae {
        use objc2::{ClassType, msg_send, rc::Retained, runtime::AnyObject};
        use objc2_foundation::NSAppleEventDescriptor;
        use std::ffi::c_void;

        #[repr(C)]
        struct AEDesc {
            t: u32,
            h: *mut c_void,
        }

        #[link(name = "CoreServices", kind = "framework")]
        unsafe extern "C" {
            fn AECreateDesc(t: u32, data: *const c_void, size: isize, out: *mut AEDesc) -> i16;
            fn AEDisposeDesc(d: *mut AEDesc) -> i16;
            fn AEDeterminePermissionToAutomateTarget(
                t: *const AEDesc,
                c: u32,
                id: u32,
                ask: u8,
            ) -> i32;
        }

        const fn code(c: &[u8; 4]) -> u32 {
            u32::from_be_bytes(*c)
        }

        /// A kAEQuitApplication to process `pid`, its kAEQuitReason `why`, sent without waiting for a reply: Err when
        /// sending it would need the user's consent (asked whether, never asking) or it could not be sent.
        pub fn quit(pid: u32, why: Option<&[u8; 4]>) -> Result<(), String> {
            let p = pid as i32;
            let mut t = AEDesc {
                t: 0,
                h: std::ptr::null_mut(),
            };
            // SAFETY: a typeKernelProcessID descriptor of the pid's 4 bytes, disposed of once
            let ok = unsafe {
                let e = AECreateDesc(code(b"kpid"), (&p as *const i32).cast(), 4, &mut t);
                if e != 0 {
                    return Err(format!("AECreateDesc: {e}"));
                }
                let r = AEDeterminePermissionToAutomateTarget(&t, code(b"aevt"), code(b"quit"), 0);
                AEDisposeDesc(&mut t);
                r
            };
            if ok != 0 {
                return Err(format!(
                    "sending a quit to the window would need the user's consent or is refused (OSStatus {ok})"
                ));
            }
            // SAFETY: the class methods and setter with their argument types (pid_t; AEEventClass, AEEventID, the
            // target, AEReturnID, AETransactionID; a descriptor and an AEKeyword); the send with its options
            // (kAENoReply), a timeout in seconds and no error out-parameter
            unsafe {
                let to: Retained<NSAppleEventDescriptor> =
                    msg_send![NSAppleEventDescriptor::class(), descriptorWithProcessIdentifier: p];
                let e: Retained<NSAppleEventDescriptor> = msg_send![
                    NSAppleEventDescriptor::class(),
                    appleEventWithEventClass: code(b"aevt"), eventID: code(b"quit"),
                    targetDescriptor: &*to, returnID: -1i16, transactionID: 0i32
                ];
                if let Some(w) = why {
                    let r = NSAppleEventDescriptor::descriptorWithTypeCode(code(w));
                    let _: () = msg_send![&e, setParamDescriptor: &*r, forKeyword: code(b"why?")];
                }
                let none: *mut *mut AnyObject = std::ptr::null_mut();
                let r: Option<Retained<NSAppleEventDescriptor>> =
                    msg_send![&e, sendEventWithOptions: 1usize, timeout: 10.0f64, error: none];
                r.map(drop)
                    .ok_or_else(|| "the quit event was not sent".into())
            }
        }
    }
}
