//! x5desk: desktop app for the Insta360 X5. One eframe window on the shared Vulkan device (`video::Gpu`), in the
//! Darkroom look (`theme.rs`); a rail of places switches screens.
//! `x5desk [file]` opens a file; on macOS so do Finder, the Dock and `open` (`finder.rs`), in the Library whatever
//! place shows ([`route`]). `x5desk mcp …` is the MCP server instead (crate `mcp`), with no window; its GPU tools run
//! on this app's engine (`export::agent`; `X5DESK_TEST=mcp-noattach` keeps burn off its device). One GPU setup for
//! both (`gpu.rs`), on the adapter `--gpu <index or part of the name>` names anywhere in either's arguments
//! (`video::PICK`), the window else on the one picked in Settings (`settings::pick`: its index, when it is here;
//! `video::PREFER`: Automatic when it doesn't come up); `--gpu list` prints the adapters and exits. Without either, an
//! adapter whose device doesn't open or that fails the GPU check in a child (the window's at every start,
//! `export::agent::Check`) is passed over for the next (`video::Gpu::first`). The window remembers an adapter whose
//! device it lost beside the settings file (`gpu::Lost`): a start without `--gpu` that would take it comes up on
//! another adapter and asks (`settings::Settings::alert`); a GPU check that failed is said there too.
//! `x5desk --x6-status [--watch]` reads an Insta360 X6's status over USB and prints it as JSON lines, before any
//! window, GPU or test hook (`x6_status.rs`).
//!
//! Test hooks: `X5DESK_SHOT=<file.png>` (with `X5DESK_SHOT_AFTER=<s>`, default 1) saves a screenshot once that time has
//! passed and the player has nothing pending, then exits. `X5DESK_TEST=<tokens>` (comma separated) sets up the first
//! file opened: `play`, `loop`, `vol=<0..1>` (default 0.1 under the hook), `view=perspective|panini|equirect|planet`
//! (in the Viewer Linear with Dewarp, Wide with Dewarp, the whole sphere, Tiny Planet), `lens=planet|wide|linear|narrow`
//! (the Viewer's lens preset), `dewarp=on|off` (default on), `marks=<s>[/<s>…]` (highlight marks shown instead of the
//! file's, in the player and on the editor's timeline; auto edit reads the file's), `seek=<frame>`, `proxy`,
//! `stats=<s>` (play, print pacing statistics after s seconds, exit), `novsync` (present
//! without waiting for vblank, repaint on a 60 Hz timer: for a compositor that sends no frame callbacks, e.g. with the
//! display off), `full` (no automatic switch to the proxy), `stab=off|free|horizon|direction` (default horizon),
//! `smooth=<s>` (the stabilisation's σ, default 0.5), `camera[=album|downloads|settings|wireless]` (connect:
//! `replay=`'s camera, else with `realcam` the X5 the USB bus shows; `camera` and `camera=album` start on the Library's
//! Album source, `downloads` on Activity showing Downloads, `settings` on the Camera place with the camera's details in
//! its panel, `wireless` with Bluetooth and Wi-Fi there; with `X5DESK_SHOT` the shot waits for the album's thumbnails),
//! `realcam` (a real camera may be reached: without it a hook run follows no USB bus, reads no mount table, connects
//! nothing over USB or Wi-Fi, opens no Bluetooth adapter and no UVC device, and says on stderr what the tokens asked
//! for that it left out; `replay=`, `ble=`, `webcam=<file>` and `mount=` stand in as before), `dl=<camera URI>`
//! (queue a download, repeatable),
//! `live` (start on the Stream place), `end` (show the Stream place's columns scrolled to their ends), `rtmp=<url>`
//! (stream there once the file shows a picture; the key is the URL's last segment), `res=1080|1440|360`, `fps=<n>`,
//! `kbps=<n>`, `obs` (serve the OBS source; on macOS under `io.github.anlumo.x5desk.test.hook.<pid>` unless
//! `obsaddr=`), `syphon` (macOS: the Syphon servers), `obsaddr=<socket path|service name>` (where the OBS source is
//! served: a plugin under test connects there), `syname=<suffix>` (macOS: the Syphon servers' names and their lock end
//! in it, so runs side by side don't meet), `lcycle=<s>/<s>[/<s>]` (Stop, Go live again, then the OBS and Syphon cards
//! switched off, these many seconds after the start), `pwcam` (publish the PipeWire camera); these
//! outputs are switched on and live (Go live pressed) unless `notlive` (they wait for Go live), `lstats` (the Stream
//! place's statistics shown),
//! `lfollow=arm|first|lost|wait` (following on the live preview or Webcam Mode: Pick someone once it shows; then the
//! most confident person found followed; `lost`: until they are lost; `wait`: then a subject tracking run on
//! `$X5_SAMPLES/v627.insv` holding the models; the shot waits for the people boxed, 1.5 s followed, lost, waiting),
//! `lbg=clear|blur[/<%>]` (the background behind the followed person on OBS's view source: none, or the picture
//! blurred, that radius in % of the frame's height; `lfollow=first` then waits for a frame sent with it),
//! `grab=<file.png>` (once the player is idle, e.g. a
//! paused frame's RAFT stitch done, and `lfollow`'s state reached: save the live outputs' `view` and `360` pictures
//! as `<file>-view.png`, `<file>-360.png`, the view as OBS's view source gets it, its background and alpha included),
//! `min=<s>` (minimise the window after s seconds: the compositor stops drawing it, the live outputs
//! run on), `max` (maximise the window: a tiling compositor gives it some size of its own otherwise, and may tile it
//! again later; asked again whenever it is not, 3 s in all, and the screenshot is taken while it is maximised, or at
//! the size it got once the asks are spent). Under the hook the Stream place neither reads nor writes the user's live
//! settings, and the live output thread prints its state every 5 s. Capture: `capture` (start on the Camera place
//! with the live preview running; with no camera to come the shot waits for none), `cmode=<mode>` (once the camera's
//! `/CONF` is read, switch to this mode of it, e.g. `PHOTO_SINGLE`, as a click on its card would; the shot waits for
//! it), `crec` (then press the shutter of its recording or timelapse; the shot waits for the capture), `cmore` (More
//! settings open),
//! `replay=<rec.h264>` (a simulated camera streaming that `x5 live` recording in real time instead of the X5, with
//! the calibration of `$X5_SAMPLES/v635.insv` and `/CONF` from `conf=<file>` or `$X5_CONF`, and an album of a fake
//! card (`replay::album`: recordings, a photo, an AEB shot) whose thumbnails are `$X5_SAMPLES`' clips'; `battery=<%>`:
//! the level it reports; `chold`: it never answers, so the Camera place shows the connection waiting, then failing, and
//! the screenshot waits for neither; `cdrop=<s>[/<off>]`: it stalls s seconds after its session began, each packet to
//! it failing after 5 s as a USB OUT transfer it does not take, leaves the bus off seconds later (default 6) and is back
//! as a disk 3 s after that; `drate=<MB/s>`: its download rate per connection, default 50; `dgap=<s>/<ms>`: every s
//! seconds its file server sends nothing for ms milliseconds), `snaps=<dir>` (a screenshot
//! a second into dir), `dlrows` (the download rows as Activity shows them, every 500 ms on stderr),
//! `webcam[=1920|<file.mjpg>]`
//! (the Webcam Mode instead, 2880 × 1440, 1920 × 1080 or a capture replayed), `cstats=<s>` (print the preview's
//! statistics after s seconds of pictures, exit), `view=`, `lens=`, `dewarp=` / `yaw=<deg>` (its view, as the Viewer's;
//! default Linear with Dewarp), `level=off`, `pace=off` (the viewer shows the newest
//! picture instead of going at the camera's pace; the live outputs keep it), `src=preview|webcam`
//! (the Stream place's source). Export:
//! `export=<preset>[:<look>][:faces][:plates][:noraft][:qp=<n>][:mbps=<n>][:bg=off|color|image|blur][:bgc=<rrggbb>]
//! [:bgr=<%>][:bgi=<file>][:name=<text>]`
//! (repeatable; queue an export of the first file once it shows, from the player's view and stabilisation; presets by
//! key, e.g. `pano57`,
//! `flat1080`; looks by their first word: vivid, warm, cool, film, black, teal; `bg=` the background behind the
//! subject a flat export follows (`box=`), `bgc=` its colour, `bgr=` the blur radius in % of the frame's height, `bgi=`
//! its still, a path without a colon; `name=`, last, its Save as name),
//! `frame=360|flat` (a frame grab of the frame shown, repeatable), `exportfile=<file>` (those queued only once that
//! file exists, looked for every 100 ms; said on stderr once they wait for it alone, and once they are queued:
//! `x5desk: exportfile: queued, <n> running or waiting`), `dest=<dir>` (where they go),
//! `aim=<yaw>/<pitch>[/<fov>]` (the first file's view, degrees); Activity shows, each job's end is printed, and the run
//! ends (or takes its screenshot) once the queue is done, or with `xover=<n>` once n jobs are over (done, failed or
//! cancelled). `xsheet[=custom|end|bg]`: the Export sheet over the first file once it shows, or with the editor's
//! tokens over its timeline once it is set up (Custom… open, or scrolled to the sheet's end, or to its Background row
//! with the colour picker open); the screenshot waits for it, faded in.
//! Over a file, `xsheet=cancel:<export= tokens>` and `xsheet=export:<export= tokens>` set those in the sheet as the
//! user would, then Cancel or Export, and open the sheet again. `xgrab`: the Viewer's Grab still, as shown, once the
//! screenshot is otherwise ready; the screenshot then waits for the still, its confirmation over the Viewer.
//! Editor: `editor` (start on the Edit place), `project=<file>`
//! (load a project), `clip=<file>` (append a recording, repeatable), `undo=<n>`, `redo=<n>`, `at=<s>` (the playhead),
//! `sel=<clip>`, `etab=clip|reframe|colour|audio|effects|overlays` (the inspector's tab, also by its label, e.g. `color`;
//! `overlays`: the Effects tab showing the overlays), `e360` (preview the 360 frame), `epreset=<preset>` (the
//! export preset the viewer frames for), `esave=<file>` (save the project), `tlexport=<preset>[:noraft][:qp=<n>]` (queue
//! the timeline's export at once; the run ends with the queue), `eplay` (play once the editor is idle, at `vol=`;
//! prints the frames shown when it stops); once set up the editor says `x5desk editor: settled` when its frame first
//! shows with its RAFT stitch. Settings and help: `settings[=<section>]` (start on the Settings screen,
//! scrolled to that section: `general`, `audio`, `cache`, `camera`, `graphics`, `gpu` (Graphics' GPU to use),
//! `agents`, `add` (AI agents from the agent folder on)), `passed=<adapter name>` (Settings' Graphics shows it passed
//! over, its device not opened, as a fallback at the start would),
//! `help[=<page>]` (the Help screen at `keys`, a place's page: `library`, `viewer`, `edit`, `camera`, `stream`,
//! `activity`, `settings` (the old names `editor` and `lab` open Edit, `capture` Camera, `live` Stream, `export` the
//! Viewer), or `about[:<name>]`: About with the first model or font whose name holds `<name>` open, its licence text
//! shown, scrolled to), `prefs=<file>` (the app's
//! settings read from and saved to that file, as a run without the hook keeps them: the default preset, what the
//! Export sheet and the editor's sound settings remember; still no thumbnail cache), `xset=<export= tokens>` (the
//! Export sheet's settings at start, set to these as the user would: remembered). Other camera links:
//! `camera=wireless` (the Bluetooth and Wi-Fi pane), `mount=<dir>` (a directory with a camera's `DCIM` counts as a
//! mounted X5; repeatable; the real mount table is read too only with `realcam`; starts on the Library's Card source
//! unless `camera=` or `lib=` says otherwise),
//! `import` (import the mounted card's whole album once listed), `ble=sim` (a simulated Bluetooth adapter with one X5
//! that scans, connects, pairs and reads its access point at once; starts on the Wireless pane). Under the hook nothing of the user's config or cache is read, written or trimmed
//! (the app's and the camera's settings, the recent list, the editor's media, the download queue: the run's own, the
//! app's in `prefs=`'s file; no thumbnail cache), and `dest=` is the download folder too. AI and Effects:
//! `box=<x0>/<y0>/<x1>/<y1>` (subject tracking in the player: that box, 0..1 of the view at 16:9 as a flat 1080p export
//! frames it, whatever the window, drawn once the frame shows, its subject printed; the view follows the subject when
//! the run is over, and an `export=` waits for it and takes the follow view),
//! `restab=off|free|horizon|direction[/<σ>]` (once that run is over, the player's stabilisation changes to this, as its
//! controls would: the follow view turns into the new frame), `blur`
//! (the player's face blur preview), `plates` (its licence plate blur preview), `autoedit[=<preset>]` (an auto edit
//! of the first file onto the editor's timeline; with a preset key exported once made, the run ending with the
//! queue), `ebox=<x0>/<y0>/<x1>/<y1>` (subject
//! tracking in the editor's viewer at the playhead once it is set up: that box, 0..1 of the export preset's flat frame
//! (`epreset=`; 16:9 for a 360 one, as `box=`) whatever the window, its subject printed), `lab=<effect>` (start on
//! the Edit place's Effects tab with that effect, e.g. `trails`, `freeze`, `framing`, the first file the timeline's
//! clip, selected, unless `clip=` or `project=` set the timeline up), `lrange=<a>/<b>` (its range, s, instead of the
//! clip's span), `lpre` (make its preview), `lexp=<preset>[:faces][:plates]` (export it with that preset, and the face
//! or plate blur, once the clip, and for the subject effects the `box=` run, is there; the run ends with the queue),
//! `lsheet` (then open the Export sheet for it, as its Export… does). GPU: `gpu-open-fail` (the
//! first adapter tried doesn't open, `video::FAIL`: in the window's process and `x5desk mcp`'s and its child's),
//! `gpu-check-fail`, `gpu-check-crash`, `gpu-check-exit`, `gpu-check-hang` (the GPU check child fails, aborts, exits
//! with 3 or hangs on the first adapter it tries: the window's start check's and an MCP host's, `export::agent`),
//! `gpu-lose[=<s>]` (the window's device destroyed after s seconds, default 3: `Device::destroy`, lost as a real loss
//! is, remembered beside `prefs=`'s file), `lost=keep|always|again` (the lost GPU alert's choice, made once it shows;
//! `again` says what it would start instead of starting it), `lostfile=<file>` (`lost=`'s choice made only once that
//! file exists, the alert shown until then), `check=keep|always` (the GPU check alert's choice, made once it shows;
//! with no GPU passed either answers its OK).
//! Window: `zoom=<factor>` (the interface's size, as Ctrl+Minus and Ctrl+Plus set it: a window lower than the rail's
//! full height, e.g. on a host without a monitor, shows the rail's names at 0.75). Menus (`menu.rs`, the logo's popup
//! `menu/popup.rs`, macOS's bar `menu/mac.rs`): `menu=<file>` (each time that file appears, the menu items whose ids it
//! names, one per word, in order, clicked in the logo's popup by their press names (`logo`, `menu-<menu id>`,
//! `menu-<item id>`, as `press=` below), one a UI pass, so none while the window is hidden; of Edit's Cut, Copy and
//! Paste at most one, last: eframe's event for it closes the popup opened for a next item, as the key typed does;
//! `x5desk: menu: ran <id>`, `… <id>: disabled` (the popup stays open), `… <id>: not in the popup` for macOS's own, `…
//! <id>: no such item`; File › Open Recent's items `file.recent.<n>` (the n-th file of the list, newest first) and
//! `file.recent.clear` (Clear Menu) one level deeper, after its submenu's `menu-file.recent` (`file.recent` opens it),
//! an item saying the file it opens, `x5desk: menu: file.recent.<n>: opens <path>`, or `… changed` when the list no
//! longer has the file it showed, `… gone` while the Library's last look finds it not there; with macOS's bar up
//! through the bar instead, from the main thread's run loop: the app activated as a click would, up to 2 s for the
//! window to be key (none while it is minimised), `x5desk: menu: key yes|no (app active)|no (app inactive)` as the
//! items are validated, each item's menu validated, `… <id>: enabled|disabled`, and the item performed as a click
//! performs it, none when disabled, `… <id>: window shown first` when its `run:` restored or unhid the window first, `…
//! <id>: refocus [fronted] [min]` as the inbox takes one that shows something, the window to be focused once shown
//! (shown first by `run:`, minimised now), `… <id>: window hidden` for one on the window's content taken while it is
//! hidden, Open Recent's items found once its submenu was built as AppKit builds it as it opens, through its delegate's
//! `menuNeedsUpdate:`, `file.recent` itself refused, `… <id>: a submenu`; the file then removed: write it whole, by a
//! rename), `menudump=<file>` (each time that file appears, the table as it wants the menus in the state the last UI
//! pass published: a line per menu, `x5desk: menu: <menu id> | want "<title>" menu`, and one per item and second key,
//! `x5desk: menu: <id> | want "<title>" <action> "<key>" <mask> <on|off|appkit> <✓|-> <shown|hidden>`, titles and key
//! characters quoted, `"-"` for a plain key the menus only show, `-` for none; Open Recent's line, `x5desk: menu:
//! file.recent | want "Open Recent" recent …`, followed by a line per file of the list as published, titled as the
//! menus title it, then Clear Menu's; off macOS without macOS's own items; with macOS's bar up, activated as `menu=`
//! is, Open Recent built first as opening it would, the file's steps first, one a line (`open <menu id>`, `close <menu
//! id>`: its delegate told the menu opens or closed; `title <identifier> <title>`: the item retitled as a native
//! panel's window does Undo's; `validate <identifier>`: the item validated by ours, `on`, `off` or `not ours`;
//! `unchain`: winit's view's next responder the window again, then a UI pass asked for, whose `logic` puts the Edit
//! responder back; each said, `x5desk: menu: dump: <step>: <what it did>`), then each line also ` | got <the same of
//! the item as AppKit holds it>` (AppKit's own items `appkit-on` or `appkit-off`, not counted; a hidden item whose key
//! AppKit still matches `hidden when-hidden`), ` MISMATCH` where they differ (AppKit's own rewrite said, not counted; a
//! plain key wanted shown while its menu is open), then Open Recent's items in order as AppKit holds them, `x5desk:
//! menu: dump: file.recent items: <ids, separator>` (` | want <…> MISMATCH`, counted, where it holds anything else),
//! `x5desk: menu: dump: <n> mismatches`, `… dump: fn-f on|off` (Fn-F on AppKit's hidden full-screen item), `… dump:
//! edit extras: <AppKit's additions to Edit>|none`, `… view extras: …`, `… window extras: …` (Window's list of windows
//! left out), `… dump: window tabbing on|off`, `… dump: responder ours|not ours` (the Edit responder between winit's
//! view and the window), `… dump: services ours|not ours, windows …, help …`, all in one write; the file then removed),
//! `keys=<file>` (each time that file appears, its lines, not trimmed, empty ones skipped (`menu::spec`: `cmd+shift+z`,
//! `space`, `left`, `f10`, `cmd+1 cmd+e` typed in one pass, `text:a b` typing the rest of its line; `cmd` is Cmd on
//! macOS and Ctrl elsewhere, `ctrl` Control on macOS and Ctrl elsewhere, `fn` with macOS's bar up, where
//! `repeat:<spec>` is a held key's repeat), pressed and released as egui events, one line a UI pass, `x5desk: keys:
//! <line>` once delivered, the input saying from the first on that the window has the focus, as it has when a real key
//! comes; the popup's own ↓ after F10 in a pass of its own, `x5desk: keys: down (f10)`; with macOS's bar up a key spec
//! is a real press instead, one after another (`menu::mac::keys`: the app activated as `menu=` does, `x5desk: keys: key
//! yes|no (…)`, a CGEvent made in the process for the key's US ANSI position, never posted, through `NSApp.sendEvent:`,
//! said once sent, two UI passes waited for), `text:` still egui's events; the file then removed), `menubar=off` (no
//! menu bar of the table's, on macOS winit's kept: the keymap takes its keys, the logo opens the menus' popup, `menu=`
//! and `keys=` as off macOS), `setlang=<file>` (each time that file appears, the text's locale switched to the tag it
//! holds, as Settings' Language does: on macOS the end of the next UI pass retitles the bar; the file then removed);
//! under the hook also macOS's keyboard layout once the bar is up (`x5desk: menu: layout <input source id>`) and its
//! close button's dot as it changes (`x5desk: window: the unsaved dot on|off`), the keymap's F10 (`x5desk: menu: f10`,
//! with no modal state), the menus' shutter press dropped (`x5desk: menu: camera.shutter: changed` when the shutter
//! does something else now, `… not drawn` when no shutter showed), and as they change the editor's undo and redo depths
//! (`x5desk: editor: history <undo>/<redo>`), the Library's search words (`x5desk: library: search: <words>`), the
//! interface's size (`x5desk: window: zoom <factor>`), full screen (`x5desk: window: full screen on|off`), Help's page
//! (`x5desk: help: page <name>`, `help=`'s names) and, while the Viewer shows a player or a movie, whether it plays
//! (`x5desk: viewer: playing|paused`) and, paused, its frame (`x5desk: viewer: frame <n>`); while the Library shows,
//! the file its Viewer shows (`x5desk: library: shows: <path>`, `… none` once the browser shows again) and, once its
//! search field or tag filter made the picture search, whether that has done its work (`x5desk: library: picture
//! search: running|done`: a window closed while it works waits for it). Library: `lib=folder|exports|recent|
//! album|new|card` (the browser's source at start; `album` and `new` follow no USB bus: with `replay=` the simulated
//! camera's), `pick=<text>` (select the first tile with a file whose name holds this, once it shows; among the picture
//! search's matches once the search has settled), `find=<words>` (the picture search's words, over this computer's
//! files and the album shown), `tag=<name>` (its tag filter, e.g. `city`), `uopen=<file>` (each time that file appears,
//! the file whose path it holds opened as the user opens one, a drop's way: the Library shown with it; `x5desk:
//! uopen=<file>: <path>`; the file then removed: write it whole, by a rename); at the end the recent list (`x5desk:
//! library: recent [...]`: the user's opens, never an agent's) and the editor's media (`x5desk: library: media [...]`:
//! those downloaded or opened that are there, Clear Menu or not). Locale: `lang=en-US|en-GB` (the text's locale, picked
//! as in Settings' Language; without it the `prefs=` file's choice, else en-US: under the hook never the system's).
//! Activity: `activity[=downloads|exports|agents]` (start on Activity showing that kind, else all), `agents=<dir>` (the
//! agents' jobs from the MCP host's files in `dir`, as `x5desk mcp
//! --sim` with `X5DESK_TEST=mcp-sim-dir` keeps them, its agent folder `<dir>/agent`, its endpoint
//! `X5DESK_MCP_ENDPOINT`; Settings' AI agents read and write the tiers in `<dir>/mcp`, as `x5desk mcp enable` writes
//! `<config>/x5desk/mcp`; without it a hook run reads no agents' jobs and no tiers file), `acancel[=<file>]` (Cancel on
//! each agent's job running once the host's reading shows it, with a file only while that file exists; the screenshot
//! waits until they ended), `arows` (the agents' jobs as Activity's worker read them last, on stderr each time they
//! change), `reveal=<file>` (Show in folder on it at the start, as Activity's button does: the program the app starts,
//! e.g. `xdg-open`, as it gets it). Agents: a hook run hosts agents only with `X5DESK_MCP_ENDPOINT` (unix), its host's
//! agent folder, log, kept files and tiers file in `agents=`'s dir (else its files in `$TMPDIR/x5desk-window-<pid>`,
//! its tiers from `X5DESK_MCP_TIERS`); while Settings shows, AI agents' line on the window's hosting goes to stderr
//! each time it changes (`x5desk: settings: agents: <line>`); `msim=<dir>` (the window's camera is mcp's simulated X5
//! in `<dir>`, plugged in for the app: one camera and one fake card with the `x5desk mcp --sim` processes given
//! `X5DESK_TEST=mcp-sim-dir=<dir>`, a session holding `<dir>/usb.lock`; `drate=` its rate per connection, default 8),
//! `close=<file>` (the window closes once that file exists, looked for every 100 ms, also while it is hidden: with no
//! quit question, as every close of the hook's), `takenow=<file>` (the window's hosting takes over now, as "Take over
//! now" would, once that file exists, looked for every 100 ms, and the window waits for a busy host, looked at every
//! 50 ms up to 30 s: `x5desk: takenow=<file>: taking over now`, else `… the window does not wait: <state>` and
//! nothing). Quit: `askclose=<file>` (each time that file appears, a
//! close as by the window's close button, through the window's inbox: the unsaved project's question or the quit
//! question may come first; with `X5DESK_SHOT` the screenshot waits until the quit question has shown for half a
//! second; the file then removed), `pedit=<file>` (each time that file appears, the project changed as an edit
//! changes it, its denoise, by the next UI pass, as every edit is (none while the window is hidden); `x5desk: pedit:
//! the project changed`; the file then removed), `askquit=<file>` (macOS: the app menu's Quit
//! pressed as Cmd-Q presses it, from the main thread's run loop, once that file exists), `hide=<file>` (macOS: the app
//! hidden as by Cmd-H once that file exists; `x5desk: window: the app hidden`), `aequit=<file>` (macOS: each time
//! that file appears, a kAEQuitApplication Apple event sent to this process by its pid, as the Dock's Quit or the
//! session's end sends one, its kAEQuitReason the file's four characters, e.g. `rlgo`, none when it is empty; the file
//! then removed: write it whole, by a rename), `aeopen=<file>` (macOS: likewise a kAEOpenDocuments with the file whose
//! path that file holds, as Finder's Open sends one; `x5desk: finder: asked to open <path>` once the window takes it,
//! `x5desk: finder: <path> shown, the Library idle` once the Library is idle with it), `minfile=<file>` (macOS: each
//! time that file appears, the window minimised as by its yellow button, AppKit's own minimise, which egui does not
//! hear of; with `away` in the file another app then in front, the app hidden and unhidden without being activated;
//! with `restore` instead the minimised windows restored and the app activated as a click on the Dock tile does; a
//! second later `x5desk: minfile: windows miniaturized: <n>; the app active|inactive`, said from the main thread's run
//! loop; elsewhere egui's own `Minimized`, as `min=` minimises, whatever the file holds, `x5desk: minfile=<file>: the
//! window iconified through egui`; the file then removed: write it whole, by a rename), `norestore` (macOS: the pass
//! that holds up a close for the question restores, unhides, activates and focuses nothing, so only a plain Quit's
//! handler shows the window),
//! `quitq=<answer>[+<answer>…]` (`when-done`, `now`, `cancel`: the quit question answered so each time it shows, the
//! next answer at each showing, Quit when done's wait a showing of its own that `when-done` leaves unanswered, as it
//! does a question with only live outputs, the last answer again once they are spent); macOS's plain Quit (the
//! menu's, a quit event's but the session's end) says what its handler did to show the window before it asks for the
//! close (`x5desk: finder: quit: unhidden <bool>, restored <n>, the app activated`, with nothing to ask about `…
//! nothing unfinished, the window left as it is`); the unsaved project's question when it first shows and once
//! answered (`x5desk: unsaved: asked close|new|open`, `x5desk: unsaved: answered save|dont|cancel`); the quit
//! question's lines on stderr when it shows (`x5desk: quit: <lines, joined by "; ">`; while Quit when done waits
//! `x5desk: quit: waiting: <lines>`), its answers once given (`x5desk: quit: answered <answer>`), and the window
//! hidden or shown again with the UI passes it drew so far (`x5desk: window: hidden after <n> UI passes`, `… shown
//! again after <n> UI passes`; macOS with what AppKit said last of its occlusion, `(AppKit: all covered|visible)`, as
//! it shows again also how often its pass read that while the window was hidden, `(AppKit: visible; read <k> times
//! while hidden)`, and `x5desk: window: AppKit says all covered|visible` when that changes, `x5desk: window: the app
//! hidden|shown` when the app's Cmd-H state does, `x5desk: window: the app inactive|active` when another app comes in
//! front or it does), and a window restored to ask focused once it shows (`x5desk: window: focused again once
//! restored`); the question's buttons pressed by `press=` too (below). Agents' parts: `press=<file>` (each time that
//! file appears, the buttons it names, one per word, pressed in that order as clicks on them, one a UI pass:
//! Activity's Agents header `take`, `retry`, `pause`, `resume`, `stop`, `log`, its Stop confirmation's `stop-yes`,
//! `stop-no`, Settings' AI agents line's `take`, `retry`, the Camera place's `connect` (not connected, the camera on
//! USB in app mode), `disconnect` and its question's `disc-yes`, `disc-no`, the Library's `back`, the rail's places
//! `rail-library`, `rail-edit`, `rail-camera`, `rail-stream`, `rail-activity`, `rail-settings`, `rail-help`, the quit
//! question's `quit-when-done`, `quit-now`, `quit-cancel`, the Edit place's Project popup `project` (it opens), its
//! New `project-new` and its Open… `project-open`, the unsaved project's question's `unsaved-save`, `unsaved-dont`,
//! `unsaved-cancel`, the Library's search field `search` (it gets the focus), the Camera place's Sync time…
//! `sync-time`, the logo `logo` (it opens the menus' popup, off macOS and under `menubar=off`, and leaves an open one
//! open; none in a modal state), its submenus `menu-<menu id>`, its items `menu-<item id>` (File › Open Recent's
//! submenu `menu-file.recent`, its items `menu-file.recent.<n>` and `menu-file.recent.clear`); `x5desk: press: <name>`
//! once taken, `… <name>: not shown` when no button of that pass took it; the file then removed: write it whole, by a
//! rename), `mslow=<code>/<ms>` (the window's simulated camera, `msim=`, answers that request code of `link::code`,
//! e.g. 3 for a photo, so many ms later), `shotgate=<file>` (with `X5DESK_SHOT` the screenshot waits until that file
//! exists); what they say on stderr when it changes: Activity's header as drawn while it shows (`x5desk: activity:
//! head: <its texts and buttons in drawing order, joined by " | ">`, `Head::drew`), the Camera place's wait text and
//! the Capture screen's agent's photo as drawn while the Camera place shows (`x5desk: camera: wait: <text>`, `x5desk:
//! capture: agent: <text>`, `… none` once gone) and its live preview's pictures shown, in steps of 150 (`x5desk:
//! capture: preview: <n> pictures shown`, `… none` once it stopped), the Library's note on an agent's card as drawn
//! (`x5desk: library: note: <text>`) and the Viewer's label on a file an agent opened (`x5desk: library: agent: Opened
//! by an agent`, `… none`), the place shown (`x5desk: tab: library|editor|camera|live|activity|settings|help`), the
//! questions (`x5desk: activity: stop asked: <text> <lines joined by "; ">`, `… stop answered yes|no`, `… stop: agents
//! paused` once its yes paused them, `… stopped agents' jobs: <n>; their recording: <what came of it>`; `x5desk:
//! disconnect: asked: <text>`, `… answered yes|no`, `… agents paused` once its yes paused them, `… the agent's
//! recording: <what came of it>; disconnecting`, `… withdrawn: <why>` when its camera is no longer connected or the
//! recording ended, `… pressed again: the agent's recording is being stopped` for a Disconnect while its yes still
//! stops it), the Camera place's chip on an agent's delete as drawn (`x5desk: camera: deleting: <text>`, `… none` once
//! gone), and Show log's file, said instead of shown in a file manager (`x5desk: activity: show log: <path>`).
// wgpu's types nest deeper than 128 when checked for Send / Sync (rust-lang/rust#159228)
#![recursion_limit = "256"]

#[macro_use]
mod l10n;
mod activity;
mod ai;
mod bt;
mod camera;
mod capture;
mod clip;
#[cfg(unix)]
mod confirm;
mod editor;
mod export;
mod memlog;
mod feed;
#[cfg(target_os = "macos")]
mod finder;
mod gpu;
mod gyro;
mod help;
mod inbox;
mod lab;
mod library;
mod live;
mod menu;
mod movie;
mod photo;
mod player;
mod png;
mod press;
mod quit;
mod replay;
mod settings;
mod theme;
mod unsaved;
mod viewer;
mod webcam;
mod x6_status;

// the camera code without its UI (`cam`): the screens use these as modules of the app's own
use cam::dirs::mine;
pub use cam::dirs::{private, videos, xdg};
use cam::{album, awake, conf, disk, dl};
use eframe::{egui, egui_wgpu};
use l10n::t;
use std::{
    cell::RefCell,
    ffi::OsString,
    panic::{AssertUnwindSafe, catch_unwind},
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard, OnceLock, PoisonError, RwLock, RwLockWriteGuard,
        atomic::{AtomicBool, Ordering::Relaxed},
    },
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Default)]
pub struct Test {
    pub play: bool,
    pub looping: bool,
    pub vol: Option<f32>,
    pub look: Option<player::Look>,
    /// the Viewer's lens preset, Dewarp (on unless `dewarp=off`)
    pub lens: Option<player::Lens>,
    pub dewarp: Option<bool>,
    /// highlight marks shown instead of the file's (s): the player's and the editor's timeline
    pub marks: Vec<f64>,
    pub seek: Option<usize>,
    pub proxy: bool,
    pub stats: Option<f64>,
    pub novsync: bool,
    pub full: bool,
    pub stab: Option<gyro::Mode>,
    pub smooth: Option<f64>,
    pub camera: Option<camera::Pane>,
    /// `camera` in any form: follow the USB bus and connect
    pub usb: bool,
    /// `realcam`: a real camera may be reached (without it a hook run reaches none: [`reach`])
    pub realcam: bool,
    pub dl: Vec<String>,
    pub live: bool,
    pub end: bool,
    pub out: live::Hook,
    pub grab: Option<PathBuf>,
    pub min: Option<f64>,
    pub max: bool,
    pub cap: Option<capture::Hook>,
    pub replay: Option<PathBuf>,
    pub conf: Option<PathBuf>,
    pub battery: Option<u32>,
    /// the simulated camera never answers
    pub hold: bool,
    /// the simulated camera stalls this many seconds after its session began, then leaves the bus that many seconds
    /// later (`replay::cdrop`)
    pub drop: Option<(f64, f64)>,
    /// a screenshot a second into this dir; the download rows on stderr every 500 ms ([`Snaps`])
    pub snaps: Option<PathBuf>,
    pub dlrows: bool,
    /// the simulated camera's download rate, bytes/s and connection; how often and how long its file server pauses
    pub drate: Option<u64>,
    pub dgap: Option<(f64, f64)>,
    pub export: Vec<String>,
    pub frame: Vec<bool>,
    /// the exports and frame grabs queued only once this file exists (`exportfile=`)
    pub exportfile: Option<PathBuf>,
    /// the player's (or photo's) view: yaw, pitch, field of view (°)
    pub aim: Option<[f32; 3]>,
    pub dest: Option<PathBuf>,
    /// the editor's tokens
    pub ed: editor::Hook,
    /// start on Settings, scrolled to this section (`settings::SECS`); an adapter its Graphics shows passed over
    pub settings: bool,
    pub sec: Option<usize>,
    pub passed: Option<String>,
    pub help: Option<String>,
    /// the app's settings file; the Export sheet's settings at start, as the user would set them
    pub prefs: Option<PathBuf>,
    pub xset: Option<String>,
    /// the Export sheet once the first file shows (or over the editor's timeline): `custom` opens Custom…, `end`
    /// shows its end
    pub xsheet: Option<String>,
    /// the screenshot or the run's end waits for this many jobs over, not for the whole queue
    pub xover: Option<usize>,
    /// the Viewer's Grab still once the screenshot is otherwise ready
    pub xgrab: bool,
    pub mount: Vec<PathBuf>,
    pub import: bool,
    /// the simulated Bluetooth adapter
    pub ble: bool,
    /// the player's tracking box, face and plate blur preview, an auto edit (and the preset to export it with)
    pub tbox: Option<[f32; 4]>,
    pub restab: Option<(gyro::Mode, f64)>,
    pub blur: bool,
    pub plates: bool,
    pub autoedit: Option<String>,
    pub lab: lab::Hook,
    pub zoom: Option<f32>,
    /// the Library browser's source, the tile to select, the picture search's words and tag
    pub lib: Option<library::Src>,
    pub pick: Option<String>,
    pub find: Option<String>,
    pub tag: Option<String>,
    /// the text's locale (`l10n::LOCALES`)
    pub lang: Option<usize>,
    /// start on Activity showing this kind (none: all); the MCP host's files (`agents=`); cancel each of its jobs
    /// running (`acancel`), only while this file exists (`acancel=<file>`)
    pub act: Option<Option<activity::Kind>>,
    pub agents: Option<PathBuf>,
    pub acancel: bool,
    pub agate: Option<PathBuf>,
    /// Show in folder on this file at the start (`reveal=`)
    pub reveal: Option<PathBuf>,
    /// the window's device destroyed after this many seconds (`gpu-lose`); the lost GPU alert's choice (`lost=`), the
    /// GPU check alert's (`check=`)
    pub lose: Option<f64>,
    pub lost: Option<settings::Choice>,
    pub check: Option<settings::Choice>,
    /// the window's camera is mcp's simulated one in this dir (`msim=`)
    pub msim: Option<PathBuf>,
    /// the window closes once this file exists (`close=`)
    pub close: Option<PathBuf>,
    /// the window's hosting takes over now once this file exists (`takenow=`)
    pub takenow: Option<PathBuf>,
    /// a close as by the close button each time this file appears (`askclose=`); macOS: the app menu's Quit
    /// (`askquit=`), the app hidden as by Cmd-H (`hide=`), once this file exists; the quit question's answers, one each
    /// time it shows (`quitq=`)
    pub askclose: Option<PathBuf>,
    #[cfg(target_os = "macos")]
    pub askquit: Option<PathBuf>,
    #[cfg(target_os = "macos")]
    pub hide: Option<PathBuf>,
    /// macOS: a kAEQuitApplication sent to this process each time this file appears, its reason the file's (`aequit=`);
    /// a kAEOpenDocuments with the file it names likewise (`aeopen=`)
    #[cfg(target_os = "macos")]
    pub aequit: Option<PathBuf>,
    #[cfg(target_os = "macos")]
    pub aeopen: Option<PathBuf>,
    /// macOS: the window minimised each time this file appears, with `away` in it another app then in front, with
    /// `restore` restored as from the Dock instead (`minfile=`); elsewhere minimised through egui, as `min=` does
    pub minfile: Option<PathBuf>,
    /// macOS: the pass that holds up a close shows nothing (`norestore`): only a plain Quit's handler does
    #[cfg(target_os = "macos")]
    pub norestore: bool,
    /// the project changed as an edit changes it, by the next UI pass, each time this file appears (`pedit=`)
    pub pedit: Option<PathBuf>,
    pub quitq: Vec<quit::Answer>,
    /// Activity's agents' rows on stderr when they change (`arows`)
    pub arows: bool,
    /// buttons of the window's agents' parts pressed by name each time this file appears (`press=`, `press.rs`)
    pub press: Option<PathBuf>,
    /// the window's simulated camera (`msim=`) answers this request code so many ms later (`mslow=`)
    pub mslow: Option<(u16, u64)>,
    /// the screenshot waits until this file exists (`shotgate=`)
    pub shotgate: Option<PathBuf>,
    /// the lost GPU alert's choice made once this file exists (`lostfile=`)
    pub lostfile: Option<PathBuf>,
    /// each time this file appears, the file it names opened as the user opens one (`uopen=`)
    pub uopen: Option<PathBuf>,
    /// the menus' items it names run (`menu=`), the table dumped (`menudump=`), its key specs pressed (`keys=`), each
    /// time the file appears; no menu bar of the table's (`menubar=off`: macOS keeps winit's)
    pub menu: Option<PathBuf>,
    pub menudump: Option<PathBuf>,
    pub keys: Option<PathBuf>,
    pub nobar: bool,
    /// the text's locale switched to the one this file names each time it appears (`setlang=`)
    pub setlang: Option<PathBuf>,
}

/// `x0/y0/x1/y1`.
fn quad(v: &str) -> Option<[f32; 4]> {
    let a: Vec<f32> = v.split('/').filter_map(|x| x.parse().ok()).collect();
    a.try_into().ok()
}

impl Test {
    /// The Viewer's lens preset, Dewarp, the whole sphere: `lens=` and `dewarp=`, else `view=`'s look; None: neither.
    pub fn eye(&self) -> Option<player::Eye> {
        let e = match (self.lens, self.look) {
            (Some(lens), _) => player::Eye {
                lens,
                ..Default::default()
            },
            (_, Some(l)) => player::Eye::of(l),
            _ if self.dewarp.is_some() => player::Eye::default(),
            _ => return None,
        };
        Some(player::Eye {
            dewarp: self.dewarp.unwrap_or(e.dewarp),
            ..e
        })
    }

    fn parse(s: &str) -> Test {
        let mut t = Test {
            vol: Some(0.1),
            ..Default::default()
        };
        for w in s.split(',').map(str::trim).filter(|w| !w.is_empty()) {
            let (k, v) = w.split_once('=').unwrap_or((w, ""));
            match k {
                "capture" => t.cap.get_or_insert_default().on = true,
                "webcam" => {
                    let c = t.cap.get_or_insert_default();
                    (c.on, c.webcam) = (true, Some(capture::webcam_input(v)))
                }
                "cstats" => t.cap.get_or_insert_default().stats = v.parse().ok(),
                "yaw" => t.cap.get_or_insert_default().yaw = v.parse().ok(),
                "cmode" => t.cap.get_or_insert_default().mode = Some(v.into()),
                "crec" => t.cap.get_or_insert_default().rec = true,
                "cmore" => t.cap.get_or_insert_default().more = true,
                "level" => t.cap.get_or_insert_default().level = Some(v != "off"),
                "pace" => t.cap.get_or_insert_default().pace = Some(v != "off"),
                "replay" => t.replay = Some(v.into()),
                "conf" => t.conf = Some(v.into()),
                "battery" => t.battery = v.parse().ok(),
                "chold" => t.hold = true,
                "cdrop" => {
                    let (a, b) = v.split_once('/').unwrap_or((v, "6"));
                    t.drop = a.parse().ok().zip(b.parse().ok())
                }
                "snaps" => t.snaps = Some(v.into()),
                "dlrows" => t.dlrows = true,
                "drate" => t.drate = v.parse::<f64>().ok().map(|r| (r * 1e6) as u64),
                "dgap" => {
                    let (a, b) = v.split_once('/').unwrap_or((v, ""));
                    t.dgap = a.parse().ok().zip(b.parse::<f64>().ok().map(|b| b / 1e3))
                }
                "src" => {
                    t.out.pick = match v {
                        "preview" => live::Pick::Preview,
                        "webcam" => live::Pick::Webcam,
                        _ => live::Pick::Player,
                    }
                }
                "play" => t.play = true,
                "loop" => t.looping = true,
                "proxy" => t.proxy = true,
                "novsync" => t.novsync = true,
                "full" => t.full = true,
                "vol" => t.vol = v.parse().ok(),
                "seek" => t.seek = v.parse().ok(),
                "stats" => t.stats = v.parse().ok(),
                "view" => t.look = player::Look::parse(v),
                "lens" => t.lens = player::Lens::parse(v),
                "dewarp" => t.dewarp = Some(v != "off"),
                "marks" => {
                    t.marks = v.split('/').filter_map(|x| x.parse().ok()).collect();
                    t.ed.marks = t.marks.clone();
                }
                "stab" => t.stab = gyro::parse(v),
                "smooth" => t.smooth = v.parse().ok(),
                "realcam" => t.realcam = true,
                "camera" => {
                    t.usb = true;
                    match v {
                        "" | "album" => t.lib = Some(library::Src::Album),
                        v => t.camera = camera::Pane::parse(v),
                    }
                }
                "lib" => t.lib = library::Src::parse(v),
                "pick" => t.pick = Some(v.into()),
                "find" => t.find = Some(v.into()),
                "tag" => t.tag = Some(v.into()),
                "dl" => t.dl.push(v.into()),
                "live" => t.live = true,
                "end" => t.end = true,
                "rtmp" => t.out.rtmp = Some(v.into()),
                "res" => t.out.res = ["1080", "1440", "360"].iter().position(|r| *r == v),
                "fps" => t.out.fps = v.parse().ok(),
                "kbps" => t.out.kbps = v.parse().ok(),
                "obs" => t.out.obs = true,
                "syphon" => t.out.sy = true,
                "obsaddr" => t.out.sock = Some(v.into()),
                "syname" => t.out.syname = Some(v.into()),
                "lcycle" => {
                    let s: Option<Vec<f64>> = v.split('/').map(|s| s.parse().ok()).collect();
                    t.out.cycle = s.and_then(|s| match s[..] {
                        [a, b] => Some([a, b, f64::INFINITY]),
                        [a, b, c] => Some([a, b, c]),
                        _ => None,
                    });
                }
                "pwcam" => t.out.cam = true,
                "notlive" => t.out.wait = true,
                "lstats" => t.out.stats = true,
                "lfollow" => t.out.follow = Some(v.into()),
                "lbg" => {
                    let (b, r) = v.split_once('/').unwrap_or((v, ""));
                    t.out.bg = live::Bg::parse(b).map(|b| (b, r.parse().ok()));
                }
                "grab" => t.grab = Some(v.into()),
                "min" => t.min = v.parse().ok(),
                "max" => t.max = true,
                "export" => t.export.push(v.into()),
                "exportfile" => t.exportfile = Some(v.into()),
                "frame" => t.frame.push(v != "flat"),
                "aim" => {
                    let a: Vec<f32> = v.split('/').filter_map(|x| x.parse().ok()).collect();
                    t.aim =
                        (a.len() >= 2).then(|| [a[0], a[1], a.get(2).copied().unwrap_or(f32::NAN)]);
                }
                "dest" => t.dest = Some(v.into()),
                "editor" => t.ed.on = true,
                "project" => (t.ed.on, t.ed.project) = (true, Some(v.into())),
                "clip" => {
                    t.ed.on = true;
                    t.ed.add.push(v.into())
                }
                "at" => t.ed.at = v.parse().ok(),
                "sel" => t.ed.sel = v.parse().ok(),
                "etab" => t.ed.tab = editor::Tab::parse(v),
                "undo" => t.ed.undo = v.parse().unwrap_or(1),
                "redo" => t.ed.redo = v.parse().unwrap_or(1),
                "esave" => t.ed.save = Some(v.into()),
                "tlexport" => t.ed.export = Some(v.into()),
                "eplay" => t.ed.play = true,
                "e360" => t.ed.pano = true,
                "epreset" => t.ed.preset = Some(v.into()),
                "settings" => {
                    (t.settings, t.sec) = (true, settings::SECS.iter().position(|s| *s == v))
                }
                "passed" => t.passed = Some(v.into()),
                "help" => t.help = Some(v.into()),
                "prefs" => t.prefs = Some(v.into()),
                "xset" => t.xset = Some(v.into()),
                "xsheet" => t.xsheet = Some(v.into()),
                "xover" => t.xover = v.parse().ok(),
                "xgrab" => t.xgrab = true,
                "mount" => t.mount.push(v.into()),
                "import" => t.import = true,
                "ble" => t.ble = v == "sim",
                "box" => t.tbox = quad(v),
                "restab" => {
                    let (m, s) = v.split_once('/').unwrap_or((v, ""));
                    t.restab = gyro::parse(m).map(|m| (m, s.parse().unwrap_or(gyro::SMOOTH)));
                }
                "ebox" => t.ed.tbox = quad(v),
                "blur" => t.blur = true,
                "plates" => t.plates = true,
                "autoedit" => t.autoedit = Some(v.into()),
                "lab" => (t.lab.on, t.lab.fx) = (true, lab::Fx::parse(v)),
                "lrange" => {
                    let a: Vec<f64> = v.split('/').filter_map(|x| x.parse().ok()).collect();
                    t.lab.range = a.try_into().ok()
                }
                "lpre" => t.lab.pre = true,
                "lexp" => t.lab.exp = Some(v.into()),
                "lsheet" => t.lab.sheet = true,
                "lang" => t.lang = l10n::find(v),
                "activity" => t.act = Some(activity::Kind::parse(v)),
                "agents" => t.agents = Some(v.into()),
                "acancel" => (t.acancel, t.agate) = (true, (!v.is_empty()).then(|| v.into())),
                "reveal" => t.reveal = Some(v.into()),
                "gpu-lose" => t.lose = Some(v.parse().unwrap_or(3.0)),
                "lost" => t.lost = settings::Choice::parse(v),
                "check" => {
                    t.check = settings::Choice::parse(v).filter(|c| *c != settings::Choice::Again)
                }
                "msim" => t.msim = Some(v.into()),
                "close" => t.close = Some(v.into()),
                "takenow" => t.takenow = Some(v.into()),
                "askclose" => t.askclose = Some(v.into()),
                #[cfg(target_os = "macos")]
                "askquit" => t.askquit = Some(v.into()),
                #[cfg(target_os = "macos")]
                "hide" => t.hide = Some(v.into()),
                #[cfg(target_os = "macos")]
                "aequit" => t.aequit = Some(v.into()),
                #[cfg(target_os = "macos")]
                "aeopen" => t.aeopen = Some(v.into()),
                "minfile" => t.minfile = Some(v.into()),
                #[cfg(target_os = "macos")]
                "norestore" => t.norestore = true,
                "pedit" => t.pedit = Some(v.into()),
                "quitq" => t.quitq = v.split('+').filter_map(quit::Answer::parse).collect(),
                "arows" => t.arows = true,
                "press" => t.press = Some(v.into()),
                "mslow" => {
                    let (c, ms) = v.split_once('/').unwrap_or((v, ""));
                    t.mslow = c.parse().ok().zip(ms.parse().ok())
                }
                "shotgate" => t.shotgate = Some(v.into()),
                "lostfile" => t.lostfile = Some(v.into()),
                "uopen" => t.uopen = Some(v.into()),
                "menu" => t.menu = Some(v.into()),
                "menudump" => t.menudump = Some(v.into()),
                "keys" => t.keys = Some(v.into()),
                "menubar" => t.nobar = v == "off",
                "setlang" => t.setlang = Some(v.into()),
                // main's, before the MCP dispatch
                "zoom" => t.zoom = v.parse().ok(),
                "gpu-open-fail" => {}
                // the GPU check child's
                "gpu-check-fail" | "gpu-check-crash" | "gpu-check-exit" | "gpu-check-hang" => {}
                _ => eprintln!("X5DESK_TEST: unknown token {w}"),
            }
        }
        // the preview's lens preset, as the Viewer's
        let eye = t.eye();
        if let Some(h) = &mut t.cap {
            h.eye = eye
        }
        t
    }

    /// Its screens use the camera on USB: `camera`, `capture` (not Webcam Mode), `src=preview`.
    fn bus(&self) -> bool {
        self.usb
            || self.out.pick == live::Pick::Preview
            || (self.cap.as_ref()).is_some_and(|h| h.on && h.webcam.is_none())
    }

    /// What of a real camera the tokens ask for that this run does not reach (`sim`: `replay=`'s camera opened), as
    /// said on stderr: none with `realcam`.
    fn unreal(&self, sim: bool) -> Vec<&'static str> {
        let uvc =
            (self.cap.as_ref()).is_some_and(|h| matches!(h.webcam, Some(webcam::Input::Uvc(..))));
        let wireless = self.camera == Some(camera::Pane::Wireless) && !self.ble;
        [
            (
                self.bus() && !sim,
                "the USB bus is not followed (replay= simulates the X5; realcam follows it)",
            ),
            (
                wireless,
                "no Bluetooth adapter (ble=sim simulates one; realcam opens the real one)",
            ),
            (
                uvc,
                "Webcam Mode opens no UVC device (webcam=<file> replays a capture; realcam opens it)",
            ),
        ]
        .into_iter()
        .filter(|x| x.0 && !self.realcam)
        .map(|x| x.1)
        .collect()
    }
}

/// What of a camera a run reaches: whether it follows the USB bus (connecting the X5 that shows up on it), and whether
/// it reaches the real camera at all (a connect by hand over USB or Wi-Fi, Bluetooth's adapter, Webcam Mode's UVC
/// device). A run without the hook reaches both; a hook run only with `realcam`, and the bus only where its screens use
/// the camera. Its fakes stand in either way: `replay=`, `ble=sim|sta`, `webcam=<file>`, `mount=<dir>`.
fn reach(t: Option<&Test>) -> (bool, bool) {
    let real = t.is_none_or(|t| t.realcam);
    (real && t.is_none_or(Test::bus), real)
}

/// Where a run looks for mounted cards: the mount table and the `mount=` directories where it reaches a real camera
/// ([`reach`]'s `real`), else those directories alone; nowhere when it reaches none and names none.
fn disks(real: bool, mount: Vec<PathBuf>) -> Option<disk::Watch> {
    match (real, mount.is_empty()) {
        (true, _) => Some(disk::Watch::new(mount)),
        (false, false) => Some(disk::Watch::hook(mount)),
        (false, true) => None,
    }
}

/// The live preview's pictures a step of the hook's `capture: preview` line takes: about 5 s at the camera's 30 fps.
const PREVIEW_STEP: u64 = 150;

/// What the test hook says of the Capture screen's live preview while the Camera place shows (`x5desk: capture:
/// preview: <n> pictures shown`, `… none` once it stopped): the pictures it showed (`n`,
/// [`capture::Capture::pictures`]), in steps of [`PREVIEW_STEP`], so a line comes every few seconds while it runs; none
/// without a preview.
fn preview_said(n: Option<u64>) -> Option<String> {
    n.map(|n| format!("{} pictures shown", n - n % PREVIEW_STEP))
}

/// What of the window its agents' host takes ([`hosting`]): the camera and capture workers, what its outputs and
/// exports encode, whether the Camera place shows (`shown`), whether its camera is mcp's simulated one (`msim=`).
#[cfg(unix)]
struct Window<'a> {
    cam: &'a camera::Cam,
    cap: &'a capture::Capture,
    live: &'a live::Live,
    exp: &'a export::Exp,
    shown: Arc<AtomicBool>,
    sim: bool,
    /// the window shown (`App::logic`): agents' `status`
    visible: Arc<AtomicBool>,
    /// its Viewer's player for agents' player tools
    viewer: Arc<library::agent::Viewer>,
}

/// X5Desk's window hosts agents at endpoint `ep` (`mcp::window::Hosting`: the takeover on its runtime, then a host
/// over the window's own camera and capture workers): with `dir` (under the hook) the agent folder, log and kept files
/// there, the tiers from `tiers` (else the environment's, as a hook's `x5desk mcp`); without it the user's, as `X5Desk
/// mcp` keeps them. Tiers come from the agents' own config only, never from the window's settings. Renders run in its
/// worker process (`x5desk mcp render-worker`, on `gpu` when the window has its own pick: `mcp::remote::Remote`, the
/// catalog from the tables, no engine here), never on the window's GPU. The host reads, off the UI thread, whether the
/// window uses the camera's session (its live preview runs, an output shows the preview, the Camera place shows) and
/// what it encodes (the RTMP stream, the user's video export). Agents' player tools drive its Viewer's player
/// (`library::agent`), its opens checked against the host's read roots. Err: no runtime (said on stderr).
#[cfg(unix)]
fn hosting(
    ep: PathBuf,
    dir: Option<PathBuf>,
    tiers: Option<mcp::config::Source>,
    gpu: Option<String>,
    w: Window,
) -> Result<mcp::window::Hosting, String> {
    let tap = w.cam.tap.clone();
    let outs = Arc::new(w.live.now());
    let (o2, t2, shown, run) = (outs.clone(), tap.clone(), w.shown, w.exp.running());
    let (u, e) = (
        move || uses(&t2, &shown, o2()),
        move || encoding(outs(), &run),
    );
    let a = mcp::host::Attach {
        cam: w.cam.cmds(),
        cap: w.cap.cmds(),
        tap,
        queue: w.cam.queue(),
        auto: w.cam.auto(),
        sim: w.sim,
        uses: Arc::new(u),
        encoding: Arc::new(e),
        shown: w.visible,
        player: Some(w.viewer.clone()),
    };
    let exe = mcp::cli::exe();
    let x = exe.clone().unwrap_or_else(|| "x5desk".into());
    let r = mcp::remote::Remote::new(export::agent::catalog(), move || {
        worker_cmd(&x, gpu.as_deref())
    });
    let o = mcp::Opts {
        tiers,
        dir,
        backend: mcp::render::Backend {
            render: Some(Arc::new(r)),
        },
        gpu_child: exe,
        ..Default::default()
    };
    let h = mcp::window::Hosting::start(o, a, ep).inspect_err(|e| eprintln!("x5desk: {e}"))?;
    let l = h.handle();
    w.viewer.roots(move || l.read_roots());
    Ok(h)
}

/// This window's hosting from its start `h` (none: no endpoint), and why it hosts none, as Settings' AI agents says
/// it: the start's failure, else `why` (the endpoint's); none while it hosts or with neither (under the hook without
/// an endpoint).
#[cfg(unix)]
fn hosted<H>(h: Option<Result<H, String>>, why: Option<String>) -> (Option<H>, Option<String>) {
    match h {
        Some(Ok(h)) => (Some(h), None),
        Some(Err(e)) => (None, Some(e)),
        None => (None, why),
    }
}

/// Settings' AI agents' line: this window's hosting in state `st` while it has one, else why it hosts none
/// ([`hosted`]); none with neither.
#[cfg(unix)]
fn hosts_line(st: Option<mcp::window::HostSt>, why: Option<&str>) -> Option<settings::Hosts> {
    match st {
        Some(st) => Some(settings::hosts(&st)),
        None => why.map(settings::Hosts::none),
    }
}

/// Whether the window uses its camera's session, which an agent's `camera_release` then leaves ([`hosting`]): its
/// live preview runs (the tap's frame channel), the Camera place shows (`shown`), or a live output runs on the
/// preview (`outs`, as [`live::Live::now`] gives them: an encoder runs, an output runs on the preview).
#[cfg(unix)]
fn uses(tap: &cam::camera::Taps, shown: &AtomicBool, outs: (bool, bool)) -> bool {
    let preview = (tap.lock().unwrap_or_else(PoisonError::into_inner).frames).is_some();
    preview || shown.load(Relaxed) || outs.1
}

/// What the window encodes now, which agents' exports wait for ([`hosting`]): its RTMP stream (`outs.0`), else its
/// user's video export (`run`, [`export::Exp::running`]); none.
#[cfg(unix)]
fn encoding(outs: (bool, bool), run: &Mutex<Option<String>>) -> Option<String> {
    match outs.0 {
        true => Some("its live stream (RTMP)".to_string()),
        false => (run.lock().unwrap_or_else(PoisonError::into_inner).clone())
            .map(|n| format!("its user's export {n}")),
    }
}

/// The GPU of the window's render worker for agents ([`worker_cmd`]): the one picked (`--gpu`, Settings), when the
/// window runs on it (none after it failed to open: Automatic, as the window's was).
#[cfg(unix)]
fn worker_gpu(pick: Option<&String>, passed_over: bool) -> Option<String> {
    pick.filter(|_| !passed_over).cloned()
}

/// The window's render worker for agents ([`hosting`]): `exe mcp render-worker`, with `--gpu=<gpu>` when the window
/// runs on its pick.
#[cfg(unix)]
fn worker_cmd(exe: &std::path::Path, gpu: Option<&str>) -> std::process::Command {
    let mut c = std::process::Command::new(exe);
    c.args(["mcp", "render-worker"]);
    if let Some(g) = gpu {
        c.arg(format!("--gpu={g}"));
    }
    c
}

/// wgpu-core's `Surface::configure` waits for the queue to go idle and fails (`GpuWaitTimeout`) when another thread
/// submits meanwhile. egui-wgpu then draws the new window size into the old swapchain, and on native Wayland nothing
/// reports that swapchain `Outdated`. So the app retries it: the threads of its own that submit on their own hold
/// this shared around each piece of GPU work (the live outputs per pass, the RTMP encoder per frame, the export's
/// threads and decoders through `::export::locks`, the exports' face pass and photos), and after a failed
/// configure the UI thread holds it and [`BURN`] exclusively from the end of its next frame's UI until egui has
/// configured the surface again and acquired that frame ([`Retry`]). The player's decoders' empty flush submits stay
/// outside: a decoder waiting for a slot would wait for the UI's next submit (the export's renderer releases its
/// decoders' slots without the lock). On macOS each decoded picture is a copy on wgpu's queue: `clip::Video`'s and
/// the live preview's decoders take this around those copies themselves (`Decoder::gated`), not around the decode.
pub static GATE: RwLock<()> = RwLock::new(());
/// Held for a whole job by the threads whose GPU work runs through burn (the RAFT worker): burn submits throughout
/// it. Apart from [`GATE`], because a waiting writer closes GATE to new readers: a retry waits for the job here first
/// (≈ 70 ms; ≈ 9 s for the first, while burn compiles and tunes its kernels), then for GATE, so the outputs wait for
/// the configure only, never for a job.
pub static BURN: Mutex<()> = Mutex::new(());
/// a configure failed that way; the next frame retries it
static RACE: AtomicBool = AtomicBool::new(false);
/// macOS: none of the app's windows can be seen (all covered), as AppKit says at each `App::logic` pass (before each
/// UI frame, and while eframe runs that pass alone for a window it knows hidden: minimised, or covered as winit
/// reports it). winit may not report it (a window covered from the start gets no occlusion event), so eframe paints
/// on, and its presents then don't wait for vblank: a playing player repaints on a timer instead ([`hidden`]), also
/// while only the live outputs tick it.
#[cfg(target_os = "macos")]
static HIDDEN: AtomicBool = AtomicBool::new(false);

/// The window's next close goes through without the quit question (`quit.rs`): the test hooks' closes, the lost GPU
/// alert's restart, the question's own Quit now and Quit when done. Once set it stays: the window closes.
static MAY_CLOSE: AtomicBool = AtomicBool::new(false);

/// Whether the app's windows are all covered (macOS; elsewhere never).
pub fn hidden() -> bool {
    #[cfg(target_os = "macos")]
    return HIDDEN.load(Relaxed);
    #[cfg(not(target_os = "macos"))]
    false
}

thread_local! {
    /// the UI thread's hold on [`BURN`] and [`GATE`] during a retry
    static HELD: RefCell<Option<(MutexGuard<'static, ()>, RwLockWriteGuard<'static, ()>)>> =
        const { RefCell::new(None) };
}

/// The device's error policy: a surface configure that ran while another thread submitted is retried (above),
/// anything else is a bug and panics, as wgpu's default handler does. Installed after burn attaches to the device
/// (`stitch::attach`), which installs cubecl's own once and never again. A lost device is remembered first ([`gone`]:
/// `mark`, the marker file and the adapter): through wgpu's device-lost callback, which replaces cubecl's (its burn
/// poison matters to no window, which goes after a loss), and through an error before that callback ran ([`fault`]).
pub fn errors(dev: &wgpu::Device, mark: Option<(PathBuf, wgpu::AdapterInfo)>) {
    gpu::log_errors();
    let m = Arc::new((mark, AtomicBool::new(false)));
    let n = m.clone();
    dev.set_device_lost_callback(move |r, s| {
        gone(&n, &format!("device-lost callback, {r:?}: {s}"))
    });
    let d = dev.clone();
    dev.on_uncaptured_error(Arc::new(move |e| {
        if !race(&e) {
            fault(&e, &d, &m);
            panic!("wgpu error: {e}");
        }
        RACE.store(true, Relaxed);
        eprintln!("x5desk: surface reconfigure overlapped another thread's submit; retrying it");
    }));
}

/// [`errors`]' marker file and adapter, and whether the loss is remembered already.
type Mark = (Option<(PathBuf, wgpu::AdapterInfo)>, AtomicBool);

/// Before the policy's panic on `e`: a device lost before its callback ran is remembered. wgpu reports a loss to no
/// error handler and calls the callback of a destroyed device (`Device::destroy`, the test hook's `gpu-lose`) only in
/// a poll, so the policy polls once: the callback may run in it, and a device really lost panics in it.
fn fault(e: &wgpu::Error, d: &wgpu::Device, m: &Mark) {
    if m.1.load(Relaxed) {
        return;
    }
    eprintln!("x5desk: wgpu error with no loss reported; polling the device");
    if catch_unwind(AssertUnwindSafe(|| d.poll(wgpu::PollType::Poll))).is_err() {
        gone(m, &format!("wgpu error, then a failed poll: {e}"))
    }
}

/// The device is lost (`why`): said on stderr and, once, written to the marker file (none under a test hook without
/// `prefs=`).
fn gone(m: &Mark, why: &str) {
    if m.1.swap(true, Relaxed) {
        return;
    }
    let Some((f, i)) = &m.0 else {
        return eprintln!("x5desk: the GPU's device was lost ({why})");
    };
    match gpu::Lost::of(i, why).write(f) {
        Ok(()) => eprintln!(
            "x5desk: the GPU's device was lost ({why}); remembered in {}",
            f.display()
        ),
        Err(e) => eprintln!(
            "x5desk: the GPU's device was lost ({why}); {}: {e}",
            f.display()
        ),
    }
}

/// Paints nothing; ends a retry. egui paints it once the surface is configured and the frame acquired, before the
/// present; a frame it does not paint (no surface texture) drops it after that frame.
struct Retry;

impl egui_wgpu::CallbackTrait for Retry {
    fn paint(
        &self,
        _: egui::PaintCallbackInfo,
        _: &mut wgpu::RenderPass<'static>,
        _: &egui_wgpu::CallbackResources,
    ) {
        HELD.take();
    }
}

impl Drop for Retry {
    fn drop(&mut self) {
        HELD.take();
    }
}

fn race(e: &wgpu::Error) -> bool {
    use wgpu::wgc::{error::ContextError, present::ConfigureSurfaceError};
    match e {
        wgpu::Error::Validation { source, .. } => source
            .downcast_ref::<ContextError>()
            .and_then(|c| c.source.downcast_ref::<ConfigureSurfaceError>())
            .is_some_and(|c| matches!(c, ConfigureSurfaceError::GpuWaitTimeout)),
        _ => false,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    Library,
    Editor,
    Camera,
    Live,
    Activity,
    Settings,
    Help,
}

/// The rail's places: name, icon (the design's, as SVG path data on a 24 × 24 grid), the screens behind it with their
/// names (the first opens first): one each since Activity took the downloads in.
type Place = (&'static str, &'static str, &'static [(Tab, &'static str)]);
const PLACES: [Place; 7] = [
    (
        "Library",
        "M4 4h6v6H4z M14 4h6v6h-6z M4 14h6v6H4z M14 14h6v6h-6z",
        &[(Tab::Library, "Library")],
    ),
    (
        "Edit",
        "M3 6h18 M3 12h18 M3 18h18 M8 3.5v5 M15 9.5v5 M11 15.5v5",
        &[(Tab::Editor, "Edit")],
    ),
    (
        "Camera",
        "M8 3h8a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z \
         M12 7.5a2.5 2.5 0 1 0 0 5a2.5 2.5 0 1 0 0-5z",
        &[(Tab::Camera, "Camera")],
    ),
    (
        "Stream",
        "M12 10.5a1.5 1.5 0 1 0 0 3a1.5 1.5 0 1 0 0-3z M8.2 8.2a5.4 5.4 0 0 0 0 7.6 M15.8 8.2a5.4 5.4 0 0 1 0 7.6 \
         M5.4 5.4a9.3 9.3 0 0 0 0 13.2 M18.6 5.4a9.3 9.3 0 0 1 0 13.2",
        &[(Tab::Live, "Stream")],
    ),
    (
        "Activity",
        "M12 4v10 M7.5 9.5L12 14l4.5-4.5 M4 19h16",
        &[(Tab::Activity, "Activity")],
    ),
    (
        "Settings",
        "M4 7h9 M17 7h3 M4 17h3 M11 17h9 M15 5v4 M9 15v4",
        &[(Tab::Settings, "Settings")],
    ),
    (
        "Help",
        "M12 21a9 9 0 1 0 0-18a9 9 0 0 0 0 18z M9.6 9.2a2.5 2.5 0 1 1 3.4 2.3c-.6.3-1 .8-1 1.5v.5 M12 16.8v.2",
        &[(Tab::Help, "Help")],
    ),
];
/// The places at the rail's top; the rest sit at its bottom.
const TOP: usize = 4;
/// The rail's height with its logo and the places' names (the rest of the design's 900: space between the groups).
const FULL: f32 = 54.0 + 7.0 * 60.0 + 56.0;

/// The place showing screen `t`.
fn place(t: Tab) -> usize {
    (PLACES.iter())
        .position(|p| p.2.iter().any(|s| s.0 == t))
        .unwrap_or(0)
}

/// Where this frame's files go, the editor's and the Library's: those `dropped` on the Edit place onto its timeline,
/// elsewhere the first into the Library. What Finder, the Dock or `open` `asked` to open is no drop: the Library opens
/// it whatever place shows.
fn route<'a>(
    tab: Tab,
    dropped: &'a [PathBuf],
    asked: &'a [PathBuf],
) -> (&'a [PathBuf], Option<&'a PathBuf>) {
    match tab {
        Tab::Editor => (dropped, asked.first()),
        _ => (&[], dropped.first().or(asked.first())),
    }
}

/// A place's name for the test hook's `press=`: `rail-<its name, lower case>`.
fn rail((name, ..): Place) -> String {
    format!("rail-{}", name.to_lowercase())
}

/// A place on the rail: its icon over its name, or the icon alone with the name as tooltip when the window is too low
/// for names (`full` false); `n`: a count on its corner (0: none).
fn spot(ui: &mut egui::Ui, (name, d, _): Place, on: bool, full: bool, n: usize) -> bool {
    use theme::*;
    let name = t(name);
    let h = if full { 56.0 } else { 40.0 };
    let (r, res) = ui.allocate_exact_size(egui::vec2(60.0, h), egui::Sense::click());
    res.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, name));
    let c = match (on, res.hovered() || res.has_focus()) {
        (true, _) => AMBER,
        (_, true) => TEXT,
        _ => SECOND,
    };
    let p = ui.painter();
    if on {
        p.rect_filled(r, 10.0, AMBER.gamma_multiply(0.14));
    }
    if res.has_focus() {
        p.rect_stroke(r, 10.0, (1.0, QUIET), egui::StrokeKind::Inside);
    }
    let top = r.top() + if full { 8.5 } else { 9.0 };
    let i =
        egui::Rect::from_center_size(egui::pos2(r.center().x, top + 11.0), egui::vec2(22.0, 22.0));
    icon(p, i, d, 1.75, c);
    if full {
        p.text(
            egui::pos2(r.center().x, top + 26.0),
            egui::Align2::CENTER_TOP,
            name,
            medium(11.0),
            c,
        );
    }
    if n > 0 {
        let g = p.layout_no_wrap(n.to_string(), semibold(10.0), INK);
        let b = egui::Rect::from_min_max(
            egui::pos2(
                r.right() - 9.0 - (g.size().x + 8.0).max(16.0),
                r.top() + 5.0,
            ),
            egui::pos2(r.right() - 9.0, r.top() + 21.0),
        );
        p.rect_filled(b, 8.0, AMBER);
        p.galley(b.center() - g.size() / 2.0, g, INK);
    }
    let res = res.on_hover_cursor(egui::CursorIcon::PointingHand);
    match full {
        true => res.clicked(),
        false => res.on_hover_text(name).clicked(),
    }
}

/// X5Desk's logo at the rail's top, 32 tall in a window too low for the places' names (`full` false); `menu`: the
/// menus' button (Linux, Windows; `menu::popup`), its popup open or not, else a picture with the app's name as tooltip.
fn logo(ui: &mut egui::Ui, full: bool, menu: Option<bool>) -> egui::Response {
    use theme::*;
    let sense = match menu {
        Some(_) => egui::Sense::click(),
        None => egui::Sense::hover(),
    };
    let h = if full { 40.0 } else { 32.0 };
    let (r, res) = ui.allocate_exact_size(egui::vec2(40.0, h), sense);
    let lit = menu.is_some_and(|open| open || res.hovered() || res.has_focus());
    let (fill, line) = if lit { (LINE, QUIET) } else { (RAISED, LINE) };
    let p = ui.painter();
    p.rect(r, 11.0, fill, (1.0, line), egui::StrokeKind::Inside);
    p.circle_stroke(r.center(), 22.0 / 24.0 * 8.0, (22.0 / 24.0 * 2.0, AMBER));
    p.circle_filled(r.center(), 22.0 / 24.0 * 3.0, AMBER);
    if menu.is_none() {
        return res.on_hover_text("X5Desk");
    }
    res.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, t("Menu")));
    res.on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(t("Menu (F10)"))
}

/// The camera on every screen: link and battery, the battery in the danger colour when low (the X5 shut down at 9 %
/// with no word from the app, 2026-10-23). `b`: the capture worker's level first (it polls every 10 s).
fn chip(ui: &mut egui::Ui, i: &camera::Info, b: Option<&link::pb::Battery>) {
    use theme::*;
    let (r, res) = ui.allocate_exact_size(egui::vec2(60.0, 46.0), egui::Sense::hover());
    let p = ui.painter();
    p.rect(r, 10.0, SURFACE, (1.0, DIVIDER), egui::StrokeKind::Inside);
    let (dot, via) = match i.conn {
        camera::Conn::On if i.net => (GREEN, "Wi-Fi"),
        camera::Conn::On => (GREEN, "USB"),
        camera::Conn::Connecting => (QUIET, "connecting"),
        camera::Conn::Off => (OFF, "offline"),
    };
    let b = b.filter(|_| i.conn == camera::Conn::On);
    let low = b.is_some_and(camera::low);
    let g = p.layout_no_wrap("X5".into(), semibold(11.0), TEXT);
    let (gw, gh) = (g.size().x, g.size().y);
    let x = r.center().x - (12.0 + gw) / 2.0;
    p.circle_filled(egui::pos2(x + 3.5, r.top() + 8.0 + gh / 2.0), 3.5, dot);
    p.galley(egui::pos2(x + 12.0, r.top() + 8.0), g, TEXT);
    let s = match b {
        Some(b) => tr!("{via} · {level}%", via = t(via), level = camera::level(b).0),
        None => t(via).into(),
    };
    let at = egui::pos2(r.center().x, r.top() + 11.0 + gh);
    p.text(
        at,
        egui::Align2::CENTER_TOP,
        s,
        egui::FontId::proportional(10.0),
        if low { DANGER } else { SECOND },
    );
    res.on_hover_text(match b {
        Some(b) if low => tr!(
            "{status}\nBattery {level}: charge the X5, it shuts down when the battery is empty",
            status = camera::status(i),
            level = camera::battery(b)
        ),
        Some(b) => tr!(
            "{status}\nBattery {level}",
            status = camera::status(i),
            level = camera::battery(b)
        ),
        None => camera::status(i),
    });
}

/// The test hook's menus (`menu=`, `menudump=`, `keys=`, `setlang=` in `t`): a thread each, looking for its file every
/// 100 ms; each time it appears, read and removed: the items it names clicked in the logo's popup by their press names
/// (`menu::popup::names`, one a UI pass), the table dumped (in one write), the key specs queued, a line a UI pass, the
/// locale switched. With macOS's menu bar up (`menu::native`) the items are performed through the bar, the dump
/// compares it, and the keys are sent as real presses, one after another (`menu::mac`).
fn menu_hooks(ctx: &egui::Context, t: &Test) {
    let on_file = |k: &'static str, p: Option<PathBuf>, f: Box<dyn Fn(String) + Send>| {
        if let Some(p) = p {
            std::thread::spawn(move || {
                loop {
                    if let Ok(s) = std::fs::read_to_string(&p) {
                        _ = std::fs::remove_file(&p);
                        let l: Vec<&str> = s.lines().filter(|l| !l.is_empty()).collect();
                        eprintln!("x5desk: {k}={}: {}", p.display(), l.join(" | "));
                        f(s)
                    }
                    std::thread::sleep(Duration::from_millis(100))
                }
            });
        }
    };
    let c = ctx.clone();
    on_file(
        "menu",
        t.menu.clone(),
        Box::new(move |s| {
            #[cfg(target_os = "macos")]
            if menu::native() {
                return menu::mac::menu(s.split_whitespace().map(String::from).collect());
            }
            for id in s.split_whitespace() {
                match menu::popup::names(id) {
                    Some(n) => press::push(&c, n),
                    None if menu::find(id).is_some() => {
                        eprintln!("x5desk: menu: {id}: not in the popup")
                    }
                    None => eprintln!("x5desk: menu: {id}: no such item"),
                }
            }
        }),
    );
    #[cfg(target_os = "macos")]
    let c = ctx.clone();
    on_file(
        "menudump",
        t.menudump.clone(),
        Box::new(move |s| {
            #[cfg(target_os = "macos")]
            if menu::native() {
                return menu::mac::dump(&c, s);
            }
            // its steps are the bar's alone
            let _ = s;
            let d = menu::dump(&menu::state(), menu::OS, &menu::recents());
            eprintln!("x5desk: {}", d.join("\nx5desk: "))
        }),
    );
    let c = ctx.clone();
    on_file(
        "keys",
        t.keys.clone(),
        Box::new(move |s| {
            let v = s.split('\n').filter(|l| !l.is_empty()).map(String::from);
            #[cfg(target_os = "macos")]
            if menu::native() {
                return menu::mac::keys(&c, v.collect());
            }
            menu::keys(&c, v)
        }),
    );
    let c = ctx.clone();
    on_file(
        "setlang",
        t.setlang.clone(),
        Box::new(move |s| match l10n::find(s.trim()) {
            Some(i) => {
                l10n::set(i);
                c.request_repaint()
            }
            None => eprintln!("x5desk: setlang: no locale {}", s.trim()),
        }),
    );
    if t.nobar {
        eprintln!("x5desk: menubar=off: no menu bar of the table's; the keymap takes its keys")
    }
}

struct Shot {
    path: PathBuf,
    after: Duration,
    sent: bool,
    done: Arc<AtomicBool>,
}

struct App {
    /// X5Desk's window hosting agents (unix): dropped first, as it ends over the camera and capture workers
    #[cfg(unix)]
    hosting: Option<mcp::window::Hosting>,
    /// why it hosts none (its endpoint, its runtime), as Settings' AI agents says
    #[cfg(unix)]
    unhosted: Option<String>,
    /// the Camera place shows (an agents' host reads it: `camera_release` leaves the session then)
    shown: Arc<AtomicBool>,
    /// the Viewer's player as agents drive it: the window's pass takes their opens
    viewer: Arc<library::agent::Viewer>,
    tab: Tab,
    /// per place, the screen it showed last
    last: [Tab; 7],
    // dropped first: the outputs stop on the source's last picture instead of repeating it while the sources shut down
    live: live::Live,
    lib: library::Library,
    cam: camera::Cam,
    cap: capture::Capture,
    exp: export::Exp,
    act: activity::Activity,
    ed: editor::Editor,
    lab: lab::Lab,
    set: settings::Settings,
    help: help::Help,
    /// test hook: the exports and the frame grab (360?) to queue once the first file shows (and `exportfile=`'s file
    /// exists)
    auto: Option<(Vec<String>, Vec<bool>)>,
    /// that file; whether it was said that they wait for it alone
    exportfile: Option<(PathBuf, bool)>,
    /// test hook: the Export sheet to open (`xsheet=`'s value), the jobs over that make the run ready
    xsheet: Option<String>,
    xover: Option<usize>,
    shot: Option<Shot>,
    /// the test hook ends the run once the player is idle
    exit: bool,
    /// the test hook saves the live outputs' pictures once the player is idle, and minimises the window after `min` s
    grab: Option<PathBuf>,
    min: Option<f64>,
    /// the test hook's `max`: while the window is not maximised, when to ask for it next and how many more times
    max: Option<(Duration, u8)>,
    /// the test hook's simulated camera never answers: the screenshot doesn't wait for its connection
    hold: bool,
    /// the test hook's simulated camera (`replay=`) opened: the live preview waits for it
    sim: bool,
    /// the test hook's loss: when, the device
    lose: Option<(Duration, wgpu::Device)>,
    /// the test hook's choice in the lost GPU alert, made once that file exists (`lostfile=`)
    lostfile: Option<(PathBuf, settings::Choice)>,
    /// a test-hook run: what the Library lists as downloaded is said at the end
    hook: bool,
    /// the quit question while it shows; the test hook's answers to it, the next first (`quitq=`)
    quit: Option<quit::Ask>,
    /// the unsaved project's question while it is up (`unsaved.rs`); whether the project has changes not saved, as the
    /// end of the last `ui` pass saw them (`Editor::modified`, once a pass: `logic`'s word for macOS's Quit handlers)
    unsaved: Option<unsaved::Ask>,
    modified: bool,
    /// the test hook's changes of the project asked for (`pedit=`), made by the next `ui` pass, as every edit is
    pedits: u32,
    /// the menus' state as the last `ui` pass published it (`menu::State`), which the keymap and the logo's popup read,
    /// and File › Open Recent's entries with it (`menu::publish_recents` once they changed); the commands queued for
    /// the next `ui` pass (the keymap's, the popup's picks, the inbox's asks); the popup
    menu: menu::State,
    recent: Vec<menu::Recent>,
    due: Vec<menu::Due>,
    popup: menu::popup::Popup,
    /// macOS: the text's locale the menu bar's titles are in (`l10n::on`), retitled at the end of a `ui` pass once it
    /// changed
    #[cfg(target_os = "macos")]
    lang: usize,
    quitq: Vec<quit::Answer>,
    /// under the hook's `askclose=` the screenshot shows the quit question: when that first showed
    qshot: bool,
    qseen: Option<Instant>,
    /// the hook's screenshot waits for this file (`shotgate=`)
    shotgate: Option<PathBuf>,
    /// Activity's Stop agents' jobs asks (and whether it showed); the Camera place's Disconnect asks, an agent's
    /// recording that long running (`confirm.rs`)
    stop: Option<bool>,
    disc: Option<(Duration, bool)>,
    /// the Disconnect question's yes stops the agent's recording, then disconnects: Disconnect asks nothing more
    /// meanwhile
    #[cfg(unix)]
    discing: Arc<AtomicBool>,
    /// this zone's offset from UTC (the recent calls' times) and when it was looked up (again after a minute)
    #[cfg(unix)]
    zone: Option<(Instant, i64)>,
    /// under the hook: what the window's agents' parts said last on stderr, by key ([`App::say`])
    said: std::collections::HashMap<&'static str, String>,
    /// UI passes drawn so far; whether the window is hidden (minimised, hidden or covered, as eframe knows it; on
    /// macOS minimised as AppKit says), as said last under the hook, and as agents' `status` reads it (`visible`:
    /// shown); a window restored to ask is focused once it shows (`App::logic`)
    passes: u64,
    hid: bool,
    visible: Arc<AtomicBool>,
    refocus: bool,
    /// macOS: AppKit's occlusion read while the window was hidden last, said under the hook as it shows again
    #[cfg(target_os = "macos")]
    hidreads: u64,
    /// macOS: whether the app is hidden (Cmd-H), and inactive (another app in front), as said last under the hook
    #[cfg(target_os = "macos")]
    apphid: bool,
    #[cfg(target_os = "macos")]
    appaway: bool,
    /// macOS: a pass saw AppKit say minimised while egui's own flag did (`App::logic` puts egui's right after a restore
    /// it was not told of)
    #[cfg(target_os = "macos")]
    akmin: bool,
    /// macOS: the test hook's `norestore`: a close held up is not shown by the pass (only a plain Quit's handler shows
    /// the window, `finder::close`)
    #[cfg(target_os = "macos")]
    norestore: bool,
    /// macOS, under the hook: the file Finder last opened in the Library, until the Library is idle with it
    #[cfg(target_os = "macos")]
    fopen: Option<PathBuf>,
    snap: Option<Snaps>,
    t0: Instant,
}

/// Test hooks `snaps=<dir>` (a screenshot a second into `<dir>`, `<ms since the start>.png`, written on a thread of its
/// own) and `dlrows` (every 500 ms the download rows as Activity shows them, on stderr).
struct Snaps {
    dir: Option<PathBuf>,
    rows: bool,
    t0: Instant,
    /// the next screenshot's second, the next rows' half second
    shot: u64,
    told: u64,
}

impl Snaps {
    fn tick(&mut self, ctx: &egui::Context, cam: &camera::Cam) {
        let t = self.t0.elapsed();
        if let Some(d) = self.dir.as_ref().filter(|_| t.as_secs() >= self.shot) {
            self.shot = t.as_secs() + 1;
            let p = d.join(format!("{:06}.png", t.as_millis()));
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
                egui::ScreenshotCallback::new(move |img| {
                    let px: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
                    let (w, h) = (img.size[0] as u32, img.size[1] as u32);
                    std::thread::spawn(move || {
                        if let Err(e) = png::write(&p, w, h, &px) {
                            eprintln!("x5desk: {}: {e}", p.display())
                        }
                    });
                }),
            ))
        }
        let half = t.as_millis() as u64 / 500;
        if self.rows && half >= self.told {
            self.told = half + 1;
            for r in cam.rows() {
                eprintln!(
                    "x5desk: dlrows: {:.1} s: {} · {} · {}",
                    t.as_secs_f64(),
                    r.name,
                    r.s1,
                    r.s2
                )
            }
        }
        ctx.request_repaint_after(Duration::from_millis(100))
    }
}

impl App {
    /// `lost`: the GPU lost last time, as this start found it (Settings' Graphics, the alert).
    fn new(
        cc: &eframe::CreationContext,
        g: Arc<video::Gpu>,
        file: Option<PathBuf>,
        test: Option<Test>,
        lost: Option<settings::Gone>,
    ) -> App {
        eprintln!("x5desk: init theme");
        theme::apply(&cc.egui_ctx);
        eprintln!("x5desk: init theme done");
        // the menus' table owns the zoom and quit keys (`menu.rs`)
        cc.egui_ctx.options_mut(|o| {
            o.zoom_with_keyboard = false;
            o.quit_shortcuts.clear()
        });
        if let Some(z) = test.as_ref().and_then(|t| t.zoom) {
            cc.egui_ctx.set_zoom_factor(z)
        }
        eprintln!("x5desk: init stitch context");
        let cx = stitch::Ctx::new(&g.device, &g.queue);
        eprintln!("x5desk: init stitch context done");
        let ch = test.as_ref().and_then(|t| t.cap.clone());
        let auto = test
            .as_ref()
            .filter(|t| !t.export.is_empty() || !t.frame.is_empty())
            .map(|t| (t.export.clone(), t.frame.clone()));
        let exportfile = (test.as_ref()).and_then(|t| Some((t.exportfile.clone()?, false)));
        // `lab=`: the Effects tab on the first file, the timeline's clip
        let hook = (test.as_ref())
            .map(|t| {
                let mut h = editor::Hook {
                    vol: t.vol,
                    ..t.ed.clone()
                };
                if let (true, Some(f)) = (t.lab.on, &file)
                    && h.add.is_empty()
                    && h.project.is_none()
                {
                    let tab = Some((editor::Tab::Fx, false));
                    (h.on, h.add, h.sel, h.tab) = (true, vec![f.clone()], Some(0), tab);
                }
                h
            })
            .filter(|h| h.on);
        let exit = auto.is_some()
            || hook.as_ref().is_some_and(|h| h.export.is_some())
            || test.as_ref().is_some_and(|t| {
                t.autoedit.as_ref().is_some_and(|a| !a.is_empty()) || t.lab.exp.is_some()
            })
            || test.as_ref().is_some_and(|t| {
                t.stats.is_some() || ch.as_ref().is_some_and(|h| h.stats.is_some())
            });
        eprintln!("x5desk: init export");
        let phase = Instant::now();
        let mut exp = export::Exp::new(
            &g,
            &cx,
            &cc.egui_ctx,
            test.as_ref().and_then(|t| t.dest.clone()),
            test.is_some(),
        );
        eprintln!("x5desk: init export done in {:.1}s", phase.elapsed().as_secs_f32());
        // a test-hook run leaves the user's settings alone
        let mut prefs = match &test {
            Some(t) => settings::Prefs::hook(t.prefs.clone()),
            None => settings::Prefs::load(settings::file()),
        };
        // Apply the persisted Windows export encoder choice before any export can start.
        #[cfg(target_os = "windows")]
        video::windows::encode::set_preference(&prefs.encoder);
        // `lang=`: picked as in Settings
        prefs.lang = test.as_ref().and_then(|t| t.lang).or(prefs.lang);
        l10n::set(prefs.locale());
        (exp.set, exp.kept, exp.picked) = (prefs.set(), prefs.exp, prefs.dest.clone());
        exp.dflt = prefs.preset().unwrap_or(0);
        // the folder picked last, unless a hook names one or it is gone (an unplugged disk: not made again)
        if let Some(d) = (prefs.dest.as_ref())
            .filter(|d| d.is_dir() && test.as_ref().is_none_or(|t| t.dest.is_none()))
        {
            exp.dest = d.clone()
        }
        if let Some(k) = test.as_ref().and_then(|t| t.xset.as_deref()) {
            match export::parse(exp.set, k) {
                Ok(mut x) => {
                    x.settle();
                    (exp.set, exp.kept) = (x, Some(x))
                }
                Err(e) => eprintln!("x5desk: xset={k}: {e}"),
            }
        }
        let (mut pane, dls) = test
            .as_ref()
            .map_or((None, vec![]), |t| (t.camera, t.dl.clone()));
        // a test-hook run reaches a real camera only with `realcam`, and of another screen leaves the camera alone
        let (usb, real) = reach(test.as_ref());
        let rep = test.as_ref().and_then(|t| t.replay.as_ref()).and_then(|r| {
            let s = std::env::var_os("X5_SAMPLES").map(PathBuf::from)?;
            let c = test
                .as_ref()
                .and_then(|t| t.conf.clone())
                .or_else(|| std::env::var_os("X5_CONF").map(PathBuf::from));
            match replay::Replay::open(r, &s.join("v635.insv"), c.as_deref()) {
                Ok(mut x) => {
                    x.battery = test.as_ref().and_then(|t| t.battery).unwrap_or(x.battery);
                    x.mute = test.as_ref().is_some_and(|t| t.hold);
                    x.rate = test.as_ref().and_then(|t| t.drate).unwrap_or(x.rate);
                    x.card = Some((replay::album(), replay::pics(&s)));
                    Some(Arc::new(x))
                }
                Err(e) => {
                    eprintln!("x5desk: replay: {e}");
                    None
                }
            }
        });
        // `msim=`: mcp's simulated camera in that dir, which `x5desk mcp --sim` processes on it share (one camera)
        let msim = (test.as_ref().and_then(|t| t.msim.clone())).and_then(|d| {
            let x = mcp::sim::Opts::default();
            let o = mcp::sim::Opts {
                dir: Some(d.clone()),
                // one fake card with theirs
                share: true,
                rate: test.as_ref().and_then(|t| t.drate).unwrap_or(x.rate),
                ..x
            };
            (mcp::sim::Sim::new(&o))
                .map_err(|e| eprintln!("x5desk: msim={}: {e}", d.display()))
                .ok()
        });
        // `mslow=`: its answer to one request code comes so much later (an agent's photo that takes a while)
        if let (Some(s), Some((c, ms))) = (&msim, test.as_ref().and_then(|t| t.mslow)) {
            (s.fake.lock().unwrap().slow).insert(c, Duration::from_millis(ms));
        }
        let sim = match &msim {
            Some(s) => Some(s.connect()),
            None => rep.clone().map(replay::connect),
        };
        for m in test.iter().flat_map(|t| t.unreal(sim.is_some())) {
            eprintln!("x5desk: {}: {m}", camera::NOREAL)
        }
        let (mount, ble) = test
            .as_ref()
            .map_or((vec![], false), |t| (t.mount.clone(), t.ble));
        let mut first = vec![
            bt::Cmd::Scan(true),
            bt::Cmd::Connect(::ble::Dev("sim/X5 SIM001".into())),
            bt::Cmd::Pair,
        ];
        match ble {
            true => first.push(bt::Cmd::Ap),
            false => first.clear(),
        }
        let open: bt::Open = match (ble, real) {
            (true, _) => bt::sim(),
            (false, true) => Box::new(::ble::Ble::open),
            (false, false) => bt::off(),
        };
        // a test-hook run leaves this computer's Wi-Fi alone
        let wlan = match real {
            true => ::ble::wlan::system(),
            false => ::ble::wlan::none(),
        };
        pane = pane.or(ble.then_some(camera::Pane::Wireless));
        // a mounted card shows in the Library unless another screen or source is asked for
        let mut test = test;
        if let Some(t) = test
            .as_mut()
            .filter(|t| !t.mount.is_empty() && t.camera.is_none())
        {
            t.lib = t.lib.or(Some(library::Src::Card))
        }
        eprintln!("x5desk: init camera");
        let phase = Instant::now();
        let replayed = sim.is_some();
        // X5Desk's window hosts agents at the endpoint (unix; under the hook `X5DESK_MCP_ENDPOINT` alone): its camera
        // worker connects nothing on its own until the takeover's outcome (`mcp::window`)
        #[cfg(unix)]
        let (hep, unhosted) = match mcp::endpoint::path(test.is_some()) {
            Ok(p) => (p, None),
            Err(e) => {
                eprintln!("x5desk: the agents' endpoint: {e}; this window hosts no agents");
                (None, Some(format!("the agents' endpoint: {e}")))
            }
        };
        #[cfg(not(unix))]
        let hep: Option<PathBuf> = None;
        let mut cam = camera::Cam::new(
            &cc.egui_ctx,
            pane,
            &dls,
            usb,
            sim,
            real,
            &prefs,
            disks(real, mount.clone()),
            (open, wlan, first),
            test.is_none(),
            hep.is_some(),
        );
        eprintln!("x5desk: init camera done in {:.1}s", phase.elapsed().as_secs_f32());
        if let Some(t) = &test {
            cam.import = t.import;
            if let Some(d) = &t.dest {
                cam.set_dest(d.clone(), false)
            }
            let s = Duration::from_secs_f64;
            if let (Some(r), Some((a, b))) = (&rep, t.dgap) {
                replay::dgap(r.clone(), s(a), s(b))
            }
            if let (Some(r), Some((a, b))) = (rep, t.drop) {
                replay::cdrop(r, s(a), s(b), cam.cmds())
            }
        }
        eprintln!("x5desk: init capture");
        let phase = Instant::now();
        let mut cap = capture::Capture::new(&g, &cx, &cc.egui_ctx, cam.tap.clone(), ch.clone());
        (cap.real, cap.log) = (real, test.is_some());
        eprintln!("x5desk: init capture done in {:.1}s; init live", phase.elapsed().as_secs_f32());
        let phase = Instant::now();
        let mut live = live::Live::new(&g, &cx, &cc.egui_ctx, test.as_ref().map(|t| t.out.clone()));
        eprintln!("x5desk: init live done in {:.1}s", phase.elapsed().as_secs_f32());
        // what the Library shows, as agents' player tools read it
        let slot = library::agent::Slot::default();
        let viewer = Arc::new(library::agent::Viewer::new(slot.clone(), live.streams()));
        // the RAFT worker the player and the editor share
        eprintln!("x5desk: init still renderer");
        let phase = Instant::now();
        let still = player::still(&g, &cx);
        eprintln!("x5desk: init still renderer done in {:.1}s", phase.elapsed().as_secs_f32());
        eprintln!("x5desk: init editor");
        let phase = Instant::now();
        let mut ed = editor::Editor::new(&g, &cx, &cc.egui_ctx, still.clone(), hook);
        ed.last = prefs.ed;
        ed.blank();
        ed.autox = (test.as_ref())
            .and_then(|t| t.autoedit.clone())
            .filter(|a| !a.is_empty());
        eprintln!("x5desk: init editor done in {:.1}s; init effects", phase.elapsed().as_secs_f32());
        let phase = Instant::now();
        let lab = lab::Lab::new(
            &g,
            &cx,
            &cc.egui_ctx,
            test.as_ref().map(|t| t.lab.clone()).filter(|h| h.on),
        );
        eprintln!("x5desk: init effects done in {:.1}s", phase.elapsed().as_secs_f32());
        let tab = match &test {
            Some(t) if t.live => Tab::Live,
            Some(t) if t.settings => Tab::Settings,
            Some(t) if t.help.is_some() => Tab::Help,
            // a tracking box is drawn in the player's view: the Library first, the Effects tab once its preview starts
            _ if lab.first() && test.as_ref().is_some_and(|t| t.tbox.is_some()) => Tab::Library,
            _ if ed.first() || lab.first() => Tab::Editor,
            _ if ch.as_ref().is_some_and(|h| h.on) => Tab::Camera,
            _ if pane == Some(camera::Pane::Downloads)
                || test.as_ref().is_some_and(|t| t.act.is_some()) =>
            {
                Tab::Activity
            }
            _ if pane.is_some() => Tab::Camera,
            _ => Tab::Library,
        };
        // the agents' jobs: the MCP host's files and its agent folder (under the hook `agents=`'s only)
        let at = match &test {
            Some(t) => (t.agents.clone()).map(|d| (d.clone(), Some(d.join("agent")))),
            None => mcp::config::file()
                .and_then(|f| Some((f.parent()?.to_path_buf(), mcp::paths::agent()))),
        };
        let thumbs = prefs.thumbs();
        let hold = test.as_ref().is_some_and(|t| t.hold);
        let snap = test
            .as_ref()
            .filter(|t| t.snaps.is_some() || t.dlrows)
            .map(|t| Snaps {
                dir: t.snaps.clone(),
                rows: t.dlrows,
                t0: Instant::now(),
                shot: 0,
                told: 0,
            });
        let lose = (test.as_ref().and_then(|t| t.lose))
            .map(|s| (Duration::from_secs_f64(s), g.device.clone()));
        let (grab, min, max) = test.as_ref().map_or((None, None, None), |t| {
            (t.grab.clone(), t.min, t.max.then_some((Duration::ZERO, 12)))
        });
        live.end = test.as_ref().is_some_and(|t| t.end);
        let (xsheet, xover) = test
            .as_ref()
            .map_or((None, None), |t| (t.xsheet.clone(), t.xover));
        eprintln!("x5desk: init help");
        let help = help::Help::new(&g, test.as_ref().and_then(|t| t.help.as_deref()));
        let (sec, passed) = test
            .as_ref()
            .map_or((None, None), |t| (t.sec, t.passed.clone()));
        eprintln!("x5desk: init settings");
        let mut set = settings::Settings::new(&g, prefs, at.clone(), sec, passed);
        let (lostfile, hook) = (
            (test.as_ref()).and_then(|t| Some((t.lostfile.clone()?, t.lost?))),
            test.is_some(),
        );
        set.lost = lost.map(|l| settings::Gone {
            auto: (test.as_ref().and_then(|t| t.lost)).filter(|_| lostfile.is_none()),
            ..l
        });
        if let Some(k) = &mut set.check {
            k.auto = test.as_ref().and_then(|t| t.check)
        }
        let shown = Arc::new(AtomicBool::new(false));
        let visible = Arc::new(AtomicBool::new(false));
        #[cfg(unix)]
        let hosting = hep.map(|ep| {
            // under the hook the agents' files in `agents=`'s dir (its tiers file too, as Settings' AI agents), else in
            // one of this process's; never the user's
            let adir = test.as_ref().map(|t| t.agents.clone());
            let tiers = adir
                .clone()
                .flatten()
                .map(|d| mcp::config::Source::File(d.join("mcp")));
            let dir = adir.map(|d| {
                d.unwrap_or_else(|| {
                    std::env::temp_dir().join(format!("x5desk-window-{}", std::process::id()))
                })
            });
            let gpu = worker_gpu(video::PICK.get(), g.passed_over.is_some());
            let w = Window {
                cam: &cam,
                cap: &cap,
                live: &live,
                exp: &exp,
                shown: shown.clone(),
                sim: msim.is_some(),
                visible: visible.clone(),
                viewer: viewer.clone(),
            };
            hosting(ep, dir, tiers, gpu, w)
        });
        // why this window hosts no agents, Settings' AI agents says (none under the hook without an endpoint)
        #[cfg(unix)]
        let (hosting, unhosted) = hosted(hosting, unhosted);
        #[cfg(unix)]
        match &hosting {
            None => cam.tap.lock().unwrap().defer = false,
            // what shows its state (the Camera place's wait text) repaints as it changes; macOS's Quit handlers read
            // agents' work
            Some(h) => {
                let c = cc.egui_ctx.clone();
                h.on_change(move || c.request_repaint());
                #[cfg(target_os = "macos")]
                finder::agents(h.handle());
            }
        }
        // the hook's endpoint is `X5DESK_MCP_ENDPOINT` alone; while this window hosts, Activity reaches its host over
        // the window's own connection
        let ep = match at {
            Some(_) => mcp::endpoint::path(test.is_some()).map_err(|e| e.to_string()),
            None => Ok(None),
        };
        #[cfg(unix)]
        let own = (hosting.as_ref()).map(|h| Box::new(h.handle()) as Box<dyn activity::Own>);
        #[cfg(not(unix))]
        let own = None;
        let mut agents = activity::Agents::with(&cc.egui_ctx, at, ep, own);
        (agents.hook, agents.gate) = test
            .as_ref()
            .map_or((false, None), |t| (t.acancel, t.agate.clone()));
        agents.say = test.as_ref().is_some_and(|t| t.arows);
        let show = match (test.as_ref().and_then(|t| t.act), pane) {
            (Some(k), _) => k,
            (_, Some(camera::Pane::Downloads)) => Some(activity::Kind::Download),
            _ => None,
        };
        let act = activity::Activity::new(agents, show);
        // `close=`: closed once the file is there, also while the window is hidden, with no quit question
        if let Some(p) = test.as_ref().and_then(|t| t.close.clone()) {
            let c = cc.egui_ctx.clone();
            std::thread::spawn(move || {
                while !p.exists() {
                    std::thread::sleep(Duration::from_millis(100))
                }
                eprintln!("x5desk: close={}: closing", p.display());
                MAY_CLOSE.store(true, Relaxed);
                c.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
                c.request_repaint();
            });
        }
        // `askclose=`, `pedit=` (and on macOS `askquit=`, `hide=`): a close as the user's, which may ask, and the
        // project changed, each time the file appears (the file then removed), the app menu's Quit pressed, the app
        // hidden, once the file is there
        let asks = test.as_ref().map_or(vec![], |t| {
            let close = || inbox::push(inbox::Ask::Close);
            let edit = || inbox::push(inbox::Ask::Edit);
            let v: [(_, fn(), _, _); 2] = [
                (t.askclose.clone(), close, "askclose: asking to quit", true),
                (t.pedit.clone(), edit, "pedit: changing the project", true),
            ];
            #[cfg(target_os = "macos")]
            let v = v.into_iter().chain([
                (
                    t.askquit.clone(),
                    finder::press_quit as fn(),
                    "askquit: asking to quit",
                    false,
                ),
                (t.hide.clone(), finder::hide, "hide: hiding the app", false),
            ]);
            v.into_iter()
                .filter_map(|(p, f, n, again)| Some((p?, f, n, again)))
                .collect::<Vec<_>>()
        });
        for (p, f, n, again) in asks {
            let c = cc.egui_ctx.clone();
            std::thread::spawn(move || {
                loop {
                    while !p.exists() {
                        std::thread::sleep(Duration::from_millis(100))
                    }
                    if again {
                        _ = std::fs::remove_file(&p);
                    }
                    let (k, w) = n.split_once(": ").unwrap();
                    eprintln!("x5desk: {k}={}: {w}", p.display());
                    f();
                    // passes for 2 s, which say what came of it (AppKit hides an app, or performs, a little later)
                    for _ in 0..20 {
                        std::thread::sleep(Duration::from_millis(100));
                        c.request_repaint()
                    }
                    if !again {
                        break;
                    }
                }
            });
        }
        // macOS `aequit=`, `aeopen=`, `minfile=`: each time the file appears, a quit Apple event to this process by its
        // pid, its reason the file's four characters (none when empty), an open-documents one with the file it names,
        // or the window minimised (the file's `away`: then another app in front; `restore`: restored as from the Dock
        // instead); the file then removed
        #[cfg(target_os = "macos")]
        if let Some(t) = &test {
            enum Ev {
                Quit,
                Open,
                Min,
            }
            let evs = [
                (t.aequit.clone(), Ev::Quit),
                (t.aeopen.clone(), Ev::Open),
                (t.minfile.clone(), Ev::Min),
            ];
            for (p, ev) in evs.into_iter().filter_map(|(p, e)| Some((p?, e))) {
                std::thread::spawn(move || {
                    loop {
                        if let Ok(s) = std::fs::read_to_string(&p) {
                            _ = std::fs::remove_file(&p);
                            let (s, d) = (s.trim(), p.display());
                            match ev {
                                Ev::Quit => {
                                    let w = <[u8; 4]>::try_from(s.as_bytes()).ok();
                                    eprintln!("x5desk: aequit={d}: a quit event, reason {w:?}");
                                    finder::send_quit(w.map(u32::from_be_bytes))
                                }
                                Ev::Open => {
                                    eprintln!("x5desk: aeopen={d}: an open event, {s}");
                                    finder::send_open(std::path::Path::new(s))
                                }
                                Ev::Min if s == "restore" => {
                                    eprintln!(
                                        "x5desk: minfile={d}: restoring the window as from the Dock"
                                    );
                                    finder::restore()
                                }
                                Ev::Min => {
                                    let away = s == "away";
                                    let w = away.then_some(", then another app in front");
                                    let w = w.unwrap_or_default();
                                    eprintln!("x5desk: minfile={d}: miniaturizing the window{w}");
                                    finder::minimise(away)
                                }
                            }
                        }
                        std::thread::sleep(Duration::from_millis(100))
                    }
                });
            }
        }
        // elsewhere `minfile=`: each time the file appears, the window minimised through egui (as `min=`); the file
        // then removed
        #[cfg(not(target_os = "macos"))]
        if let Some(p) = test.as_ref().and_then(|t| t.minfile.clone()) {
            let c = cc.egui_ctx.clone();
            std::thread::spawn(move || {
                loop {
                    if std::fs::read_to_string(&p).is_ok() {
                        _ = std::fs::remove_file(&p);
                        eprintln!(
                            "x5desk: minfile={}: the window iconified through egui",
                            p.display()
                        );
                        c.send_viewport_cmd(egui::ViewportCommand::Minimized(true))
                    }
                    std::thread::sleep(Duration::from_millis(100))
                }
            });
        }
        // `takenow=`: the hosting's "Take over now" once the file is there and the window waits (up to 30 s more), as
        // the Agents header's button does only then
        #[cfg(unix)]
        if let (Some(p), Some(h)) = (test.as_ref().and_then(|t| t.takenow.clone()), &hosting) {
            let l = h.handle();
            std::thread::spawn(move || {
                while !p.exists() {
                    std::thread::sleep(Duration::from_millis(100))
                }
                let t = Instant::now();
                let waits = || matches!(l.state(), mcp::window::HostSt::Waiting { .. });
                while !waits() && t.elapsed() < Duration::from_secs(30) {
                    std::thread::sleep(Duration::from_millis(50))
                }
                match waits() {
                    true => eprintln!("x5desk: takenow={}: taking over now", p.display()),
                    false => eprintln!(
                        "x5desk: takenow={}: the window does not wait: {:?}",
                        p.display(),
                        l.state()
                    ),
                }
                l.take_now();
            });
        }
        // `press=`: each time the file appears, the buttons it names pressed (`press.rs`); the file then removed
        if let Some(p) = test.as_ref().and_then(|t| t.press.clone()) {
            let c = cc.egui_ctx.clone();
            std::thread::spawn(move || {
                loop {
                    if let Ok(s) = std::fs::read_to_string(&p) {
                        _ = std::fs::remove_file(&p);
                        let v: Vec<String> = s.split_whitespace().map(String::from).collect();
                        eprintln!("x5desk: press={}: {}", p.display(), v.join(" "));
                        press::push(&c, v)
                    }
                    std::thread::sleep(Duration::from_millis(100))
                }
            });
        }
        // `uopen=`: each time the file appears, the file it names opened as the user opens one; the file then removed
        if let Some(p) = test.as_ref().and_then(|t| t.uopen.clone()) {
            std::thread::spawn(move || {
                loop {
                    if let Ok(s) = std::fs::read_to_string(&p) {
                        _ = std::fs::remove_file(&p);
                        eprintln!("x5desk: uopen={}: {}", p.display(), s.trim());
                        inbox::push(inbox::Ask::Show(s.trim().into()))
                    }
                    std::thread::sleep(Duration::from_millis(100))
                }
            });
        }
        // `menu=`, `menudump=`, `keys=`: each time the file appears, the items it names clicked (in the logo's popup,
        // or through macOS's bar), the table dumped, its key specs queued (one a line); the file then removed
        if let Some(t) = &test {
            menu_hooks(&cc.egui_ctx, t);
        }
        #[cfg(target_os = "macos")]
        let nobar = test.as_ref().is_some_and(|t| t.nobar);
        let quitq = test.as_ref().map_or(vec![], |t| t.quitq.clone());
        let qshot = test.as_ref().is_some_and(|t| t.askclose.is_some());
        let shotgate = test.as_ref().and_then(|t| t.shotgate.clone());
        #[cfg(target_os = "macos")]
        let norestore = test.as_ref().is_some_and(|t| t.norestore);
        eprintln!("x5desk: init library");
        let phase = Instant::now();
        let mut lib = library::Library::new(&g, &cx, &cc.egui_ctx, still, thumbs, test, slot);
        eprintln!("x5desk: init library done in {:.1}s", phase.elapsed().as_secs_f32());
        for p in cam.done() {
            lib.downloaded(&p);
        }
        eprintln!("x5desk: init camera downloads done");
        if let Some(f) = file {
            let phase = Instant::now();
            lib.open(&f);
            eprintln!("x5desk: initial file open queued in {:.3}s", phase.elapsed().as_secs_f32());
        }
        // the launch's files from Finder are queued already: the first frame takes them; so does a Quit asked already
        #[cfg(target_os = "macos")]
        finder::wake(&cc.egui_ctx);
        inbox::wake(&cc.egui_ctx);
        // macOS: the menu bar of the table's in place of winit's one-menu bar, which is up by now (not under the hook's
        // `menubar=off`, which keeps winit's); then its Quit (Cmd-Q) asks first, as the close button does
        #[cfg(target_os = "macos")]
        {
            if !nobar {
                menu::mac::install(cc)
            }
            finder::reroute();
        }
        let shot = std::env::var_os("X5DESK_SHOT").map(|p| Shot {
            path: p.into(),
            after: Duration::from_secs_f64(
                std::env::var("X5DESK_SHOT_AFTER")
                    .ok()
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(1.0),
            ),
            sent: false,
            done: Arc::new(AtomicBool::new(false)),
        });
        App {
            #[cfg(unix)]
            hosting,
            #[cfg(unix)]
            unhosted,
            shown,
            viewer,
            tab,
            last: PLACES.map(|p| p.2[0].0),
            lib,
            cam,
            cap,
            exp,
            act,
            ed,
            lab,
            set,
            help,
            auto,
            exportfile,
            xsheet,
            xover,
            live,
            shot,
            exit,
            grab,
            min,
            max,
            hold,
            sim: replayed,
            lose,
            lostfile,
            hook,
            quit: None,
            unsaved: None,
            modified: false,
            pedits: 0,
            menu: menu::State::default(),
            recent: vec![],
            due: vec![],
            popup: Default::default(),
            #[cfg(target_os = "macos")]
            lang: l10n::on(),
            quitq,
            qshot,
            qseen: None,
            shotgate,
            stop: None,
            disc: None,
            #[cfg(unix)]
            discing: Arc::default(),
            #[cfg(unix)]
            zone: None,
            said: Default::default(),
            passes: 0,
            hid: false,
            visible,
            refocus: false,
            #[cfg(target_os = "macos")]
            hidreads: 0,
            #[cfg(target_os = "macos")]
            apphid: false,
            #[cfg(target_os = "macos")]
            appaway: false,
            #[cfg(target_os = "macos")]
            akmin: false,
            #[cfg(target_os = "macos")]
            norestore,
            #[cfg(target_os = "macos")]
            fopen: None,
            snap,
            t0: Instant::now(),
        }
    }

    /// What a close would end now (`quit.rs`): agents' work through the window's host while it hosts (none on Windows,
    /// where the window hosts nothing), the user's exports, whether the RTMP stream runs, whether Go live is on.
    fn work(&self) -> quit::Work {
        #[cfg(unix)]
        let agents = (self.hosting.as_ref()).map_or_else(Default::default, |h| h.unfinished());
        #[cfg(not(unix))]
        let agents = Default::default();
        quit::Work {
            agents,
            exports: self.exp.busy(),
            stream: self.live.now()().0,
            live: self.live.is_live(),
        }
    }

    /// The window quits once its running work ends (`on`: agents' new calls refused, saying so), or stays open.
    fn quitting(&self, on: bool) {
        #[cfg(unix)]
        if let Some(h) = &self.hosting {
            h.quitting(on)
        }
        _ = on;
    }

    /// The quit question's answer `a`: Quit when done refuses agents' new calls and waits (`App::logic` closes once
    /// the work is done; its wait a showing of its own), Quit now closes (both by [`App::quit_close`], which asks about
    /// changes made meanwhile first), Cancel lets agents on again after Quit when done and keeps the project's changes
    /// (no longer dropped by the unsaved project's Don't Save: the next close asks again). Said under the hook once it
    /// took effect.
    fn answer(&mut self, ctx: &egui::Context, a: quit::Answer) {
        let Some(q) = &self.quit else { return };
        match a {
            quit::Answer::WhenDone => {
                if !q.when {
                    self.quitting(true);
                    self.quit = Some(quit::Ask {
                        when: true,
                        ..Default::default()
                    });
                }
                ctx.request_repaint()
            }
            quit::Answer::Now => {
                self.quit_close(ctx);
            }
            quit::Answer::Cancel => {
                if self.quit.take().is_some_and(|q| q.when) {
                    self.quitting(false)
                }
                unsaved::cancel(&mut self.ed, unsaved::Route::Close)
            }
        }
        if self.hook {
            eprintln!("x5desk: quit: answered {}", a.name())
        }
    }

    /// The quit question's close (Quit now; Quit when done once the work is done): through `MAY_CLOSE`, asking
    /// nothing again, unless the project got changes under the question that are neither saved nor dropped (a
    /// tracking, auto framing or auto edit run that ended meanwhile, an editor dialog's pick): then a close as any
    /// other (Quit when done's wait over, agents let on again), which `logic`'s trigger holds up, the window shown, for
    /// the unsaved project's question; its Save or Don't Save asks for the close again, the quit question following
    /// while work runs. Whether it closes.
    fn quit_close(&mut self, ctx: &egui::Context) -> bool {
        let waited = self.quit.take().is_some_and(|q| q.when);
        let pending = unsaved::pending(&self.ed);
        match pending {
            true if waited => self.quitting(false),
            true => {}
            false => MAY_CLOSE.store(true, Relaxed),
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        !pending
    }

    /// The unsaved project's question for `route` (`unsaved.rs`), drawn by `ui`; a close while it is up takes it over.
    fn ask_unsaved(&mut self, route: unsaved::Route) {
        self.unsaved = Some(unsaved::ask(self.unsaved, route))
    }

    /// What the unsaved project's answer, or its Save As's pick, leads to (`unsaved::Then`): the Edit place shown, the
    /// question kept for Save As's pick, Open Project…'s dialog (either refused while another of the editor's dialogs
    /// is up: the question cancelled, the Edit place showing why), the close asked again (no `MAY_CLOSE`: the quit
    /// question follows while work runs).
    fn unsaved_then(&mut self, ctx: &egui::Context, t: unsaved::Then) {
        if t.edit {
            self.tab = Tab::Editor
        }
        self.unsaved = t.ask;
        if t.save_as
            && !self.ed.save_as()
            && let Some(q) = self.unsaved.take()
        {
            let t = unsaved::saved(&mut self.ed, q, false);
            return self.unsaved_then(ctx, t);
        }
        // refused while another of the editor's dialogs is up, its error then shown on the Edit place
        if t.open && !self.ed.open_dialog() {
            self.tab = Tab::Editor
        }
        if t.close {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close)
        }
    }

    /// Under the hook: what the window's agents' part `key` says now (`s`; none: nothing), on stderr when it changed
    /// (`x5desk: <key>: <s>`, `… none` once it said something).
    fn say(&mut self, key: &'static str, s: Option<String>) {
        if !self.hook {
            return;
        }
        let was = self.said.get(key);
        let s = match (s, was) {
            (Some(s), _) => s,
            (None, Some(_)) => "none".into(),
            (None, None) => return,
        };
        if was != Some(&s) {
            eprintln!("x5desk: {key}: {s}");
            self.said.insert(key, s);
        }
    }

    /// Under the hook: the editor's undo and redo depths and the Library's search words (none said before the search
    /// was first used), the interface's size, full screen, Help's page, whether the Viewer's player or movie plays and,
    /// paused, its frame, when they changed.
    fn say_menus(&mut self, ctx: &egui::Context) {
        let (u, r) = self.ed.depths();
        let full = ctx.input(|i| i.viewport().fullscreen) == Some(true);
        let mut lines = vec![
            ("editor: history", format!("{u}/{r}")),
            ("window: zoom", format!("{:.1}", ctx.zoom_factor())),
            ("window: full screen", ["off", "on"][full as usize].into()),
            ("help: page", self.help.page.name().into()),
        ];
        if let Some((playing, k)) = self.lib.at() {
            lines.push(("viewer:", ["paused", "playing"][playing as usize].into()));
            // while it plays it moves by itself
            if !playing {
                lines.push(("viewer: frame", k.to_string()))
            }
        }
        for (k, s) in lines {
            if self.said.get(k) != Some(&s) {
                eprintln!("x5desk: {k} {s}");
                self.said.insert(k, s);
            }
        }
        let q = self.lib.query().to_string();
        let q = Some(q).filter(|q| !q.is_empty() || self.said.contains_key("library: search"));
        self.say("library: search", q)
    }

    /// What the shown place says of agents, set before it draws (unix: this window's hosting, or why it has none):
    /// Activity's Agents header while it shows (under the Agents filter, again each second; under All while agents
    /// are paused), the button beside Settings' AI agents line, the Camera place's agent's recording (its Disconnect
    /// asks then), its agent's delete, what the takeover waits for and the Capture screen's agent's photo (looked at
    /// every 500 ms while the Camera place shows something of agents' or agents are connected to the camera's session;
    /// the wait's text as the hosting's state changes, [`mcp::window::Hosting::on_change`]), the card an agent opened
    /// (the Library's note, while its album shows a card); the header said under the hook (the Camera place's and the
    /// Library's texts as drawn, after the panel). The hosting's state read only where it shows.
    #[cfg(unix)]
    fn agents_state(&mut self, ctx: &egui::Context) {
        use activity::head;
        use mcp::window::HostSt;
        let h = self.hosting.as_ref();
        match self.tab {
            Tab::Activity => {
                let agents = self.act.show == Some(activity::Kind::Agent);
                let off = match self.zone {
                    Some((at, o)) if at.elapsed() < Duration::from_secs(60) => o,
                    _ => {
                        let o = cam::camera::clock().2 as i64;
                        self.zone = Some((Instant::now(), o));
                        o
                    }
                };
                self.act.head = match h {
                    Some(h) if agents || (self.act.show.is_none() && h.paused()) => {
                        let st = h.state();
                        Some(head::Head {
                            line: head::line(&st, h.can_retry()),
                            hosts: matches!(st, HostSt::Hosting { .. }),
                            paused: h.paused(),
                            memory: h.memory(),
                            calls: h.calls(),
                            log: h.log(),
                            off,
                            drew: vec![],
                        })
                    }
                    Some(_) => None,
                    _ => self
                        .unhosted
                        .as_deref()
                        .filter(|_| agents)
                        .map(|w| head::Head {
                            line: head::none(w),
                            hosts: false,
                            paused: false,
                            memory: None,
                            calls: vec![],
                            log: None,
                            off,
                            drew: vec![],
                        }),
                };
                if h.is_some() && agents {
                    ctx.request_repaint_after(Duration::from_secs(1))
                }
            }
            Tab::Settings => {
                self.set.hosts_act = h.and_then(|h| head::line(&h.state(), h.can_retry()).act)
            }
            Tab::Camera => {
                let st = h.map(|h| h.state());
                let hosts = matches!(st, Some(HostSt::Hosting { .. }));
                let h = h.filter(|_| hosts);
                self.cam.agent_rec = h.and_then(|h| h.recording()).map(|r| r.since);
                self.cam.wait = match &st {
                    Some(HostSt::Waiting { busy }) => Some(head::camera(busy)),
                    _ => None,
                };
                self.cam.agent_del = h.and_then(|h| h.deleting()).map(|n| match n {
                    1 => t("An agent is deleting 1 file").into(),
                    n => tr!("An agent is deleting {n} files", n),
                });
                let photo = h.is_some_and(|h| h.shooting());
                self.cap.agent = photo.then(|| t("An agent is taking a photo").into());
                // what can change here unasked: an agent's recording, delete or photo (one shown, or agents connected
                // while the camera is: they need it); the wait's text repaints as the state changes
                let on = self.cam.info.conn == camera::Conn::On;
                let clients = on && matches!(st, Some(HostSt::Hosting { clients }) if clients > 0);
                let shown = self.cam.agent_rec.is_some() || self.cam.agent_del.is_some() || photo;
                if clients || shown {
                    ctx.request_repaint_after(Duration::from_millis(500))
                }
            }
            // only while the album shows a card (the note is on that card)
            Tab::Library => {
                let card = self.cam.card().is_some();
                self.cam.agent_card = h.filter(|_| card).and_then(|h| h.card())
            }
            _ => {}
        }
    }

    #[cfg(not(unix))]
    fn agents_state(&mut self, _: &egui::Context) {}

    /// What was pressed of agents' parts this pass, and their questions (`confirm.rs`), drawn before the quit question
    /// (which stays on top): the host line's Take over now and Retry (Activity's, Settings'; only in the state that
    /// offers them, as it is now), Pause and Resume (in memory), Stop agents' jobs (asked first; then agents paused,
    /// their renders and downloads cancelled, an agent's recording stopped on a thread of its own), Show log (under
    /// the hook said instead), the Camera place's Disconnect while an agent's recording runs (asked first; then agents
    /// paused, that recording stopped, then the camera disconnected, on a thread of its own; the host refuses a call
    /// that would begin a job or a recording once paused, also one already under way: nothing of agents' runs on
    /// after them; Disconnect pressed again meanwhile asks nothing, the yes's Disconnect follows). The Disconnect
    /// question goes once its camera is not connected (an unplug), or once the recording ended (then the Disconnect
    /// asked for goes as without one). Retry only while it can act ([`mcp::window::Hosting::can_retry`]). Said under
    /// the hook.
    #[cfg(unix)]
    fn agents_acts(&mut self, ctx: &egui::Context) {
        use activity::head::{Act, HostAct};
        use mcp::window::HostSt;
        let disc = std::mem::take(&mut self.cam.disc);
        let Some(h) = &self.hosting else {
            (self.stop, self.disc) = (None, None);
            return;
        };
        // the state may have moved on since the button was drawn
        let host = |a: HostAct| match (a, h.state()) {
            (HostAct::Take, HostSt::Waiting { .. }) => h.take_now(),
            (HostAct::Retry, HostSt::Failed(_)) if h.can_retry() => h.retry(),
            _ => {}
        };
        if let Some(a) = self.set.hosts_hit.take() {
            host(a)
        }
        match self.act.hit.take() {
            Some(Act::Host(a)) => host(a),
            Some(Act::Pause) => h.pause(true),
            Some(Act::Resume) => h.pause(false),
            Some(Act::Stop) => self.stop = Some(false),
            Some(Act::Log) => match (h.log(), self.hook) {
                (Some(p), true) => eprintln!("x5desk: activity: show log: {}", p.display()),
                (Some(p), false) => self.act.err = export::reveal(&p).err(),
                (None, _) => {}
            },
            None => {}
        }
        // the recording may have ended meanwhile: Disconnect as without one; nothing while a yes still stops it (its
        // Disconnect follows)
        if disc {
            match (self.discing.load(Relaxed), h.recording()) {
                (true, _) => {
                    if self.hook {
                        eprintln!(
                            "x5desk: disconnect: pressed again: the agent's recording is being stopped"
                        )
                    }
                }
                (false, Some(r)) => self.disc = Some((r.since, false)),
                (false, None) => drop(self.cam.cmds().send(camera::Cmd::Disconnect)),
            }
        }
        if let Some(shown) = self.stop {
            let a = confirm::stop(&h.unfinished());
            if !shown && self.hook {
                eprintln!(
                    "x5desk: activity: stop asked: {} {}",
                    a.intro,
                    a.lines.join("; ")
                )
            }
            self.stop = Some(true);
            if let Some(yes) = confirm::show(ctx, &a) {
                self.stop = None;
                if self.hook {
                    let s = if yes { "yes" } else { "no" };
                    eprintln!("x5desk: activity: stop answered {s}")
                }
                if yes {
                    h.pause(true);
                    if self.hook && h.paused() {
                        eprintln!("x5desk: activity: stop: agents paused")
                    }
                    let n = h.stop_jobs();
                    let (l, hook) = (h.handle(), self.hook);
                    std::thread::spawn(move || {
                        let r = l.stop_own();
                        if hook {
                            let r = r.as_deref().unwrap_or("none");
                            eprintln!(
                                "x5desk: activity: stopped agents' jobs: {n}; their recording: {r}"
                            )
                        }
                    });
                }
            }
        }
        // the question's premise gone: the camera not connected, or the agent's recording ended (Disconnect then)
        if self.disc.is_some() {
            let gone = match (self.cam.info.conn == camera::Conn::On, h.recording()) {
                (false, _) => Some("the camera is not connected"),
                (true, None) => {
                    let _ = self.cam.cmds().send(camera::Cmd::Disconnect);
                    Some("the agent's recording ended; disconnecting")
                }
                (true, Some(_)) => None,
            };
            if let Some(w) = gone {
                self.disc = None;
                if self.hook {
                    eprintln!("x5desk: disconnect: withdrawn: {w}")
                }
            }
        }
        if let Some((since, shown)) = self.disc {
            let since = h.recording().map_or(since, |r| r.since);
            let a = confirm::disconnect(since);
            if !shown && self.hook {
                eprintln!("x5desk: disconnect: asked: {}", a.intro)
            }
            self.disc = Some((since, true));
            if let Some(yes) = confirm::show(ctx, &a) {
                self.disc = None;
                if self.hook {
                    let s = if yes { "yes" } else { "no" };
                    eprintln!("x5desk: disconnect: answered {s}")
                }
                if yes {
                    h.pause(true);
                    if self.hook && h.paused() {
                        eprintln!("x5desk: disconnect: agents paused")
                    }
                    let (l, tx, hook) = (h.handle(), self.cam.cmds(), self.hook);
                    let busy = self.discing.clone();
                    busy.store(true, Relaxed);
                    std::thread::spawn(move || {
                        let r = l.stop_own();
                        if hook {
                            let r = r.as_deref().unwrap_or("none");
                            eprintln!(
                                "x5desk: disconnect: the agent's recording: {r}; disconnecting"
                            )
                        }
                        let _ = tx.send(camera::Cmd::Disconnect);
                        busy.store(false, Relaxed);
                    });
                }
            }
        }
    }

    #[cfg(not(unix))]
    fn agents_acts(&mut self, _: &egui::Context) {
        if std::mem::take(&mut self.cam.disc) {
            let _ = self.cam.cmds().send(camera::Cmd::Disconnect);
        }
    }
}

impl eframe::App for App {
    /// Before each pass, logic-only ones too: the keys injected for egui (`menu::INJECT`: the menus' Undo, Redo and
    /// Select All for a text field, the popup's ↓ after F10, the test hook's `keys=`) join its events.
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        menu::drain(raw)
    }

    /// The window closed (its close button, Alt-F4, a plain Quit on macOS, once the quit question let it; a logout,
    /// restart or shutdown, through AppKit's `terminate:`, `finder.rs`; the lost GPU alert's restart, the test hooks):
    /// the exit is bounded from here ([`watch`]: longer by the agents' host's bound while the window hosts), then the
    /// agents' host hands the endpoint back within that bound (`mcp::window::END`: the fronts elect again, its render
    /// worker ends; agents' renders swept, a recording an agent started stopped), then the runs no screen's drop ends
    /// stop (the user's exports with `Exp`'s drop). An agent's open not taken yet is answered that the window closes.
    fn on_exit(&mut self) {
        for a in inbox::take() {
            if let inbox::Ask::Open(o) = a
                && o.take()
            {
                o.answer(Err(mcp::player::Error::Closing))
            }
        }
        #[cfg(unix)]
        let h = self.hosting.take();
        #[cfg(unix)]
        watch(h.as_ref().map_or(Duration::ZERO, |_| mcp::window::END));
        #[cfg(not(unix))]
        watch(Duration::ZERO);
        #[cfg(unix)]
        if let Some(h) = h {
            let hosted = matches!(h.state(), mcp::window::HostSt::Hosting { .. });
            let t = Instant::now();
            let done = h.end_blocking(mcp::window::END);
            let s = t.elapsed().as_secs_f64();
            match (hosted, done) {
                (false, _) => {}
                (true, true) => eprintln!("x5desk: agents: the endpoint handed back in {s:.1} s"),
                (true, false) => eprintln!(
                    "x5desk: agents: the endpoint handed back, its host not ended in {s:.1} s: the next host settles \
                     what it left"
                ),
            }
        }
        // the test hook: what the Library lists as downloaded, and the camera's download rows (an agent's download
        // joins neither); its recent list (an agent's open does not join it), the editor's media
        if self.hook {
            let rows: Vec<_> = self.cam.rows().into_iter().map(|r| r.name).collect();
            eprintln!(
                "x5desk: library: downloaded {:?}; download rows {rows:?}",
                self.lib.downloads()
            );
            eprintln!("x5desk: library: recent {:?}", self.lib.recents());
            eprintln!("x5desk: library: media {:?}", self.lib.videos());
        }
        self.ed.stop();
        self.lab.stop();
    }

    /// Before each UI frame, and alone while eframe draws nothing for the hidden window (minimised or covered as egui
    /// knows it) after a repaint request; twice in a discarded pass. No UI here: macOS's occlusion ([`HIDDEN`]),
    /// whether the window is shown (agents' `status`), on macOS egui's minimised flag put right after a restore it was
    /// not told of and whether a close would ask by the pass's side of the work (`finder::ASKS`: the user's exports, a
    /// live output, an unsaved project not dropped; for the Quit handlers), the asks of other threads and AppKit's
    /// callbacks (`inbox.rs`), the quit trigger (a close while work would end with it, or while the project has
    /// changes neither saved nor dropped, `quit::would_ask`, is held up: `CancelClose`, a minimised window restored (on
    /// macOS minimised as AppKit says: egui hears only of its own `Minimized`), a hidden app unhidden and the app
    /// activated (macOS), the window focused, again once it shows after a restore, then `ui` shows the unsaved
    /// project's question, else the quit question, unless that is up), Quit when done's close once the work is done
    /// (looked at every 250 ms while it waits; [`App::quit_close`]). Nothing here repaints at frame rate.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let (emin, occluded, close) = ctx.input(|i| {
            let v = i.viewport();
            (
                v.minimized == Some(true),
                v.occluded == Some(true),
                v.close_requested(),
            )
        });
        // off the main thread (the UI test) there is no NSApplication to ask; under the hook a change is said, and
        // the reads while the window is hidden counted
        #[cfg(target_os = "macos")]
        let app =
            objc2::MainThreadMarker::new().map(objc2_app_kit::NSApplication::sharedApplication);
        // macOS: AppKit's answer alone. egui knows the window minimised only by its own `Minimized` (egui-winit reads
        // AppKit's state at the start alone, emilk/egui#3494), so it never hears of a minimise the user made (the
        // yellow button, Cmd-M), nor of a restore from the Dock after its own
        #[cfg(target_os = "macos")]
        let min = match &app {
            Some(a) => a.windows().iter().any(|w| w.isMiniaturized()),
            None => emin,
        };
        #[cfg(not(target_os = "macos"))]
        let min = emin;
        // macOS: eframe draws by egui's ViewportInfo (its own minimised flag, or occlusion), so egui's flag is put
        // right once AppKit restored a window egui minimised (winit's restore of a window not miniaturised does
        // nothing); only after a pass saw AppKit say minimised too, which it may not while its minimise animates
        #[cfg(target_os = "macos")]
        if app.is_some() {
            match (emin, min) {
                (false, _) => self.akmin = false,
                (true, true) => self.akmin = true,
                (true, false) if self.akmin => {
                    self.akmin = false;
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false))
                }
                (true, false) => {}
            }
        }
        // macOS: the menu bar's Edit responder between winit's view and the window, should winit have reset the slot
        #[cfg(target_os = "macos")]
        if app.is_some() {
            menu::mac::rechain()
        }
        // macOS: whether a close would ask by the pass's side (`finder::ASKS`: the user's exports, a live output, an
        // unsaved project not dropped, as the end of the last `ui` pass saw it) for a plain Quit's handler
        // (`finder::close`), which reads agents' work itself; never `self.work()`, a pass old for agents (each pass:
        // `idle` stops at the first job not over)
        #[cfg(target_os = "macos")]
        finder::ASKS.store(
            quit::pass_would_ask(
                !self.exp.idle(),
                self.live.is_live(),
                self.modified && !self.ed.dropped,
            ),
            Relaxed,
        );
        let hid = min || occluded;
        #[cfg(target_os = "macos")]
        if let Some(app) = &app {
            use objc2_app_kit::NSApplicationOcclusionState as O;
            let h = !app.occlusionState().contains(O::Visible);
            if hid {
                self.hidreads = if self.hid { self.hidreads + 1 } else { 1 }
            }
            if HIDDEN.swap(h, Relaxed) != h && self.hook {
                let s = if h { "all covered" } else { "visible" };
                eprintln!("x5desk: window: AppKit says {s}")
            }
            let a = app.isHidden();
            if a != self.apphid && self.hook {
                let s = if a { "hidden" } else { "shown" };
                eprintln!("x5desk: window: the app {s}")
            }
            self.apphid = a;
            let a = !app.isActive();
            if a != self.appaway && self.hook {
                let s = if a { "inactive" } else { "active" };
                eprintln!("x5desk: window: the app {s}")
            }
            self.appaway = a;
        }
        if self.hook && hid != self.hid {
            #[cfg(target_os = "macos")]
            let k = match (HIDDEN.load(Relaxed), hid) {
                (true, true) => " (AppKit: all covered)".to_string(),
                (false, true) => " (AppKit: visible)".to_string(),
                (h, false) => format!(
                    " (AppKit: {}; read {} times while hidden)",
                    if h { "all covered" } else { "visible" },
                    self.hidreads
                ),
            };
            #[cfg(not(target_os = "macos"))]
            let k = "";
            let s = if hid { "hidden" } else { "shown again" };
            eprintln!("x5desk: window: {s} after {} UI passes{k}", self.passes)
        }
        self.hid = hid;
        self.visible.store(!hid, Relaxed);
        // a window restored to ask is focused again once it is no longer minimised: winit's focus does nothing while
        // it still is (macOS), and the restore and the first focus go out together; once, as each command repaints
        if self.refocus && !min {
            self.refocus = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            if self.hook {
                eprintln!("x5desk: window: focused again once restored")
            }
        }
        for a in inbox::take() {
            match a {
                inbox::Ask::Close => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                // the tab and the window stay as they are
                inbox::Ask::Open(o) => self.viewer.take(&o, &mut self.lib),
                inbox::Ask::Show(p) => {
                    self.tab = Tab::Library;
                    self.lib.open(&p);
                    ctx.request_repaint()
                }
                // the test hook's change of the project, made by the next `ui` pass (none while the window is hidden),
                // as every edit is: no ask here touches the project, which `finder::ASKS` (above) takes as the end of
                // the last `ui` pass saw it
                inbox::Ask::Edit => {
                    self.pedits += 1;
                    ctx.request_repaint()
                }
                #[cfg(target_os = "macos")]
                inbox::Ask::Menu { cmd, fronted } => self.menu_ask(ctx, cmd, fronted, min),
            }
        }
        // the work and the project's changes read fresh, at a close alone
        let ask = (close && !MAY_CLOSE.load(Relaxed))
            .then(|| unsaved::first(&self.work(), unsaved::pending(&self.ed)))
            .flatten();
        if let Some(ask) = ask {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            // the test hook's `norestore` (macOS) leaves showing the window to a plain Quit's handler
            #[cfg(target_os = "macos")]
            let show = !self.norestore;
            #[cfg(not(target_os = "macos"))]
            let show = true;
            if show {
                if min {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    self.refocus = true;
                }
                #[cfg(target_os = "macos")]
                if let Some(app) = &app {
                    // a hidden app's windows are ordered out, which `Focus` leaves so (the Dock's Quit does not unhide
                    // it)
                    if app.isHidden() {
                        app.unhide(None)
                    }
                    // the Dock's Quit leaves another app in front, and a minimised window's `Focus` activates nothing
                    // (`activate` is macOS 14's; winit's `Focus` calls this one too)
                    #[allow(deprecated)]
                    app.activateIgnoringOtherApps(true);
                }
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            // the unsaved project's question first (a close takes New's or Open…'s over), else the quit question; one
            // that is up already stays alone, its own close asking about the project first (`App::quit_close`)
            match ask {
                unsaved::First::Unsaved if self.quit.is_none() => {
                    self.ask_unsaved(unsaved::Route::Close)
                }
                _ => {
                    self.quit.get_or_insert_default();
                }
            }
            ctx.request_repaint();
        }
        let w = (self.quit.as_ref())
            .is_some_and(|q| q.when)
            .then(|| self.work());
        if let Some(w) = w
            && let Some(q) = &mut self.quit
        {
            if w.ran_out() {
                q.out.get_or_insert_with(Instant::now);
            }
            match w.done(q.out) {
                true => {
                    if self.quit_close(ctx) && self.hook {
                        eprintln!("x5desk: quit: the work is done; closing")
                    }
                }
                false => ctx.request_repaint_after(Duration::from_millis(250)),
            }
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.passes += 1;
        // the hook's next button to press by name (`press=`), its next key spec (`keys=`)
        press::begin(&ctx);
        if menu::seen() {
            ctx.request_repaint()
        }
        // the menus' keys, before anything reads the events (`menu::keymap`; those injected for egui left to it); their
        // commands run after the ticks. Before them the logo's popup: such a key closes it, and once it closed the
        // focus it found goes back, the keymap's text state with it
        let inj = menu::fresh();
        self.popup.typed(&ctx, menu::OS, &inj);
        if let Some(f) = self.popup.give_back(&ctx) {
            self.menu = f.over(self.menu)
        }
        let k = menu::keymap(&ctx, &self.menu, menu::native(), menu::OS, inj);
        let due = |cmd| menu::Due { cmd, found: None };
        self.due.extend(k.cmds.into_iter().map(due));
        self.popup.f10 = k.f10;
        if k.f10 && self.hook {
            eprintln!("x5desk: menu: f10")
        }
        if let Some(w) = &mut self.snap {
            w.tick(&ctx, &self.cam)
        }
        // the test hook's loss before this frame draws: invalid, then the callback, as wgpu loses a device it sees
        // lost (`Device::destroy` alone runs it in a later poll, and egui's renderer panics on the next frame first)
        let now = self.t0.elapsed();
        match self.lose.take_if(|l| now >= l.0) {
            Some((_, d)) => {
                eprintln!("x5desk: gpu-lose: Device::destroy, then a poll");
                d.destroy();
                _ = d.poll(wgpu::PollType::wait_indefinitely())
            }
            None if self.lose.is_some() => ctx.request_repaint_after(Duration::from_millis(50)),
            None => {}
        }
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        // what Finder, the Dock or `open` asked to open (under the hook said)
        #[cfg(target_os = "macos")]
        let asked = finder::take();
        #[cfg(target_os = "macos")]
        if self.hook {
            for p in &asked {
                eprintln!("x5desk: finder: asked to open {}", p.display())
            }
        }
        #[cfg(not(target_os = "macos"))]
        let asked = Vec::new();
        let (ed, lib) = route(self.tab, &dropped, &asked);
        for p in ed {
            self.ed.dropped(p);
        }
        if let Some(p) = lib {
            self.tab = Tab::Library;
            self.lib.open(p);
        }
        // under the hook: said once the Library is idle with what Finder opened (its first RAFT stitch done)
        #[cfg(target_os = "macos")]
        if self.hook {
            if let Some(p) = lib.filter(|p| asked.contains(p)) {
                self.fopen = Some(p.clone())
            }
            if self.lib.idle()
                && let Some(p) = self.fopen.take()
            {
                eprintln!("x5desk: finder: {} shown, the Library idle", p.display())
            }
        }
        let exporting = (self.exp.running().lock())
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some();
        self.lib.exporting(exporting);
        self.lib.tick([self.cam.dest(), &self.exp.dest]);
        if self.cam.sink.is_none() {
            self.cam.sink = self.lib.sink()
        }
        for p in self.cam.tick() {
            self.lib.downloaded(&p);
        }
        if std::mem::take(&mut self.cam.show) {
            self.tab = Tab::Library;
            self.lib.album();
        }
        self.cap.tick();
        self.exp.tick();
        // the MCP host's live reading only while Activity shows it
        (self.act.agents.look).store(self.tab == Tab::Activity, Relaxed);
        self.shown.store(self.tab == Tab::Camera, Relaxed);
        self.act.agents.tick();
        // AI agents' line on this window's hosting while Settings shows (again each second while it hosts or tries
        // to); under the hook said on stderr when it changes
        #[cfg(unix)]
        if self.tab == Tab::Settings {
            let h = hosts_line(
                self.hosting.as_ref().map(|h| h.state()),
                self.unhosted.as_deref(),
            );
            if let Some(x) = h
                .as_ref()
                .filter(|x| self.hook && Some(*x) != self.set.hosts.as_ref())
            {
                eprintln!("x5desk: settings: agents: {}", x.text)
            }
            self.set.hosts = h;
            if self.hosting.is_some() {
                ctx.request_repaint_after(Duration::from_secs(1))
            }
        }
        // what the shown place says of agents (Activity's header, Settings' button, the Camera place's)
        self.agents_state(&ctx);
        // the test hook's changes of the project (`pedit=`, taken by `logic`), as a slider's: an undo step once the
        // editor syncs
        for _ in 0..std::mem::take(&mut self.pedits) {
            let x = &mut self.ed.x;
            x.denoise = Some(x.denoise.map_or(0.5, |d| d / 2.0));
            eprintln!("x5desk: pedit: the project changed");
        }
        self.ed.tick(self.tab == Tab::Editor);
        // the unsaved project's Save As picked (whatever place shows): on to what it asked for, or cancelled
        if let Some(q) = self.unsaved.filter(|q| q.saving)
            && let Some(ok) = self.ed.saved_as()
        {
            let t = unsaved::saved(&mut self.ed, q, ok);
            self.unsaved_then(&ctx, t)
        }
        // the menus' commands: the camera's and the editor's state this pass's, before the screens take what they ask
        // for (Auto Edit, Add to Timeline, Export) and draw (the shutter's press)
        self.run_due(&ctx);
        // the Effects tab: the selected clip's recording, a finished tracking and auto framing run of it (the
        // editor's, else the Viewer's)
        let spec = self.ed.spec();
        let f = spec.as_ref().and_then(|s| s.0.files.first().cloned());
        let of = |t: Option<Arc<ai::Track>>| {
            t.filter(|t| Some(&t.file) == f.as_ref() && t.st() == ai::St::Done)
        };
        let [et, ef] = self.ed.runs();
        let (trk, frm) = (
            of(et).or(of(self.lib.track())),
            of(ef).or(of(self.lib.framing())),
        );
        self.lab.tick(spec, trk, frm);
        if std::mem::take(&mut self.lab.show) {
            (self.tab, self.ed.tab) = (Tab::Editor, editor::Tab::Fx);
        }
        if let Some(a) = self.lab.ask.take() {
            // the test hook's job queued at once, its run ending with the queue
            let now = self.lab.hooked();
            match lab::send(a, &mut self.exp, &mut self.ed, now) {
                Ok(true) => self.tab = Tab::Editor,
                Ok(false) if now => self.tab = Tab::Activity,
                Ok(false) => {}
                Err(e) => {
                    eprintln!("x5desk lab: {e}");
                    self.lab.err = Some(e);
                }
            }
        }
        if let Some((p, st)) = self.lib.auto.take() {
            self.tab = Tab::Editor;
            self.ed.auto(&p, st);
        }
        if let Some(p) = self.lib.add.take() {
            self.tab = Tab::Editor;
            if let Err(e) = self.ed.add(&p, None) {
                self.ed.err = Some(e);
            }
        }
        // test hook: the sheet over the editor's timeline once it is set up, else over the first file once it shows
        if self.xsheet.is_some() && !self.exp.sheet_open() {
            if self.tab == Tab::Editor {
                if self.ed.idle() && self.ed.ask.is_none() {
                    self.ed.sheet()
                }
            } else if self.lib.idle()
                && let Some(s) = self.lib.spec()
            {
                self.exp.open(s)
            }
        }
        if let Some((j, tok, now)) = self.ed.ask.take() {
            let r = match export::parse(self.exp.set, &tok) {
                Ok(x) if now => (self.exp.timeline(j, x, None)).map(|_| self.tab = Tab::Activity),
                Ok(x) => {
                    self.exp.open_tl(j, x, None);
                    Ok(())
                }
                Err(e) => Err(e),
            };
            if let Err(e) = r {
                eprintln!("x5desk editor: export: {e}");
                self.ed.err = Some(e);
            }
        }
        if self.exp.sheet_open()
            && let Some(v) = self.xsheet.take()
        {
            self.exp.hook(&v)
        }
        // Export… opens the sheet over this screen; Grab still queues the frame shown at once, its confirmation over
        // the Viewer
        if let Some((s, grab)) = self.lib.ask.take() {
            match grab {
                None => self.exp.open(s),
                Some(p) => {
                    self.exp.source(s);
                    self.lib.grabbing(self.exp.grab(p))
                }
            }
        }
        // `exportfile=`: looked for every 100 ms until it exists; said once the exports wait for it alone
        let gate = (self.exportfile.as_ref()).is_none_or(|(p, _)| p.exists());
        if self.auto.is_some() && !gate {
            if let Some((p, said)) = &mut self.exportfile
                && !*said
                && self.lib.idle()
                && self.lib.spec().is_some()
            {
                *said = true;
                eprintln!("x5desk: exportfile: the exports wait for {}", p.display())
            }
            ctx.request_repaint_after(Duration::from_millis(100))
        }
        if self.auto.is_some()
            && gate
            && self.lib.idle()
            && let Some(s) = self.lib.spec()
            && let Some((ex, fr)) = self.auto.take()
        {
            self.exp.source(s);
            for e in ex {
                if let Err(x) = self.exp.auto(&e) {
                    eprintln!("x5desk: export={e}: {x}");
                }
            }
            for p in fr {
                if let Err(e) = self.exp.grab(p) {
                    eprintln!("x5desk: frame: {e}");
                }
            }
            if self.exportfile.is_some() {
                eprintln!(
                    "x5desk: exportfile: queued, {} running or waiting",
                    self.exp.busy()
                )
            }
            self.tab = Tab::Activity;
        }
        self.live.tick(match self.live.pick {
            live::Pick::Player => self.lib.source(),
            live::Pick::Preview => self.cap.source(capture::Src::Preview),
            live::Pick::Webcam => self.cap.source(capture::Src::Webcam),
        });
        let (cur, hook) = (place(self.tab), self.hook);
        self.last[cur] = self.tab;
        egui::Panel::left("rail")
            .resizable(false)
            .exact_size(76.0)
            .frame(
                egui::Frame::new()
                    .fill(theme::PANEL)
                    .inner_margin(egui::Margin::symmetric(8, 14)),
            )
            .show(ui, |ui| {
                let full = ui.available_height() >= FULL;
                // the test hook's presses of the places, never looked for without it
                let pressed = |p: Place| hook && press::hit(&rail(p));
                ui.spacing_mut().item_spacing.y = 4.0;
                let mut go = None;
                ui.vertical_centered(|ui| {
                    // the menus' popup where no menu bar of the table's is up (macOS's)
                    if !menu::native() {
                        let draw = |ui: &mut egui::Ui, open| logo(ui, full, Some(open));
                        let (s, r) = (&self.menu, &self.recent);
                        let d = (self.popup).show(ui, s, menu::OS, hook, r, draw);
                        self.due.extend(d)
                    } else if full {
                        logo(ui, full, None);
                    }
                    if full {
                        ui.add_space(10.0);
                    }
                    for (i, p) in PLACES.into_iter().enumerate().take(TOP) {
                        if spot(ui, p, i == cur, full, 0) || pressed(p) {
                            go = Some(i)
                        }
                    }
                });
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
                    let b = (self.cap.st.o.battery.as_ref()).or(self.cam.info.battery.as_ref());
                    chip(ui, &self.cam.info, b);
                    ui.add_space(6.0);
                    for (i, p) in PLACES.into_iter().enumerate().skip(TOP).rev() {
                        let n = if p.2[0].0 == Tab::Activity {
                            self.act.busy(&self.exp, &self.cam)
                        } else {
                            0
                        };
                        if spot(ui, p, i == cur, full, n) || pressed(p) {
                            go = Some(i)
                        }
                    }
                });
                if let Some(i) = go {
                    self.tab = self.last[i]
                }
            });
        // the screen under the sheet or a question (the quit question, the unsaved project's while it shows, Stop
        // agents' jobs, the Disconnect question, a start's alert on the GPU) takes no keys (the player's Space and
        // arrows, the Capture place's shutter, the editor's S, K and Delete, typed into the sheet; Escape is the
        // question's)
        let asks = self.quit.is_some()
            || self.unsaved.is_some_and(|q| !q.saving)
            || self.stop.is_some()
            || self.disc.is_some()
            || self.set.alerting();
        let keys = (self.exp.sheet_open() || asks)
            .then(|| ctx.input_mut(|i| std::mem::take(&mut i.events)));
        // the Project popup's New and Open… wait for the unsaved project's answer (its Save As too)
        self.ed.asking = self.unsaved.is_some();
        // what the Camera place draws of agents this pass
        (self.cam.drew_wait, self.cam.drew_del, self.cap.drew) = (None, None, None);
        // what the menus read of the screens as drawn this pass: the shutter, a camera's or Bluetooth's question
        (self.cap.drew_shutter, self.cam.drew_ask) = (None, false);
        egui::CentralPanel::default_margins().show(ui, |ui| {
            match self.tab {
                Tab::Library => match frame.wgpu_render_state() {
                    Some(rs) => self.lib.ui(ui, rs, &mut self.cam),
                    None => {
                        ui.label(t("No wgpu renderer."));
                    }
                },
                Tab::Live => match frame.wgpu_render_state() {
                    Some(rs) => {
                        let player = self.lib.player();
                        let cap = &mut self.cap;
                        self.live.ui(ui, rs, live::Srcs { player, cap });
                        // a source card's place that starts it
                        match self.live.go.take() {
                            Some(live::Pick::Player) => self.tab = Tab::Library,
                            Some(p) => {
                                self.tab = Tab::Camera;
                                self.cap.src = match p {
                                    live::Pick::Webcam => capture::Src::Webcam,
                                    _ => capture::Src::Preview,
                                };
                            }
                            None => {}
                        }
                    }
                    None => {
                        ui.label(t("No wgpu renderer."));
                    }
                },
                Tab::Camera => match frame.wgpu_render_state() {
                    Some(rs) => self.cam.ui(ui, rs, &mut self.cap),
                    None => {
                        ui.label(t("No wgpu renderer."));
                    }
                },
                Tab::Editor => match frame.wgpu_render_state() {
                    Some(rs) => {
                        let media = self.lib.videos();
                        self.ed.ui(ui, rs, &media, &mut self.lab, self.exp.set);
                    }
                    None => {
                        ui.label(t("No wgpu renderer."));
                    }
                },
                Tab::Activity => {
                    if let Some(p) = self.act.ui(ui, &mut self.exp, &mut self.cam) {
                        self.tab = Tab::Library;
                        self.lib.open(&p);
                    }
                }
                Tab::Settings => {
                    let n = ui.ctx().cumulative_pass_nr();
                    self.set.ui(ui, n, &mut self.cam, &mut self.exp)
                }
                Tab::Help => self.help.ui(ui),
            }
        });
        if let Some(e) = keys {
            ctx.input_mut(|i| i.events = e);
        }
        // the menus' shutter press no shutter took (it was not drawn): it lives for its pass alone
        if self.cap.drop_press().is_some() && self.hook {
            eprintln!("x5desk: menu: camera.shutter: not drawn")
        }
        // the editor's New or Open… with changes not saved: the unsaved project's question first
        if let Some(r) = self.ed.replace.take() {
            self.ask_unsaved(r)
        }
        // as drawn (said under the hook): the place shown, Activity's Agents header, the Library's note on a card an
        // agent opened and the Viewer's label on a file an agent opened, the Camera place's wait text and agent's
        // delete, the Capture screen's agent's photo and its preview's pictures (none of it read without the hook)
        if self.hook {
            self.say("tab", Some(format!("{:?}", self.tab).to_lowercase()));
        }
        match self.tab {
            Tab::Activity if self.hook => {
                let h = self.act.head.as_ref().map(|h| h.drew.join(" | "));
                self.say("activity: head", h.filter(|s| !s.is_empty()))
            }
            Tab::Library if self.hook => {
                let n = self.lib.note().map(String::from);
                self.say("library: note", n);
                let l = self.lib.label().map(String::from);
                self.say("library: agent", l);
                let f = self.lib.showing().map(|p| p.display().to_string());
                self.say("library: shows", f);
                let s = (self.lib.searched()).map(|d| ["running", "done"][d as usize].to_string());
                self.say("library: picture search", s)
            }
            Tab::Camera if self.hook => {
                self.say("camera: wait", self.cam.drew_wait.clone());
                self.say("camera: deleting", self.cam.drew_del.clone());
                self.say("capture: agent", self.cap.drew.clone());
                self.say("capture: preview", preview_said(self.cap.pictures()));
            }
            _ => {}
        }
        self.exp.sheet(&ctx);
        // the test hook's choice in the lost GPU alert, once its file exists
        if let Some((p, c)) = &self.lostfile {
            match p.exists() {
                true => {
                    if let Some(g) = &mut self.set.lost {
                        g.auto = Some(*c)
                    }
                    self.lostfile = None
                }
                false => ctx.request_repaint_after(Duration::from_millis(100)),
            }
        }
        if self.set.alert(&ctx) {
            AGAIN.store(true, Relaxed);
            MAY_CLOSE.store(true, Relaxed);
            ctx.send_viewport_cmd(egui::ViewportCommand::Close)
        }
        // what was pressed of agents' parts, their questions (under the quit question)
        self.agents_acts(&ctx);
        // the unsaved project's question (asked by `logic`'s trigger or the editor's New and Open…; hidden while its
        // Save As picks): said under the hook when it first shows and once answered
        if let Some(q) = self.unsaved.as_mut().filter(|q| !q.saving) {
            if !q.shown && self.hook {
                eprintln!("x5desk: unsaved: asked {}", q.route.name())
            }
            q.shown = true;
            let q = *q;
            if let Some(a) = unsaved::show(&ctx, &self.ed.name()) {
                if self.hook {
                    eprintln!("x5desk: unsaved: answered {}", a.name())
                }
                let t = unsaved::answer(&mut self.ed, q, a);
                self.unsaved_then(&ctx, t)
            }
        }
        // the quit question (`App::logic` raised it): its lines said and the hook's next answer given when it first
        // shows, and when Quit when done's wait first shows
        if let Some(w) = self.quit.is_some().then(|| self.work())
            && let Some(q) = &mut self.quit
        {
            let hooked = match q.first(&w) {
                false => None,
                true => {
                    self.qseen.get_or_insert_with(Instant::now);
                    if self.hook {
                        let s = if q.when { "waiting: " } else { "" };
                        eprintln!("x5desk: quit: {s}{}", w.lines().join("; "))
                    }
                    // the wait offers no Quit when done, nor does a question with only live outputs to end
                    let a = self.quitq.first().copied();
                    let a = a.filter(|a| q.offer || *a != quit::Answer::WhenDone);
                    if a.is_some() && self.quitq.len() > 1 {
                        self.quitq.remove(0);
                    }
                    a
                }
            };
            if let Some(a) = quit::show(&ctx, &w, q).or(hooked) {
                self.answer(&ctx, a)
            }
        }
        // whether the project has changes not saved, once a pass after every edit of it (`logic` reads it), and the
        // menus' state with it (the keymap reads it)
        self.modified = self.ed.modified();
        self.menu = self.menu_state(&ctx);
        menu::publish(self.menu);
        // Open Recent's entries, as they changed (an open, Clear Menu, a file gone or back)
        let r = self.recent.iter().map(|r| (r.path.as_path(), r.there));
        if !r.eq(self.lib.recent_files()) {
            self.recent = (self.lib.recent_files())
                .map(|(p, there)| menu::Recent {
                    path: p.to_path_buf(),
                    there,
                })
                .collect();
            menu::publish_recents(&self.recent)
        }
        if self.hook {
            self.say_menus(&ctx);
        }
        #[cfg(target_os = "macos")]
        menu::mac::unsaved(self.modified);
        // macOS: the menu bar's titles in the language Settings (or the hook's `setlang=`) switched to
        #[cfg(target_os = "macos")]
        if l10n::on() != self.lang {
            self.lang = l10n::on();
            menu::mac::retitle()
        }
        // what the user last set in the Export sheet (its folder too) once it closed, and in the editor's sound
        // settings, once a slider's drag is over
        let p = &mut self.set.p;
        if (p.exp, p.ed, &p.dest) != (self.exp.kept, self.ed.last, &self.exp.picked)
            && !ctx.input(|i| i.pointer.any_down())
            && !self.exp.sheet_open()
        {
            (p.exp, p.ed, p.dest) = (self.exp.kept, self.ed.last, self.exp.picked.clone());
            p.save();
        }
        // test hooks
        let maxed = ctx.input(|i| i.viewport().maximized) == Some(true);
        let ready = self.t0.elapsed() >= self.shot.as_ref().map_or(Duration::ZERO, |s| s.after)
            && self.lib.idle()
            && (!matches!(self.tab, Tab::Camera | Tab::Activity | Tab::Library)
                || self.cam.idle()
                || self.hold)
            // the live preview asked for with no camera to come: the Camera place idle and no simulated camera (that
            // looks idle until its worker's first report)
            && self.cap.idle((self.cam.idle() && !self.sim) || self.hold)
            && self.live.idle()
            && (self.tab != Tab::Editor || self.ed.idle())
            && self.ed.ask.is_none()
            && self.auto.is_none()
            && self.lab.idle()
            && self.lib.auto.is_none()
            && self.xsheet.is_none()
            && !self.exp.fading(&ctx)
            && self.exp.over(self.xover)
            && self.act.agents.idle()
            && self.max.is_none_or(|_| maxed)
            // last: presses `xgrab`'s Grab still, the shot then waiting for its confirmation
            && !self.lib.xgrab();
        // an X11 window manager ignores a maximise for a window it has not mapped, and eframe maps it after its first
        // frame (winit sends `with_maximized` before), and a tiling one tiles it again for a window opened later: asked
        // every 250 ms while it is not, 12 times in all (3 s; one without EWMH, or bare Xvfb, never maximises), and the
        // screenshot is taken in a frame it is maximised, or at the size it got once the asks are spent
        if let Some((t, n)) = self.max
            && !maxed
        {
            let now = self.t0.elapsed();
            self.max = match n {
                _ if now < t => self.max,
                0 => {
                    let s = ctx.input(|i| i.content_rect().size() * i.pixels_per_point);
                    eprintln!(
                        "x5desk: not maximised in 3 s; going on at {:.0} × {:.0}",
                        s.x, s.y
                    );
                    None
                }
                _ => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(true));
                    Some((now + Duration::from_millis(250), n - 1))
                }
            };
            if self.max.is_some() {
                ctx.request_repaint_after(Duration::from_millis(50))
            }
        }
        if self.lib.idle() && self.live.idle() && self.grab.is_some() {
            self.live.grab = self.grab.take();
        }
        if let Some(s) = self.min {
            match self.t0.elapsed().as_secs_f64() >= s {
                true => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                    self.min = None;
                }
                false => ctx.request_repaint_after(Duration::from_millis(100)),
            }
        }
        // a player that never settles still ends the run (exports take their time)
        let late = self.t0.elapsed() > Duration::from_secs(120)
            && self.auto.is_none()
            && self.ed.ask.is_none()
            && self.exp.over(self.xover);
        // under `askclose=` the screenshot shows the quit question, faded in; under `shotgate=` it waits for that file
        let shown = (!self.qshot
            || (self.qseen).is_some_and(|t| t.elapsed() >= Duration::from_millis(500)))
            && self.shotgate.as_ref().is_none_or(|p| p.exists());
        match &mut self.shot {
            Some(s) if s.done.load(Relaxed) => {
                MAY_CLOSE.store(true, Relaxed);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close)
            }
            Some(s) if !s.sent && ((ready && shown) || late) => {
                let (p, d) = (s.path.clone(), s.done.clone());
                ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(
                    egui::ScreenshotCallback::new(move |img| {
                        let px: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
                        let (w, h) = (img.size[0] as u32, img.size[1] as u32);
                        match png::write(&p, w, h, &px) {
                            Ok(()) => eprintln!("x5desk: screenshot {w} × {h} → {}", p.display()),
                            Err(e) => eprintln!("x5desk: {}: {e}", p.display()),
                        }
                        d.store(true, Relaxed);
                    }),
                ));
                s.sent = true;
                ctx.request_repaint();
            }
            None if self.exit && (ready || late) => {
                MAY_CLOSE.store(true, Relaxed);
                ctx.send_viewport_cmd(egui::ViewportCommand::Close)
            }
            _ => {}
        }
        if self.shot.is_some() || self.exit {
            ctx.request_repaint_after(Duration::from_millis(20));
        }
        // a name the hook asked to press that no button of this pass took
        press::end();
        // last, holding no lock the workers take (they finish what they submit, then wait for the retry), and in the
        // pass egui paints: a discarded pass drops its shapes before the paint
        if !ctx.will_discard()
            && RACE.swap(false, Relaxed)
            && let Some(mut c) = frame.wgpu_surface_config()
        {
            // egui configures again when the config changes: Some(2) and None (wgpu's default, 2) are the same
            c.desired_maximum_frame_latency = match c.desired_maximum_frame_latency {
                Some(_) => None,
                None => Some(2),
            };
            frame.set_wgpu_surface_config(c);
            let b = BURN.lock().unwrap_or_else(PoisonError::into_inner);
            let w = GATE.write().unwrap_or_else(PoisonError::into_inner);
            HELD.set(Some((b, w)));
            let r = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1.0, 1.0));
            ui.painter()
                .add(egui_wgpu::Callback::new_paint_callback(r, Retry));
        }
    }
}

/// The window's icon (`icon/`), which on macOS is the Dock's: eframe would put egui's logo there without one. A bundle
/// keeps its own (Assets.car, as Finder shows it): eframe leaves the Dock alone given the empty default.
fn icon() -> egui::IconData {
    #[cfg(target_os = "macos")]
    if objc2_foundation::NSBundle::mainBundle()
        .bundleIdentifier()
        .is_some()
    {
        return egui::IconData::default();
    }
    eframe::icon_data::from_png_bytes(include_bytes!("../icon/x5desk.png")).expect("x5desk.png")
}

/// The lost GPU alert's "Try the lost one again": X5Desk starts again once the window closed ([`again`]).
static AGAIN: AtomicBool = AtomicBool::new(false);

/// The arguments X5Desk starts again with: this start's (no `--gpu`: the alert shows only without it), so the file
/// opened at the start opens again, less an old macOS's process serial number. Without the marker the start takes
/// the GPU it would have taken, the lost one: Automatic's or the Settings pick, Automatic after it when its device
/// doesn't open (`--gpu` would end the start instead).
fn again(a: &[OsString]) -> Vec<OsString> {
    (a.iter())
        .filter(|x| !x.as_encoded_bytes().starts_with(b"-psn_"))
        .cloned()
        .collect()
}

/// Takes `--gpu <which>` (or `--gpu=<which>`, as the MCP's flags) out of `a`: the last one's value.
fn gpu_flag(a: &mut Vec<OsString>) -> Result<Option<String>, String> {
    let (mut w, mut i) = (None, 0);
    while i < a.len() {
        let Some(r) = mcp::cli::value(a, i, "--gpu") else {
            i += 1;
            continue;
        };
        let (v, n) = r?;
        w = Some(v.into_string().map_err(|_| "--gpu: not text")?);
        a.drain(i..i + n);
    }
    match w {
        Some(v) if v.is_empty() => Err("--gpu needs a value".into()),
        w => Ok(w),
    }
}

/// How the window is started, for `--help` and after a wrong option.
const USAGE: &str = "\
usage: x5desk [--gpu <number or part of the name>] [--] [<recording, project or folder>]
       x5desk --gpu list             the GPUs, with what they decode and encode
       x5desk --x6-status [--watch]  an Insta360 X6's status over USB
       x5desk mcp --help             the MCP server for AI agents";

/// What the window's arguments ask for.
#[derive(Debug, PartialEq)]
enum Args {
    /// Open the window, with this file.
    Open(Option<PathBuf>),
    Help,
}

/// The window's arguments, `--gpu` and the other modes taken out: the first file, and no option but `--help`; behind
/// `--` everything is a file.
fn window_args(a: &[OsString]) -> Result<Args, String> {
    let (mut file, mut i, mut files) = (None, 0, false);
    while let Some(x) = a.get(i) {
        i += 1;
        let b = x.as_encoded_bytes();
        if files || !b.starts_with(b"-") {
            file.get_or_insert_with(|| PathBuf::from(x));
        } else if b == b"--" {
            files = true
        } else if b == b"--help" || b == b"-h" {
            return Ok(Args::Help);
        } else if cfg!(target_os = "macos") && b.starts_with(b"-psn_") {
            // an old macOS launching the bundle passes its process serial number
        } else if cfg!(target_os = "macos") && (b.starts_with(b"-Apple") || b.starts_with(b"-NS")) {
            // a preference for this start, which AppKit reads itself, and its value
            i += 1
        } else {
            return Err(format!("unknown option {}", x.to_string_lossy()));
        }
    }
    Ok(Args::Open(file))
}

fn main() -> eframe::Result {
    let mut args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|a| a == "--x6-status") {
        std::process::exit(x6_status::run(&args[1..]));
    }
    // the window's and the MCP server's: every `video::Gpu` of the process, the MCP's `gpu-check` child's too
    let flag = match gpu_flag(&mut args) {
        Ok(Some(w)) if w == "list" => {
            println!("{}", video::gpus());
            std::process::exit(0)
        }
        Ok(w) => w,
        Err(e) => {
            eprintln!("x5desk: {e}");
            std::process::exit(2)
        }
    };
    // the test hook's failed device of the first adapter: the window's, the MCP server's, its `gpu-check` child's
    if std::env::var("X5DESK_TEST").is_ok_and(|t| t.split(',').any(|w| w.trim() == "gpu-open-fail"))
    {
        video::FAIL.store(true, Relaxed)
    }
    // `x5desk mcp …`: the MCP server, before anything here runs or prints (its stdout is the protocol's)
    if args.first().is_some_and(|a| a == "mcp") {
        if let Some(w) = flag {
            _ = video::PICK.set(w)
        }
        let r: Arc<dyn mcp::render::Render> = export::agent::Agent::headless();
        let b = mcp::render::Backend { render: Some(r) };
        let code = mcp::main(args.split_off(1), b);
        // a lane still in the driver: no atexit, no driver teardown (the stdout writer is done by now)
        if export::agent::busy() {
            eprintln!("x5desk mcp: ending with a GPU thread in the driver: without its teardown");
            // SAFETY: _exit(2) only ends the process; stderr is unbuffered, the log written line by line
            unsafe { libc::_exit(code) }
        }
        std::process::exit(code)
    }
    let file = match window_args(&args) {
        Ok(Args::Open(f)) => f,
        Ok(Args::Help) => {
            println!("{USAGE}");
            std::process::exit(0)
        }
        Err(e) => {
            eprintln!("x5desk: {e}\n{USAGE}");
            std::process::exit(2)
        }
    };
    // what the window inherited (an AppImage runtime's keepalive pipe), before it opens anything: its children keep
    // that, nothing else of the window's (`child::stdio_only`)
    child::inherit();
    // before AppKit starts: the launch's files come as it does; the menu bar's Edit extras and window tabbing off
    #[cfg(target_os = "macos")]
    {
        finder::watch();
        menu::mac::prepare()
    }
    let test = std::env::var("X5DESK_TEST").ok().map(|s| Test::parse(&s));
    // under the hook a plain Quit's handler says what it did to show the window
    #[cfg(target_os = "macos")]
    finder::HOOK.store(test.is_some(), Relaxed);
    if let Some(p) = test.as_ref().and_then(|t| t.reveal.as_deref())
        && let Err(e) = export::reveal(p)
    {
        eprintln!("x5desk: {e}")
    }
    // the window's GPU: `--gpu`'s, else the one picked in Settings (the test hook's in `prefs=`'s file). An MCP host's
    // is `--gpu`'s alone: the pick lists the adapters, which loads the drivers, and a host loads none before its
    // child's self-test
    if let Some(w) = &flag {
        _ = settings::FLAG.set(w.clone())
    }
    let f = match &test {
        Some(t) => t.prefs.clone(),
        None => settings::file(),
    };
    // a GPU lost last time (`gpu::Lost`, beside the settings file): without --gpu, asked about before the start takes
    // it, the adapters listed only then
    let mark = f.as_deref().map(gpu::Lost::file);
    let lost = (mark.as_deref().filter(|_| flag.is_none())).and_then(|m| {
        let l = gpu::Lost::read(m)?;
        let pick = settings::picked(f.as_deref());
        let ask = gpu::ask(&l, pick.as_deref(), &video::infos());
        let s = match ask {
            gpu::Ask::Other { here: true } => "on another GPU until the alert's choice",
            gpu::Ask::Other { here: false } => "it is not here now; the alert says so",
            gpu::Ask::Only => "the only GPU, on it again; Settings says so this time",
            gpu::Ask::No => "not the GPU this start takes",
        };
        eprintln!("x5desk: the {} was lost last time ({}): {s}", l.name, l.why);
        // nothing to decide: the next start says nothing of this loss
        if ask == gpu::Ask::Only
            && let Err(e) = std::fs::remove_file(m)
        {
            eprintln!("x5desk: {}: {e}", m.display())
        }
        Some(settings::Gone::new(l, ask, m.into()))
    });
    let avoid = (lost.as_ref())
        .filter(|l| matches!(l.ask, gpu::Ask::Other { .. }))
        .map(|l| l.l.clone());
    if let Some((w, prefer)) = settings::pick(flag, f.as_deref(), video::names) {
        video::PREFER.store(prefer, Relaxed);
        _ = video::PICK.set(w)
    }
    // the GPU check on the adapter this start takes, in a child, awaited before its device opens
    // not on Windows: its decode and encode checks aren't wired to the FFmpeg backend yet
    let ck = (!cfg!(windows)).then(|| export::agent::Check::start(avoid.as_ref()));
    // burn's device measurements and autotune results; the test hook's runs share a dir of their own (warm too)
    let cc = match test {
        Some(_) => mine(
            std::env::var_os("XDG_RUNTIME_DIR")
                .map_or_else(std::env::temp_dir, PathBuf::from)
                .join("x5desk-cubecl"),
        ),
        None => xdg("XDG_CACHE_HOME", ".cache").map(|d| d.join("x5desk/cubecl")),
    };
    // cubecl's handler panics on the surface race: burn attaches first, so ours replaces it for good (RAFT and the
    // trackers reuse the attachment)
    let p = gpu::Policy::Panic(mark);
    let take = |i: &wgpu::AdapterInfo| avoid.as_ref().is_none_or(|l| !l.is(i));
    let (g, a) = gpu::open(cc.as_deref(), p, true, take, ck.as_ref()).unwrap_or_else(|e| {
        eprintln!("x5desk: {e}");
        std::process::exit(1)
    });
    let name = g.adapter.get_info().name;
    match (&g.passed_over, video::PICK.get()) {
        _ if avoid.is_some() => eprintln!("x5desk: on {name}, not on the GPU lost last time"),
        (Some(w), Some(_)) => eprintln!(
            "x5desk: the GPU picked in Settings did not come up: on {name} instead (Automatic); passed over {w}"
        ),
        (Some(w), _) => eprintln!("x5desk: on {name}; passed over {w}"),
        (_, Some(w)) => eprintln!("x5desk: on {name}, the GPU picked ({w})"),
        _ => {}
    }
    if let Err(e) = a {
        eprintln!("x5desk: {e}");
    }
    let setup = egui_wgpu::WgpuSetupExisting {
        instance: g.instance.clone(),
        adapter: g.adapter.clone(),
        device: g.device.clone(),
        queue: g.queue.clone(),
    };
    let opts = eframe::NativeOptions {
        renderer: eframe::Renderer::Wgpu,
        wgpu_options: egui_wgpu::WgpuConfiguration {
            wgpu_setup: egui_wgpu::WgpuSetup::Existing(setup),
            surface: egui_wgpu::SurfaceConfig {
                present_mode: match test.as_ref().is_some_and(|t| t.novsync) {
                    true => wgpu::PresentMode::AutoNoVsync,
                    false => wgpu::PresentMode::AutoVsync,
                },
                desired_maximum_frame_latency: Some(2),
            },
            ..Default::default()
        },
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1600.0, 900.0])
            .with_title("X5Desk")
            .with_app_id("x5desk")
            .with_icon(icon())
            .with_drag_and_drop(true),
        // video pixels as decoded
        dithering: false,
        ..Default::default()
    };
    _ = RUN.set((args, test.is_some()));
    // a panic on the window's thread (its policy on an uncaptured error, egui's renderer on a lost device) unwinds out
    // of run_native, the screens dropped on the way: the exit waits as after a close, then the panic goes on
    eprintln!("x5desk: GPU ready; starting native window");
    let r = catch_unwind(AssertUnwindSafe(|| {
        eframe::run_native(
            "x5desk",
            opts,
            Box::new(move |cc| {
                let started = Instant::now();
                eprintln!("x5desk: native window created; building interface");
                let app = App::new(cc, g, file, test, lost);
                eprintln!("x5desk: interface initialized in {:.1}s", started.elapsed().as_secs_f32());
                Ok(Box::new(app))
            }),
        )
    }));
    eprintln!("x5desk: native window loop returned");
    // the threads that own GPU state drop it before main returns (the device itself goes with the process: burn's
    // attachment holds it)
    watch(Duration::ZERO);
    gpu::settle();
    if ENDED.swap(true, Relaxed) {
        // the watch ends the process
        loop {
            std::thread::park()
        }
    }
    let r = r.unwrap_or_else(|p| std::panic::resume_unwind(p));
    restart();
    r
}

/// How long the exit waits, from the window's close, for the threads that own GPU state to drop it ([`watch`]).
const ENDING: Duration = Duration::from_secs(5);
/// The exit is past its wait, or the watch ends the process: whichever comes first.
static ENDED: AtomicBool = AtomicBool::new(false);
/// This start's arguments and whether it is a test-hook run, for [`restart`].
static RUN: OnceLock<(Vec<OsString>, bool)> = OnceLock::new();

/// Bounds the exit, from the first call on: the window's close (`App::on_exit`), else `run_native`'s return. A
/// thread stuck in the driver (a lost or hung device) would hold the exit's wait (`gpu::settle`), and the joins in the
/// screens' drops, up for good: [`ENDING`] (and `more`: the agents' host's bound while the window hosts) later the
/// process ends with `_exit` instead, which runs no exit handlers, so nothing unloads the driver under that thread
/// (the kernel ends it with the rest), after starting again if the alert asked for it ([`restart`]: `exec` runs none
/// either).
fn watch(more: Duration) {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let r = std::thread::Builder::new()
            .name("exit watch".into())
            .spawn(move || {
                std::thread::sleep(ENDING + more);
                if ENDED.swap(true, Relaxed) {
                    return;
                }
                let l = gpu::live();
                eprintln!(
                    "x5desk: {} s after the window closed its teardown still runs ({}): ending at once, without \
                     the exit handlers",
                    (ENDING + more).as_secs(),
                    match l.is_empty() {
                        true => "the window's thread, or burn's queue".into(),
                        false => l.join(", "),
                    }
                );
                restart();
                // SAFETY: _exit(2) only ends the process; stderr is unbuffered, stdout flushes each line
                unsafe { libc::_exit(1) }
            });
        if let Err(e) = r {
            eprintln!("x5desk: the exit's watch: {e}")
        }
    });
}

/// Starts X5Desk again if the lost GPU alert asked for it ([`AGAIN`]): `exec` replaces this process (the test hook's
/// run says what it would start instead).
fn restart() {
    let Some((args, hook)) = RUN.get().filter(|_| AGAIN.load(Relaxed)) else {
        return;
    };
    let mut c =
        std::process::Command::new(std::env::current_exe().unwrap_or_else(|_| "x5desk".into()));
    // the new image gets no socket another thread was making just then (the endpoint's listener)
    child::stdio_only(&mut c).args(again(args));
    match hook {
        true => eprintln!("x5desk: lost=again: would start {c:?}"),
        #[cfg(unix)]
        false => eprintln!(
            "x5desk: starting again: {}",
            std::os::unix::process::CommandExt::exec(&mut c)
        ),
        #[cfg(not(unix))]
        false => eprintln!("x5desk: starting again: {:?}", c.spawn().map(drop)),
    }
}

#[cfg(test)]
mod tests {
    use wgpu::wgc::{error::ContextError, present::ConfigureSurfaceError};

    /// Files dropped on the Edit place go onto its timeline, elsewhere the first opens in the Library; what Finder
    /// asked to open always opens in the Library (it used to be a drop onto the timeline on the Edit place).
    #[test]
    fn route() {
        use super::{Tab, route};
        use std::path::PathBuf;
        let (a, b) = (vec![PathBuf::from("a.insv")], vec![PathBuf::from("b.insp")]);
        let none: Vec<PathBuf> = vec![];
        assert_eq!(route(Tab::Editor, &a, &none), (&a[..], None));
        assert_eq!(route(Tab::Library, &a, &none), (&[][..], a.first()));
        assert_eq!(route(Tab::Editor, &none, &b), (&[][..], b.first()));
        assert_eq!(route(Tab::Live, &none, &b), (&[][..], b.first()));
        assert_eq!(route(Tab::Editor, &a, &b), (&a[..], b.first()));
    }

    /// Settings' AI agents' line as the window settles it (`App::new`, `App::update`): its hosting's state while it
    /// hosts; else why not: its host's start failed, or its endpoint did (as `App::new` words it); no line with neither
    /// (under the hook without an endpoint).
    #[cfg(unix)]
    #[test]
    fn agents_line() {
        use super::{hosted, hosts_line, settings};
        use mcp::window::HostSt;
        let line = |(h, why): (Option<HostSt>, Option<String>)| hosts_line(h, why.as_deref());
        let st = HostSt::Hosting { clients: 1 };
        assert_eq!(
            line(hosted(Some(Ok(st.clone())), None)),
            Some(settings::hosts(&st))
        );
        let start = "X5Desk's window's agents' host: Resource temporarily unavailable";
        assert_eq!(
            line(hosted(Some(Err(start.into())), None)).map(|h| (h.text, h.bad)),
            Some((format!("This window hosts no agents: {start}"), true))
        );
        let ep = "the agents' endpoint: no home for the endpoint (HOME not set)";
        assert_eq!(
            line(hosted::<HostSt>(None, Some(ep.into()))).map(|h| (h.text, h.bad)),
            Some((format!("This window hosts no agents: {ep}"), true))
        );
        assert_eq!(line(hosted::<HostSt>(None, None)), None);
    }

    #[test]
    fn capture_tokens() {
        let t = super::Test::parse(
            "replay=/r/live.h264,capture,view=equirect,yaw=90,cstats=30,src=preview",
        );
        let h = t.cap.unwrap();
        assert_eq!(
            t.replay.as_deref(),
            Some(std::path::Path::new("/r/live.h264"))
        );
        let sphere = super::player::Eye::of(super::player::Look::Equirect);
        assert_eq!(
            (h.on, h.eye, h.yaw, h.stats),
            (true, Some(sphere), Some(90.0), Some(30.0))
        );
        assert_eq!(t.out.pick, super::live::Pick::Preview);
    }

    #[test]
    fn test_tokens() {
        let t = super::Test::parse("seek=300,stab=direction,smooth=1.5");
        assert_eq!(
            (t.seek, t.stab, t.smooth),
            (Some(300), Some(Some(stab::Lock::Direction)), Some(1.5))
        );
        assert_eq!(super::Test::parse("stab=off").stab, Some(None));
        assert_eq!(super::Test::parse("play").stab, None);
        // Syphon and its names' suffix (macOS); where the OBS source is served (macOS: a hook run's own name unless
        // `obsaddr=`, `live::obs_sock`)
        let o = super::Test::parse("live,syphon,syname=7").out;
        assert!(o.sy && !o.obs && o.syname.as_deref() == Some("7"));
        let o = super::Test::parse("live,obs").out;
        assert!(o.obs && !o.sy && o.syname.is_none() && o.sock.is_none());
        let o = super::Test::parse("live,obs,obsaddr=x").out;
        assert_eq!(o.sock.as_deref(), Some(std::path::Path::new("x")));
        let cycle = |v| super::Test::parse(v).out.cycle;
        assert_eq!(
            cycle("live,lcycle=20/30.5"),
            Some([20.0, 30.5, f64::INFINITY])
        );
        assert_eq!(cycle("live,lcycle=20/30.5/40"), Some([20.0, 30.5, 40.0]));
        assert_eq!(cycle("live,lcycle=20"), None);
        assert_eq!(cycle("live,lcycle=20/x"), None);
        assert_eq!(cycle("live,lcycle=1/2/3/4"), None);
        let ble = |v| super::Test::parse(v).ble;
        assert_eq!((ble("ble=sim"), ble("ble=x")), (true, false));
        // the album is the Library's: `camera` and `camera=album` start there, on the bus; `lib=` follows none
        use super::{camera::Pane, library::Src};
        let cam = |v| {
            let t = super::Test::parse(v);
            (t.usb, t.lib, t.camera)
        };
        assert_eq!(cam("camera"), (true, Some(Src::Album), None));
        assert_eq!(cam("camera=album"), (true, Some(Src::Album), None));
        assert_eq!(cam("camera=downloads"), (true, None, Some(Pane::Downloads)));
        // the downloads are Activity's, in its one list; every place is one screen
        use super::{PLACES, Tab, place};
        assert!(PLACES.iter().all(|p| p.2.len() == 1));
        assert_eq!(PLACES[place(Tab::Activity)].0, "Activity");
        let act = |v| {
            let t = super::Test::parse(v);
            (t.act, t.agents, t.acancel)
        };
        use super::activity::Kind;
        assert_eq!(act("activity"), (Some(None), None, false));
        assert_eq!(
            act("activity=agents,agents=/a,acancel"),
            (Some(Some(Kind::Agent)), Some("/a".into()), true)
        );
        assert_eq!(act("activity=downloads").0, Some(Some(Kind::Download)));
        assert_eq!(cam("lib=new"), (false, Some(Src::New), None));
        let t = super::Test::parse("pick=VID_1,find=a dog,tag=city");
        assert_eq!(
            (t.pick, t.find, t.tag),
            (
                Some("VID_1".into()),
                Some("a dog".into()),
                Some("city".into())
            )
        );
    }

    /// A hook run reaches a real camera only with `realcam`: without it no path does (the USB bus, a connect over USB
    /// or Wi-Fi, Bluetooth's adapter, Webcam Mode's UVC device), and what the tokens asked for is said; with it they
    /// are as before, the bus followed where the screens use the camera. The fakes stand in either way. A run without
    /// the hook reaches all of it.
    #[test]
    fn real_camera() {
        use super::{Test, reach};
        let bus = "the USB bus is not followed (replay= simulates the X5; realcam follows it)";
        let bt = "no Bluetooth adapter (ble=sim simulates one; realcam opens the real one)";
        let uvc =
            "Webcam Mode opens no UVC device (webcam=<file> replays a capture; realcam opens it)";
        for (s, usb, said) in [
            ("camera", true, vec![bus]),
            ("camera=album", true, vec![bus]),
            (
                "camera=downloads,dl=/DCIM/Camera01/VID_1_00_627.insv",
                true,
                vec![bus],
            ),
            ("camera=settings", true, vec![bus]),
            ("camera=wireless", true, vec![bus, bt]),
            ("camera=wireless,ble=sim", true, vec![bus]),
            ("ble=sim", false, vec![]),
            ("capture,cmode=PHOTO_SINGLE,crec", true, vec![bus]),
            ("live,src=preview,obs", true, vec![bus]),
            ("webcam", false, vec![uvc]),
            ("webcam=1920,src=webcam", false, vec![uvc]),
            ("webcam=/r/x5.mjpg", false, vec![]),
            ("lib=album", false, vec![]),
            ("lib=new,find=a dog", false, vec![]),
            ("mount=/m,import", false, vec![]),
            ("dl=/DCIM/Camera01/VID_1_00_627.insv", false, vec![]),
            ("play,export=flat1080", false, vec![]),
        ] {
            let t = Test::parse(s);
            assert_eq!(
                (reach(Some(&t)), t.unreal(false)),
                ((false, false), said),
                "{s}"
            );
            let t = Test::parse(&format!("{s},realcam"));
            let r = (reach(Some(&t)), t.unreal(false));
            assert_eq!(r, ((usb, true), vec![]), "{s},realcam");
        }
        // `replay=`'s camera stands in for the bus, when it opened
        let t = Test::parse("replay=/r/live.h264,camera=wireless");
        assert_eq!(
            (reach(Some(&t)), t.unreal(true)),
            ((false, false), vec![bt])
        );
        assert_eq!(t.unreal(false), [bus, bt]);
        assert_eq!(reach(None), (true, true));
    }

    /// The hook's line on the Capture screen's live preview (`capture: preview`, the window test's real-X5 run reads
    /// it): the pictures shown in steps of 150, so it changes (and is said again) every few seconds while the preview
    /// runs, not each picture; nothing without a preview.
    #[test]
    fn preview_line() {
        use super::preview_said;
        assert_eq!(preview_said(None), None);
        let s = |n| preview_said(Some(n)).unwrap();
        assert_eq!([s(0), s(149)], ["0 pictures shown"; 2]);
        assert_eq!([s(150), s(299)], ["150 pictures shown"; 2]);
        assert_eq!(s(4501), "4500 pictures shown");
    }

    /// Where a run looks for mounted cards: outside the hook and with `realcam` the mount table too (the X5 in U-disk
    /// mode, a card in a reader, as without the hook), else the `mount=` directories alone, or nowhere.
    #[test]
    fn mount_table() {
        use super::{Test, disks, reach};
        let table = cam::disk::Watch::new(vec![]).info;
        let w = |s: Option<&str>| {
            let t = s.map(Test::parse);
            let m = t.as_ref().map_or(vec![], |t| t.mount.clone());
            disks(reach(t.as_ref()).1, m).map(|w| (w.info == table, w.fake))
        };
        let m = vec![std::path::PathBuf::from("/m")];
        assert_eq!(w(None), Some((true, vec![])));
        assert_eq!(w(Some("realcam")), Some((true, vec![])));
        assert_eq!(
            w(Some("lib=card,realcam,mount=/m")),
            Some((true, m.clone()))
        );
        assert_eq!(w(Some("mount=/m,import")), Some((false, m)));
        assert_eq!(w(Some("replay=/r/live.h264,camera")), None);
        assert_eq!(w(Some("lib=card")), None);
    }

    /// "Try the lost one again" starts X5Desk with this start's arguments, the file opened at the start among them,
    /// less an old macOS's process serial number: no `--gpu` (the alert shows only without it).
    #[test]
    fn restart_args() {
        let a = |s: &[&str]| s.iter().map(std::ffi::OsString::from).collect::<Vec<_>>();
        assert_eq!(
            super::again(&a(&["/v/VID_1_00_627.insv"])),
            a(&["/v/VID_1_00_627.insv"])
        );
        assert_eq!(
            super::again(&a(&["-psn_0_1234567", "/v/a b.insv"])),
            a(&["/v/a b.insv"])
        );
        assert_eq!(super::again(&[]), a(&[]));
        let t = super::Test::parse("gpu-lose=2.5,lost=always");
        assert_eq!(
            (t.lose, t.lost),
            (Some(2.5), Some(super::settings::Choice::Always))
        );
        assert_eq!(super::Test::parse("gpu-lose").lose, Some(3.0));
        let t = super::Test::parse("lost=again,lostfile=/t/go");
        assert_eq!(t.lostfile.as_deref(), Some(std::path::Path::new("/t/go")));
        // the GPU check alert's: no Try again
        let c = |s| super::Test::parse(s).check;
        let k = super::settings::Choice::Keep;
        assert_eq!((c("check=keep"), c("check=again")), (Some(k), None));
        let t = super::Test::parse("export=flat1080,exportfile=/t/x");
        assert_eq!(t.exportfile.as_deref(), Some(std::path::Path::new("/t/x")));
        assert_eq!(t.export, ["flat1080"]);
        #[cfg(target_os = "macos")]
        assert!(super::Test::parse("aequit=/t/q,norestore").norestore && !t.norestore);
        let p = super::Test::parse("askclose=/t/a,pedit=/t/e").pedit;
        assert_eq!(
            (p.as_deref(), t.pedit),
            (Some(std::path::Path::new("/t/e")), None)
        );
        // the menus' hooks
        let m = super::Test::parse("menu=/t/m,menudump=/t/d,keys=/t/k,menubar=off");
        let p = |s| Some(std::path::PathBuf::from(s));
        assert_eq!(
            (m.menu, m.menudump, m.keys, m.nobar),
            (p("/t/m"), p("/t/d"), p("/t/k"), true)
        );
        assert!(!super::Test::parse("menubar=on").nobar && !t.nobar);
    }

    /// `acancel` cancels each agent's job that runs, `acancel=<file>` only while that file exists.
    #[test]
    fn acancel_file() {
        let t = super::Test::parse("acancel");
        assert_eq!((t.acancel, t.agate), (true, None));
        let t = super::Test::parse("activity=agents,acancel=/t/go");
        assert_eq!((t.acancel, t.agate), (true, Some("/t/go".into())));
        assert_eq!(super::Test::parse("activity").agate, None);
    }

    /// What the window's agents' host reads of it: the session is the window's while its live preview runs, the
    /// Camera place shows or an output runs on the preview, each alone, and not for an encoder alone; it encodes its
    /// RTMP stream before its user's export, and nothing when neither runs.
    #[cfg(unix)]
    #[test]
    fn host_reads() {
        use std::sync::{Mutex, atomic::AtomicBool};
        let (tap, shown) = (cam::camera::Taps::default(), AtomicBool::new(false));
        assert!(!super::uses(&tap, &shown, (false, false)));
        assert!(
            !super::uses(&tap, &shown, (true, false)),
            "an encoder alone"
        );
        assert!(
            super::uses(&tap, &shown, (false, true)),
            "an output on the preview"
        );
        shown.store(true, super::Relaxed);
        assert!(
            super::uses(&tap, &shown, (false, false)),
            "the Camera place"
        );
        shown.store(false, super::Relaxed);
        let (tx, _rx) = std::sync::mpsc::sync_channel(1);
        tap.lock().unwrap().frames = Some(tx);
        assert!(
            super::uses(&tap, &shown, (false, false)),
            "the live preview"
        );
        let run = Mutex::new(None);
        assert_eq!(super::encoding((false, true), &run), None);
        *run.lock().unwrap() = Some("a.insv: Flat 1080p H.264".to_string());
        assert_eq!(
            super::encoding((false, false), &run).as_deref(),
            Some("its user's export a.insv: Flat 1080p H.264")
        );
        assert_eq!(
            super::encoding((true, false), &run).as_deref(),
            Some("its live stream (RTMP)")
        );
    }

    /// The agents' render worker's GPU: the window's pick while the window runs on it; none without one, or after it
    /// failed to open.
    #[cfg(unix)]
    #[test]
    fn worker_gpu() {
        let p = "Apple M2 Max".to_string();
        assert_eq!(super::worker_gpu(Some(&p), false), Some(p.clone()));
        assert_eq!(super::worker_gpu(Some(&p), true), None);
        assert_eq!(super::worker_gpu(None, false), None);
        assert_eq!(super::worker_gpu(None, true), None);
    }

    /// The agents' render worker: `x5desk mcp render-worker`, on the window's pick when it has one.
    #[cfg(unix)]
    #[test]
    fn worker_cmd() {
        let args = |c: &std::process::Command| {
            (c.get_args().map(|a| a.to_string_lossy().into_owned())).collect::<Vec<_>>()
        };
        let x = std::path::Path::new("/opt/x5desk");
        let c = super::worker_cmd(x, None);
        assert_eq!(c.get_program(), x.as_os_str());
        assert_eq!(args(&c), ["mcp", "render-worker"]);
        let c = super::worker_cmd(x, Some("Apple M2 Max"));
        assert_eq!(args(&c), ["mcp", "render-worker", "--gpu=Apple M2 Max"]);
    }

    /// The window's policy on a device: an error on a healthy one is a bug, no loss remembered; the device-lost
    /// callback remembers a loss (`Device::destroy`'s runs in a poll), and so does an error that comes first (the
    /// policy polls, the callback runs in it), once. On the GPU the app runs on.
    #[test]
    fn lost_device() {
        use std::sync::{Arc, atomic::AtomicBool};
        let d = std::env::var_os("X5_FIXTURES")
            .map_or_else(std::env::temp_dir, std::path::PathBuf::from)
            .join(format!("x5desk-lostdev-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let err = || wgpu::Error::Validation {
            source: Box::new(std::fmt::Error),
            description: "a test's".into(),
        };
        // the policy: a bug's error panics, nothing written; the callback writes the marker
        let (f, g) = (d.join("gpu-lost"), video::Gpu::new().unwrap());
        let i = g.adapter.get_info();
        super::errors(&g.device, Some((f.clone(), i.clone())));
        let bug = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            g.device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size: 3,
                usage: wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: true,
            })
        }));
        assert!(bug.is_err() && !f.exists(), "a bug's error");
        g.device.destroy();
        g.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        let l = super::gpu::Lost::read(&f).unwrap();
        assert!(
            l.is(&i) && l.why.starts_with("device-lost callback, Destroyed"),
            "{l:?}"
        );
        // an error before the callback ran: the policy's poll runs it
        let (f, g) = (d.join("first"), video::Gpu::new().unwrap());
        let m = Arc::new((
            Some((f.clone(), g.adapter.get_info())),
            AtomicBool::new(false),
        ));
        let n = m.clone();
        g.device
            .set_device_lost_callback(move |r, s| super::gone(&n, &format!("{r:?}: {s}")));
        super::fault(&err(), &g.device, &m);
        assert!(!f.exists(), "a healthy device's error");
        g.device.destroy();
        super::fault(&err(), &g.device, &m);
        assert_eq!(
            super::gpu::Lost::read(&f).map(|l| l.why),
            Some("Destroyed: ".into())
        );
        std::fs::remove_file(&f).unwrap();
        super::gone(&m, "again");
        assert!(!f.exists(), "once");
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// `--gpu` taken out of the arguments wherever it is, as `--gpu v` or `--gpu=v` (the last one counts), the rest left
    /// as it was; one without a value is an error.
    #[test]
    fn gpu_flag() {
        let f = |s: &str| {
            let mut a: Vec<_> = s.split_whitespace().map(std::ffi::OsString::from).collect();
            let w = super::gpu_flag(&mut a)?;
            let rest: Vec<_> = a.iter().map(|x| x.to_str().unwrap()).collect();
            Ok::<_, String>((w, rest.join(" ")))
        };
        let ok = |w: Option<&str>, r: &str| Ok((w.map(String::from), r.to_string()));
        assert_eq!(f("--gpu radeon a.insv"), ok(Some("radeon"), "a.insv"));
        assert_eq!(f("a.insv --gpu=1"), ok(Some("1"), "a.insv"));
        assert_eq!(
            f("mcp --sim --gpu=4090 --tiers read"),
            ok(Some("4090"), "mcp --sim --tiers read")
        );
        assert_eq!(
            f("mcp gpu-check --gpu 0 --gpu list"),
            ok(Some("list"), "mcp gpu-check")
        );
        assert_eq!(f("mcp"), ok(None, "mcp"));
        for bad in ["--gpu", "a.insv --gpu", "--gpu="] {
            assert!(f(bad).is_err(), "{bad}");
        }
    }

    /// The window opens a file or nothing: an option it doesn't know is an error, not a file of that name, so no typo
    /// or `--help` opens the app. `--` lets a file's name start with a dash; macOS's own arguments pass.
    #[test]
    fn window_args() {
        let f = |s: &str| {
            let a: Vec<_> = s.split_whitespace().map(std::ffi::OsString::from).collect();
            super::window_args(&a)
        };
        let open = |f: Option<&str>| Ok(super::Args::Open(f.map(Into::into)));
        assert_eq!(f(""), open(None));
        assert_eq!(f("a.insv"), open(Some("a.insv")));
        assert_eq!(f("a.insv b.insv"), open(Some("a.insv")));
        assert_eq!(f("--"), open(None));
        assert_eq!(f("-- -a.insv"), open(Some("-a.insv")));
        for h in ["--help", "-h", "a.insv --help"] {
            assert_eq!(f(h), Ok(super::Args::Help), "{h}");
        }
        for bad in ["--version", "-x", "--gpus", "a.insv --play", "-"] {
            let o = bad.split_whitespace().last().unwrap();
            assert_eq!(f(bad), Err(format!("unknown option {o}")), "{bad}");
        }
        // Launch Services' process serial number, and a preference as AppKit and `open --args` pass it
        let mac = ["-psn_0_12345", "-ApplePersistenceIgnoreState YES"];
        for m in mac {
            let ok = cfg!(target_os = "macos");
            assert_eq!(f(m) == open(None), ok, "{m}");
            assert_eq!(f(&format!("{m} a.insv")) == open(Some("a.insv")), ok, "{m}");
        }
    }

    /// The places switch from the keyboard as the side panel's tabs did: Tab moves the focus from place to place, Enter
    /// or Space picks the focused one.
    #[test]
    fn rail_keys() {
        let ctx = eframe::egui::Context::default();
        let frame = |k: Option<eframe::egui::Key>| {
            let events = k.map_or(vec![], |key| {
                vec![eframe::egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: Default::default(),
                }]
            });
            let raw = eframe::egui::RawInput {
                events,
                ..Default::default()
            };
            let mut got = [false; 3];
            let mut out = ctx.run_ui(raw, |ui| {
                for (i, g) in got.iter_mut().enumerate() {
                    *g = super::spot(ui, super::PLACES[i], i == 0, true, 0)
                }
            });
            // no renderer takes the font atlas
            out.textures_delta.clear();
            got
        };
        use eframe::egui::Key::{Enter, Space, Tab};
        assert_eq!(frame(None), [false; 3]);
        frame(Some(Tab));
        frame(Some(Tab));
        assert_eq!(frame(Some(Enter)), [false, true, false]);
        frame(Some(Tab));
        assert_eq!(frame(Some(Space)), [false, false, true]);
    }

    /// The logo as the menus' button (Linux, Windows): the rail's first Tab stop, before the places; Enter opens its
    /// popup, ↓ goes to the first entry, Escape closes it and the logo has the focus again in the next pass. For screen
    /// readers: a button "Menu" with a popup menu, expanded while open; the entries are menu items, the places radio
    /// items with the current one checked, each key in the shortcut property and not in the name. Where the bar is up
    /// (macOS) the logo takes no Tab: the first is the first place.
    #[test]
    fn logo_keys() {
        use super::{Tab, menu};
        use eframe::egui::{self, Event, Key as K, Role, accesskit};
        let _q = (super::press::TESTS.lock()).unwrap_or_else(std::sync::PoisonError::into_inner);
        let s = menu::State {
            tab: Tab::Editor,
            ..Default::default()
        };
        // a pass of the rail as `App::ui` draws it, the popup's part with it unless the bar is up: the entries by name,
        // the one with the focus
        let rail = |ctx: &egui::Context, p: &mut menu::popup::Popup, bar: bool, k: Option<K>| {
            let raw = egui::RawInput {
                focused: true,
                events: (k.into_iter())
                    .map(|key| Event::Key {
                        key,
                        physical_key: None,
                        pressed: true,
                        repeat: false,
                        modifiers: Default::default(),
                    })
                    .collect(),
                ..Default::default()
            };
            let mut out = ctx.run_ui(raw, |ui| {
                p.give_back(ui.ctx());
                if bar {
                    super::logo(ui, true, None);
                } else {
                    p.show(ui, &s, menu::Os::Linux, false, &[], |ui, o| {
                        super::logo(ui, true, Some(o))
                    });
                }
                for (i, p) in super::PLACES.into_iter().enumerate() {
                    super::spot(ui, p, i == 1, true, 0);
                }
            });
            out.textures_delta.clear();
            let u = out
                .platform_output
                .accesskit_update
                .expect("AccessKit is on");
            let name = |id| {
                let n = u.nodes.iter().find(|n| n.0 == id)?;
                n.1.label().map(String::from)
            };
            let f = name(u.focus);
            let nodes: Vec<(String, accesskit::Node)> = (u.nodes.into_iter())
                .filter(|(_, n)| ![Role::Tab, Role::Menu].contains(&n.role()))
                .filter_map(|(_, n)| Some((n.label()?.to_string(), n)))
                .collect();
            (nodes, f)
        };
        // the one entry of that name (View's Edit and the menu Edit both show then)
        let of = |n: &[(String, accesskit::Node)], s: &str| {
            let mut v = n.iter().filter(|x| x.0 == s);
            let x = v.next().unwrap_or_else(|| panic!("no {s}")).1.clone();
            assert!(v.next().is_none(), "{s} twice");
            x
        };
        let new = || {
            let ctx = egui::Context::default();
            ctx.enable_accesskit();
            (ctx, menu::popup::Popup::default())
        };
        let (ctx, mut p) = new();
        let mut pass = |k: Option<K>| rail(&ctx, &mut p, false, k);
        pass(None);
        let (n, f) = pass(Some(K::Tab));
        assert_eq!(f.as_deref(), Some("Menu"));
        let logo = of(&n, "Menu");
        assert_eq!(logo.role(), Role::Button);
        assert_eq!(logo.has_popup(), Some(accesskit::HasPopup::Menu));
        assert_eq!(logo.is_expanded(), Some(false));
        // opened by Enter (its first pass only measures it)
        pass(Some(K::Enter));
        let (n, f) = pass(None);
        assert_eq!(
            (f.as_deref(), of(&n, "Menu").is_expanded()),
            (Some("Menu"), Some(true))
        );
        assert_eq!(of(&n, "View").role(), Role::MenuItem);
        assert_eq!(of(&n, "View").has_popup(), Some(accesskit::HasPopup::Menu));
        assert_eq!(of(&n, "View").is_expanded(), Some(false));
        assert_eq!(of(&n, "Settings…").role(), Role::MenuItem);
        assert_eq!(of(&n, "Settings…").keyboard_shortcut(), Some("Ctrl+,"));
        pass(Some(K::ArrowDown));
        assert_eq!(pass(None).1.as_deref(), Some("File"));
        // View's places
        pass(Some(K::ArrowDown));
        pass(Some(K::ArrowDown));
        pass(None);
        let (n, f) = pass(None);
        assert_eq!(
            (f.as_deref(), of(&n, "View").is_expanded()),
            (Some("View"), Some(true))
        );
        // (the Stream menu is named as the place: the place's entry, the radio item)
        for (name, on, key) in [("Library", false, "Ctrl+1"), ("Stream", false, "Ctrl+4")] {
            let x = (n.iter())
                .find(|x| x.0 == name && x.1.role() == Role::MenuItemRadio)
                .unwrap_or_else(|| panic!("no {name}"))
                .1
                .clone();
            assert_eq!(x.role(), Role::MenuItemRadio, "{name}");
            assert_eq!(x.toggled(), Some(accesskit::Toggled::from(on)), "{name}");
            assert_eq!(x.keyboard_shortcut(), Some(key), "{name}");
        }
        let checked: Vec<&String> = (n.iter())
            .filter(|x| x.1.toggled() == Some(accesskit::Toggled::True))
            .map(|x| &x.0)
            .collect();
        assert_eq!(checked, ["Edit"]);
        assert_eq!(of(&n, "Refresh").role(), Role::MenuItem);
        assert!(of(&n, "Refresh").is_disabled() && of(&n, "Refresh").toggled().is_none());
        assert!(
            n.iter()
                .all(|(k, _)| !k.contains("Ctrl") && !k.contains("F11")),
            "{:?}",
            n
        );
        pass(Some(K::Escape));
        let (n, f) = pass(None);
        assert_eq!(
            (f.as_deref(), of(&n, "Menu").is_expanded()),
            (Some("Menu"), Some(false))
        );
        assert_eq!(
            pass(Some(K::Tab)).1.as_deref(),
            Some("Library"),
            "the places next"
        );
        // the bar up: no stop of the logo's
        let (ctx, mut p) = new();
        rail(&ctx, &mut p, true, None);
        let (n, f) = rail(&ctx, &mut p, true, Some(K::Tab));
        assert_eq!(f.as_deref(), Some("Library"));
        assert!(n.iter().all(|x| x.0 != "Menu"));
    }

    /// The error wgpu 30 reports for `Surface::configure` when another thread submitted during its idle wait, and
    /// another one of the same call.
    #[test]
    fn surface_race() {
        let e = |c: ConfigureSurfaceError| wgpu::Error::Validation {
            source: Box::new(ContextError {
                fn_ident: "Surface::configure",
                source: Box::new(c),
                label: String::new(),
            }),
            description: String::new(),
        };
        assert!(super::race(&e(ConfigureSurfaceError::GpuWaitTimeout)));
        assert!(!super::race(&e(ConfigureSurfaceError::ZeroArea)));
    }
}
