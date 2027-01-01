//! Help, by the rail's places: Keyboard and mouse (every place's keys, [`KEYS`], with the menus' commands' from their
//! table, `menu::help_rows`), a page per place ([`guide`]: headed
//! paragraphs, the place's keys beside them) and About: versions, the licences of every bundled model and table with
//! what is known about their training data (texts from `crates/*/models/`), of the fonts (`fonts/`) and, on macOS, of
//! what X5Desk.app carries besides (Syphon.framework, our OBS plugin). The texts here are source text, looked up where
//! they show (`l10n`); a text's `{cmd}` is the shortcuts' modifier.

use crate::{l10n::t, theme::*};
use eframe::egui::{
    self, Align, FontId, Label, Layout, Margin, Rect, RichText, Sense, TextFormat, Ui, pos2,
    text::LayoutJob, vec2,
};

/// The shortcuts' modifier: egui's `command`, which egui-winit takes from Cmd on macOS, Ctrl elsewhere.
#[cfg(target_os = "macos")]
macro_rules! cmd {
    () => {
        "Cmd"
    };
}
#[cfg(not(target_os = "macos"))]
macro_rules! cmd {
    () => {
        "Ctrl"
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Keys,
    Library,
    Viewer,
    Edit,
    Camera,
    Stream,
    Activity,
    Settings,
    About,
}

/// Page, title, what it holds (its line in the list), hook name.
const PAGES: [(Page, &str, &str, &str); 9] = [
    (
        Page::Keys,
        "Keyboard and mouse",
        "The keys of every place; {cmd}+Plus, Minus and 0 size the interface",
        "keys",
    ),
    (
        Page::Library,
        "Library",
        "Opening files, the camera's album and cards, picture search, AEB photos",
        "library",
    ),
    (
        Page::Viewer,
        "Viewer",
        "Views, stabilization, seams, tracking, auto framing, blur, auto edit, grabs, export",
        "viewer",
    ),
    (
        Page::Edit,
        "Edit",
        "Timeline, reframing, color, audio, overlays, effects",
        "edit",
    ),
    (
        Page::Camera,
        "Camera",
        match crate::webcam::UVC {
            true => "Connecting, shooting, highlight marks, Webcam Mode, wireless",
            false => "Connecting, shooting, highlight marks, wireless",
        },
        "camera",
    ),
    (
        Page::Stream,
        "Stream",
        if cfg!(target_os = "linux") {
            "RTMP, OBS and the PipeWire camera"
        } else if cfg!(target_os = "macos") {
            "RTMP, OBS and Syphon"
        } else {
            "RTMP and OBS"
        },
        "stream",
    ),
    (
        Page::Activity,
        "Activity",
        "Downloads, exports and agents' jobs: progress, stop, retry",
        "activity",
    ),
    (
        Page::Settings,
        "Settings",
        "Folders, audio output, thumbnails, graphics and the GPU, agents",
        "settings",
    ),
    (
        Page::About,
        "About",
        "Versions, and the licenses of the bundled models",
        "about",
    ),
];

/// The hook names of the pages before Help followed the rail's places, and where their text went.
const OLD: [(&str, Page); 5] = [
    ("editor", Page::Edit),
    ("lab", Page::Edit),
    ("export", Page::Viewer),
    ("capture", Page::Camera),
    ("live", Page::Stream),
];

impl Page {
    pub fn parse(s: &str) -> Option<Page> {
        (PAGES.iter())
            .find(|p| p.1.eq_ignore_ascii_case(s) || p.3 == s)
            .map(|p| p.0)
            .or_else(|| OLD.iter().find(|o| o.0 == s).map(|o| o.1))
    }

    fn title(self) -> &'static str {
        PAGES[self as usize].1
    }

    /// Its hook name (`help=`, the hook's `help: page <name>`).
    pub fn name(self) -> &'static str {
        PAGES[self as usize].3
    }
}

/// The test hook's `help=<page>[:<row>]`: the page by its hook name (today's or one of [`OLD`]) or title, else Keys;
/// the first of About's rows (models, then fonts, then the libraries on macOS) whose name holds `row`, any case.
fn hook(h: &str) -> (Page, Option<usize>) {
    let (p, r) = h.split_once(':').map_or((h, None), |(p, r)| (p, Some(r)));
    let names = MODELS.iter().map(|m| m.0).chain(FONTS.iter().map(|f| f.0));
    #[cfg(any(target_os = "macos", windows))]
    let names = names.chain(LIBS.iter().map(|l| l.0));
    let mut names = names;
    let r = r.and_then(|r| names.position(|n| n.to_lowercase().contains(&r.to_lowercase())));
    (Page::parse(p).unwrap_or(Page::Keys), r)
}

/// Place (a page's title, or the window), keys, what: the keys of no menu command (those are the table's,
/// `menu::help_rows`, on the cards beside these).
const KEYS: [(&str, &str, &str); 28] = [
    ("Library", "Click", "Select an item"),
    (
        "Library",
        concat!(cmd!(), "+click"),
        "Add an item to the selection or take it out",
    ),
    (
        "Library",
        "Shift+click",
        "Select the range from the last click",
    ),
    (
        "Library",
        "Double-click",
        "Open the item (a camera's once downloaded, a card's straight from the card)",
    ),
    (
        "Library",
        "Right-click",
        "A file on this computer: export it, or add a recording to the editor",
    ),
    ("Viewer", "Space", "Play / pause"),
    ("Viewer", "← / →", "One frame back / forward"),
    (
        "Viewer",
        "Shift+← / →",
        "One second back / forward (X5 recordings)",
    ),
    ("Viewer", "Drag", "Look around (360 views)"),
    ("Viewer", "Scroll", "Zoom: narrower or wider field of view"),
    ("Viewer", "Double-click", "Reset the view"),
    (
        "Viewer",
        "Click",
        "Tracking on, paused: track the person or animal there (those found are boxed)",
    ),
    (
        "Viewer",
        "Drag",
        "Tracking on, in Narrow or Linear with Dewarp: draw a box around the subject to track",
    ),
    ("Edit", "Space", "Play / pause"),
    ("Edit", "S", "Split the clip at the playhead"),
    ("Edit", "Delete", "Delete the selected clip"),
    (
        "Edit",
        "K",
        "Reframing key at the playhead from the viewer's view",
    ),
    ("Edit", "← / →", "Playhead one frame back / forward"),
    ("Edit", "Shift+← / →", "Playhead one second back / forward"),
    (
        "Edit",
        "Drag, scroll, double-click",
        "In the viewer (Flat): look around, zoom, reset the view",
    ),
    (
        "Edit",
        "Drag",
        "Following a subject, in Narrow or Linear with Dewarp: draw a box around it in the viewer",
    ),
    (
        "Camera",
        "Space",
        "Press the shutter (no field or button focused, no menu open)",
    ),
    (
        "Camera",
        "Drag, scroll, double-click",
        "On the live preview: look around, zoom, reset the view",
    ),
    (
        "Stream",
        "Drag, scroll, double-click",
        "On the preview: look around, zoom, reset the view",
    ),
    (
        "Stream",
        "Click",
        "Picking someone on the preview (the Player's paused): follow the person there",
    ),
    (
        "Window",
        "Tab, then Space or Enter",
        "Move to a place on the rail and open it",
    ),
    (
        "Window",
        "Drop a file",
        "Open it (on Edit: a recording onto the timeline, a music file as the music)",
    ),
    (
        "Window",
        "Escape",
        "Close the Export sheet and put back what you changed in it",
    ),
];

/// A page: the line under its title, its keys' heading (empty: none of its own), headed paragraphs.
type Guide = (
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
);

/// The Camera page on Bluetooth and Wi-Fi: the one click where this system joins a network for us, the wake-up where it
/// can advertise one.
const WIRELESS: &str = match (::ble::wlan::CAN, ::ble::WAKES) {
    (true, true) => {
        "Connect over Wi-Fi does it all in one click: it finds the X5 over Bluetooth, joins its own Wi-Fi and starts \
         the live preview; allow this computer on the camera's screen the first time. This computer leaves its Wi-Fi \
         network until you disconnect. The same steps one by one, and a wake from standby, are at the side while no \
         camera is connected. The X5 ignores Bluetooth while it is connected by USB: use USB then."
    }
    (true, false) => {
        "Connect over Wi-Fi does it all in one click: it finds the X5 over Bluetooth, joins its own Wi-Fi and starts \
         the live preview; allow this computer on the camera's screen the first time. This computer leaves its Wi-Fi \
         network until you disconnect. The first time macOS asks whether X5Desk may use your location: it tells only \
         apps with that permission the names of Wi-Fi networks, and X5Desk doesn't read your location. The same steps \
         one by one, which need no such permission, are at the side while no camera is connected. The X5 ignores \
         Bluetooth while it is connected by USB: use USB then."
    }
    _ => {
        "At the side while no camera is connected: connect and pair over Bluetooth, read the camera's own Wi-Fi \
         network and password, join it in the system's Wi-Fi settings, then connect. The X5 ignores Bluetooth while it \
         is connected by USB: use USB then."
    }
};

fn guide(p: Page) -> Guide {
    match p {
        Page::Keys => (
            "What the keys and the mouse do in each place, and in the whole window.",
            "",
            &[],
        ),
        Page::Library => (
            "The recordings and photos on this computer, on the camera and on a card, in one browser.",
            "Keys in the Library",
            &[
                (
                    "Browse",
                    "The Library shows the recordings and photos of the X5Desk folder, the export folder and the \
                     recent list, and those on the camera (all, or those not downloaded) and on a mounted card, by \
                     day. Pick one for its details and actions on the right ({cmd}+click and Shift+click pick \
                     several); a file's menu (right click) exports it or adds it to the editor.",
                ),
                (
                    "Opening files",
                    "A double-click or Open shows the item in the Viewer, and ‹ Library goes back. Open file… or a \
                     drop on the window opens any X5 recording (.insv, .lrv) or photo (.jpg, .insp); the files of one \
                     recording (both lenses, the proxy) open together, whichever you pick.",
                ),
                (
                    "The camera's album",
                    "With the X5 connected its album shows here (Insta360 X5: Album, Not downloaded), each recording \
                     or photo one item (its lens files, proxy and raw together; an AEB shot's brackets too). Download \
                     copies the picked items into the download folder, four connections at a time; a stopped \
                     download resumes where it stopped, also after a restart (in Activity). Favorite and Delete act \
                     on the camera after a confirmation.",
                ),
                (
                    "Cards",
                    "When the X5 is plugged in as a USB disk (mass storage) or its card is in a reader, and the \
                     desktop mounts it, it shows under Card reader. Import copies the picked items into the download \
                     folder; an interrupted import resumes. Open from the card shows one where it is. When an agent \
                     opens a card through this window, the Library shows it and says so (not for a card it shows by \
                     itself); Back to the camera shows the camera's files again.",
                ),
                (
                    "Picture search",
                    "Search pictures ranks the recordings and photos on this computer and the camera's or card's \
                     files by how well their pictures match the words, best first, with the match on each; files \
                     whose names hold the words come first. On this computer each is judged by a few of its \
                     pictures, on the camera or a card by its thumbnail until it is downloaded; an AEB shot counts \
                     once. The sources on the left count the matches and narrow the search to one; Any tag or a tag \
                     on the left keeps only those with that tag (night, ride, road, city, forest, water, snow, \
                     indoor, people). The first search looks at everything once (under a second each, kept in the \
                     cache); ≈ marks one that looks like another.",
                ),
                (
                    "AEB photos",
                    "An AEB shot, one moment at several exposures, is one item marked AEB · n brackets: its details \
                     show bracket 1, the EV 0 one, and Files lists every bracket. Download or Import copies them \
                     all, and the picture search counts the shot once.",
                ),
            ],
        ),
        Page::Viewer => (
            "Open a recording from the Library; the Viewer plays it, sets the look and starts the export.",
            "Keys in the Viewer",
            &[
                (
                    "Playing",
                    "The viewer stitches the two lenses live. When the full resolution falls behind, playback \
                     switches to the proxy. Paused, the frame shows with the AI seam (RAFT); while playing too, every \
                     few frames as the GPU allows (Flow seams while playing, in the three-dot menu beside the \
                     volume, with the proxy and the statistics; the template seam once the GPU can't keep up).",
                ),
                (
                    "View",
                    "Pick Tiny Planet, Wide, Linear or Narrow, or show the whole sphere (equirect). Drag to look \
                     around, scroll or use Zoom for the field of view, double-click to reset. Dewarp, on the \
                     picture, straightens the lines that bend at the edges of Wide and Linear; Narrow is always \
                     straight.",
                ),
                (
                    "Stabilize",
                    "Stabilization follows the camera's gyro: its switch turns it off or on, then Free, Horizon \
                     (horizon lock), Direction (direction lock) or Forward, with a smoothing time. Forward looks \
                     along the direction of travel rather than where the camera points (on a helmet, where the head \
                     turns); it first analyzes the whole clip's motion (the line says how far), and keeps the \
                     horizon lock's heading while standing.",
                ),
                (
                    "Follow a subject",
                    "Pick a subject, then click a person or animal on a paused frame (those found show boxed; a \
                     click elsewhere looks closer around it for one the boxes missed), or draw a box around a \
                     subject in Narrow or in Linear with Dewarp. It is tracked from that frame to the end on the AI \
                     models (loaded on first use, a minute's warm-up the first time); the band under the seek bar \
                     shows it followed (light gray), missing (dimmer, dashed) or lost (red: draw a new box); hover \
                     it for tracked, checked by the detector or found again. Then the view follows it, and a flat \
                     export takes that follow view; Follow switches that off and on, Clear forgets the subject.",
                ),
                (
                    "Auto framing",
                    "The view follows the clip's main subject (people first, then animals, sports gear, vehicles; \
                     never the rider or whoever holds the camera; while riding, only people close by), and where \
                     none wins the direction of travel. The first time it analyzes the whole clip (the line says how \
                     far); switch it off and on again without a new analysis. A flat export takes it too.",
                ),
                (
                    "Privacy",
                    "Blur faces and Blur license plates preview the export's privacy blur on the paused frame, and \
                     the file's export then starts with that blur on. A face that stays as close as the camera \
                     holder's for the whole shot is taken for the holder's and may stay sharp.",
                ),
                (
                    "Highlight marks and auto edit",
                    "Highlight marks set while recording show as white ticks on the seek bar. Auto edit makes an \
                     editor timeline of the clip's highlights, framed automatically; every highlight mark is among \
                     them. With Auto edit music chosen in Edit, the music plays under them, ducked under their \
                     audio, and the cuts land on its beats.",
                ),
                (
                    "Agents",
                    "With the Player tier on (Settings › AI agents), an agent can open a recording in the Viewer in \
                     place of the file open, seek, play, pause, turn the view and take pictures of it. Its file shows \
                     Opened by an agent under the name until you open a file yourself, that one too; the place you are \
                     on stays (in the Library the Viewer shows the file in place of the list) and the window does not \
                     come forward, and the file does not join your recent files. While a live output streams the \
                     Viewer, agents can only take its picture.",
                ),
                (
                    "Grab still",
                    "Grab still makes a JPEG of the frame as shown (the view, or the 360 frame with the whole sphere \
                     showing) at once, with the JPEG quality and noise reduction set under Still of this frame in \
                     the Export sheet; once it is written its name shows over the picture for a few seconds, with \
                     Show in folder (a failure in red).",
                ),
                (
                    "Export",
                    "Export… opens the Export sheet over the Viewer with the file and the current view; in the \
                     Library, Edit's bar and its Effects tab it opens over those. Pick a preset (the default one is \
                     marked), or Custom… for the output (360 or flat), size, codec (H.265 8 or 10-bit, H.264), \
                     bitrate or constant quality, and frame rate; then the range: the whole clip, or in to out.",
                ),
                (
                    "The sheet's options",
                    "360 exports carry spherical metadata; flat ones follow the view. Options: a look and \
                     adjustments, optical-flow seams (RAFT), color matching between the lenses, stabilization, \
                     privacy blur of faces and license plates (plates are found on the vehicles the detector sees \
                     and, in videos, along the horizon), and a wind filter and voice denoise of the audio. Still of \
                     this frame sets Grab still's JPEG quality and noise reduction (as strong as the frame is noisy: \
                     night footage gets cleaner, daylight stays as it is) and grabs the 360 frame or the view. Save \
                     as names the file and its folder; a name in use gets a number, nothing is replaced.",
                ),
                (
                    "Background behind the subject",
                    "A flat export of a clip whose view follows a subject can keep the person and put a color, a \
                     picture or a blur behind them (Background behind the subject, in the sheet's processing): Color \
                     with its picker, Image with a PNG or JPEG you choose, scaled to cover the frame, or Blur with \
                     its radius. Anyone else becomes background, and so do gaps inside the person's outline, such as \
                     between an arm and the body; where the subject is lost for more than a second, the whole frame \
                     is background.",
                ),
                (
                    "Size and queue",
                    "The footer estimates the size from the bitrate, the audio's (the camera's AAC as it is copied, \
                     or the mix as it is encoded: the filtered audio's, and 360° audio's, which is mixed to stereo) \
                     and the length (none at constant quality; how much of it is audio), shows the disk's free space \
                     (in red when the file would not fit), and gives a time once an export like it has run since \
                     X5Desk started. Export queues the job in Activity and closes the sheet, so you can keep \
                     working; Cancel, the close button and Escape close it and put back what you changed in it.",
                ),
                (
                    "What the sheet keeps",
                    "Export keeps what you set: the next sheet and the next start show the settings as you left \
                     them. The range, the view and the stabilization come with each file from the player; a blur \
                     previewed in the player turns that blur on for its export. The folder you pick is kept with \
                     Export too.",
                ),
            ],
        ),
        Page::Edit => (
            "Edit holds the editor: Media, the viewer, the timeline and one inspector of five tabs.",
            "Keys in the Edit place",
            &[
                (
                    "Timeline",
                    "Edit on the rail holds the editor. Drag recordings from Media onto the timeline, or \
                     double-click one to append it (Media lists the timeline's recordings, then those downloaded and \
                     those you opened in the Library, which File › Open Recent › Clear Menu leaves there; + adds a \
                     file). Trim clips at their edges, split them at the playhead (S), reorder them by dragging, \
                     delete the selected one (Delete); a clip's menu (right click) moves, splits, duplicates or \
                     deletes it. Click the project's name for New, Open, Save and Save as. With changes not saved, \
                     New, Open and closing X5Desk ask first: Save, Don't Save or Cancel.",
                ),
                (
                    "Clip and Reframe",
                    "The inspector's tabs work on the selected clip. Clip: in and out, speed and its ramps, a freeze \
                     frame, reverse. Reframe: a lens preset (Tiny Planet, Wide, Linear, Narrow) with Dewarp, yaw, \
                     pitch, roll and zoom, as in the Viewer; K or Add key at playhead keeps the view as a key, and \
                     keys ease between views. Under them: keys on the clip or the timeline, the camera movement \
                     presets, and the whole edit's stabilization.",
                ),
                (
                    "Color, Audio and Overlays",
                    "Color: a look (ours or an imported .cube) and adjustments per clip, each with a button that \
                     puts it on every clip. Audio: the clip's volume, its points and mute; the music for the whole \
                     edit, which ducks under the clips' audio; a wind filter and voice denoise. Effects: the effects \
                     on the clip's recording (see Effects) and, under Overlays, text, a PNG sticker or watermark, a \
                     nadir patch over the tripod.",
                ),
                (
                    "Undo, preview and export",
                    "Undo and redo cover every step. Flat | 360 previews the view or the 360 frame; the preset \
                     beside it is the one the viewer frames for, with the optical-flow seam switch. Export… opens \
                     the Export sheet for the timeline. A new project starts with the wind filter and denoise you \
                     set last.",
                ),
                (
                    "Follow a subject and auto framing",
                    "On the Reframe tab, Follow a subject and draw a box around it in the viewer; it is followed from \
                     the playhead to the clip's end and the clip gets keys that keep it in view (its tracking states \
                     show along the clip's bottom, as under the Viewer's seek bar). Key the clip by auto framing \
                     keys the whole clip along its auto framing instead (its main subject, else the direction of \
                     travel).",
                ),
                (
                    "Auto edit",
                    "A recording's menu in Media (right click) has Auto edit: its highlights, framed automatically, \
                     onto the timeline, each highlight mark among them (marks show as white ticks on the clips). \
                     With Auto edit music chosen under Media, the music plays under them, ducked under their audio, \
                     and the cuts land on its beats.",
                ),
                (
                    "Effects",
                    "Effects is the last tab of Edit's inspector and works on the selected clip's recording: the \
                     range starts as the clip's stretch of it and follows when you select or trim a clip (The clip's \
                     puts it back after you change it). Pick an effect, set its range and parameters; Preview shows \
                     what it makes at the range's out point (the editing presets: four moments through their \
                     views); click the preview to see it large in the viewer, and the viewer to go back. Export… \
                     opens the Export sheet for the effect.",
                ),
                (
                    "Passes and presets",
                    "The passes (Empty Scene, Light Trails, Frame Stack, Frame Delay, Freeze Trail, Echo Trail, \
                     Planet Pair, New Sky) export as 360 videos. Those that need a still camera check the gyro and \
                     warn when it turned; they stitch with the direction lock. The editing presets (Stop Motion, \
                     Orbit Lapse, Roll Lapse, Subject Framing, Subject Spin, Pull Out, Dolly Zoom, Passing Vehicle) \
                     export flat, go onto the timeline's end (Add to timeline) or take the clip's place (Replace the \
                     clip).",
                ),
                (
                    "New Sky",
                    "New Sky finds the sky with a segmentation network and puts a gradient or a 360 picture of yours \
                     (Picture…: an equirect JPEG or PNG, such as a 360 photo) in its place, fixed to the world as \
                     the camera turns; Match the scene pulls its color and brightness towards the sky it replaces. \
                     Night skies, white skies over white walls, wires and leaves against the sky are where it \
                     misses.",
                ),
                (
                    "Subjects in effects",
                    "Freeze Trail, Echo Trail and the subject presets follow a subject tracked in that recording, on \
                     the Reframe tab (Follow a subject) or in the Viewer; Passing Vehicle takes the vehicles \
                     overtaking close by that auto framing found (Key the clip by auto framing, or Auto framing in \
                     the Viewer). With Blur faces or Blur license plates on in the Export sheet, a pass blurs them \
                     before the effect runs.",
                ),
            ],
        ),
        Page::Camera => (
            "The X5 over USB or Wi-Fi: its live preview, modes, settings and shutter, and its details.",
            "Keys in the Camera place",
            &[
                (
                    "Connecting",
                    "Connect the X5 by USB and choose Android App on the camera's USB menu (app mode). With \
                     Auto-connect on it connects by itself; until it does, the screen says what is happening, shows \
                     the last error and the ways to connect (USB, Wi-Fi, Bluetooth). The header shows the link, \
                     firmware, clock, battery, card space and the time left. The camera chip at the foot of the rail \
                     shows the link and battery on every screen, the battery in red when low.",
                ),
                (
                    "Live preview",
                    "The live preview is stitched live in the Viewer's lens presets, with Dewarp; Level straightens \
                     the horizon, Smooth keeps the camera's pace, and the three-dot menu shows the statistics or \
                     stops the preview.",
                ),
                #[cfg(target_os = "linux")]
                (
                    "Webcam Mode",
                    "Webcam Mode (UVC), beside Live preview in the header, shows the camera's own equirect or flat \
                     picture instead.",
                ),
                (
                    "Shooting",
                    "Pick a mode (Video, PureVideo, Photo and Timelapse first, up to two rows of cards as the window \
                     allows, the others under More modes), then press the shutter or the Space bar: it takes a photo \
                     or starts and stops a recording or timelapse, with what still fits beneath it; the self-timer \
                     counts down here. Highlight flags the moment in a recording: auto edit always keeps it. The \
                     settings come from the camera itself, for the mode on, with the values it allows; the rest are \
                     under More settings. Settings not yet checked on a real X5 are marked untested.",
                ),
                (
                    "The camera's details",
                    "The circled i in the header shows the camera's details: model, firmware, serial, clock (every \
                     USB or Wi-Fi connect sets it to this computer's, Sync time on demand), the capture state, the \
                     camera's Wi-Fi name and password, and the SD card format.",
                ),
                ("Bluetooth and Wi-Fi", WIRELESS),
                (
                    "Album, cards and downloads",
                    "The camera's album and a mounted card show in the Library; their downloads and imports run in \
                     Activity.",
                ),
                (
                    "Agents and the camera",
                    "While agents work through this window they share its camera. Disconnect while a recording an \
                     agent started runs asks first: Stop it and disconnect pauses agents until Resume in Activity, \
                     stops that recording, then disconnects; Cancel leaves it all as it was. If the recording ends \
                     while it asks, X5Desk disconnects as asked. Unplugging the camera cannot ask: the recording runs \
                     on in the camera. While an agent takes a photo, its self-timer too, the shutter says so; while \
                     an agent deletes files on the camera, the bar with its battery and card says how many. While an \
                     agent's own x5desk mcp still has the camera, finishing a job, the screen says so; this window \
                     takes the camera over once it is done.",
                ),
            ],
        ),
        Page::Stream => (
            "A source sent live: over RTMP, to OBS, or as a camera other apps see.",
            "Keys in the Stream place",
            &[
                #[cfg(not(target_os = "linux"))]
                (
                    "Source",
                    "Stream sends a source live: the Player (what the Viewer plays, reframed) or the camera's live \
                     preview. A source that isn't running says where to start it.",
                ),
                #[cfg(target_os = "linux")]
                (
                    "Source",
                    "Stream sends a source live: the Player (what the Viewer plays, reframed), the camera's live \
                     preview, or its Webcam Mode with its microphone. A source that isn't running says where to \
                     start it.",
                ),
                #[cfg(not(any(target_os = "linux", target_os = "macos")))]
                (
                    "Outputs",
                    "Switch the outputs on, then Go live: RTMP (server URL, stream key, size, rate, bitrate) and the \
                     OBS source (add \"X5 Camera (X5Desk)\" in OBS, our plugin x5desk-obs.dll, which Install in OBS \
                     on its card puts into OBS; restart OBS then. Frames arrive without copies, with the Player's \
                     sound in sync; OBS has to draw with Direct3D 11, on the GPU X5Desk runs on: the source's \
                     properties say so when it doesn't). Stop ends them all. On the OBS card, Background behind the \
                     person makes the view source transparent around the person the view follows, or blurs the rest; \
                     put your own background under it in OBS. It works while live and following someone; the preview \
                     then shows the view source as OBS gets it (Transparent over a checkerboard), unless RTMP is on: \
                     then it shows RTMP's picture. Its label says which.",
                ),
                #[cfg(target_os = "linux")]
                (
                    "Outputs",
                    "Switch the outputs on, then Go live: RTMP (server URL, stream key, size, rate, bitrate), the \
                     OBS source (add \"X5 Camera (X5Desk)\" in OBS, plugin x5desk-obs.so; frames arrive without \
                     copies) and the PipeWire camera (other apps see it as a camera). Stop ends them all. On \
                     the OBS card, Background behind the person makes the view \
                     source transparent around the person the view follows, or blurs the rest; put your own \
                     background under it in OBS. It works while live and following someone; the preview then shows \
                     the view source as OBS gets it (Transparent over a checkerboard), unless RTMP is on: then it \
                     shows RTMP's picture. Its label says which.",
                ),
                #[cfg(target_os = "macos")]
                (
                    "Outputs",
                    "Switch the outputs on, then Go live: RTMP (server URL, stream key, size, rate, bitrate), the \
                     OBS source (add \"X5 Camera (X5Desk)\" in OBS, our plugin x5desk-obs.plugin, which Install in \
                     OBS on its card puts into OBS; restart OBS then. Frames arrive without copies, with the \
                     Player's sound in sync, on OBS's OpenGL or Metal renderer) and Syphon (for OBS's Syphon Client and \
                     other Syphon apps: pick [X5Desk] view or [X5Desk] 360; no sound; keep OBS on its OpenGL renderer \
                     for it). Stop ends them all. \
                     Background behind the person makes the view transparent around the person the view follows, or \
                     blurs the rest, on the OBS source and on Syphon alike (on a Syphon Client source turn on Allow \
                     Transparency); put your own background under it in OBS. It works while live and following \
                     someone; the preview then shows the view as OBS gets it (Transparent over a checkerboard), unless \
                     RTMP is on: then it shows RTMP's picture. Its label says which.",
                ),
                (
                    "Preview and following",
                    "The preview shows the picture as sent: the lens presets and Dewarp change the source's view; \
                     drag to look around. Pick someone: the people found are boxed; click one (with the Player \
                     source, on the paused preview) and the view turns with them. The box shows them followed, \
                     missing or lost; Pick someone else, or switch following off. On the live camera another AI job \
                     (an export's blur, the Viewer's tracking) pauses following until it is done (the box dims \
                     meanwhile), and Stop ends it. \
                     Statistics, in the three-dot menu, shows the output clock and each output's counts.",
                ),
                (
                    "In the background",
                    "The outputs keep running while the window is hidden or minimized.",
                ),
            ],
        ),
        Page::Activity => (
            "The camera's downloads, the exports and agents' jobs, in one list.",
            "",
            &[
                (
                    "The list",
                    "Activity on the rail lists the downloads, exports and agents' jobs and counts those running and \
                     waiting: progress, speed and time left, Stop or Cancel; Resume, Retry or Remove; Show in folder \
                     and Open; Clear finished. All, Downloads, Exports and Agents show every kind or one; the jobs \
                     are grouped running, waiting, finished today and earlier.",
                ),
                (
                    "Downloads",
                    "The camera's downloads and card imports run one file at a time over four connections; a \
                     stopped download resumes where it stopped, also after a restart, and a card import too. Clear \
                     finished leaves a stopped or failed download until it is resumed or removed.",
                ),
                (
                    "Exports",
                    "Export in the Export sheet queues the job here: progress, speed and time left while it runs, \
                     with Cancel; Show in folder and Open once it is done; Retry and Remove when it failed or was \
                     stopped.",
                ),
                (
                    "Agents' jobs",
                    "Agents' jobs run through this window while it is open, else in an agent's own x5desk mcp: \
                     Cancel stops one there. They write only into the agent folder; what agents may do is set in \
                     Settings › AI agents.",
                ),
                (
                    "Agents",
                    "At the top of Agents: who hosts agents (this window, with its camera session and GPU, and how \
                     many are connected; an agent's x5desk mcp finishing a job first, with Take over now, which \
                     cancels that job; Retry after this window could not host). Pause agents while this window is open \
                     refuses their new requests until Resume, while what runs goes on; to stop them for good, switch \
                     their tiers off in Settings › AI agents. Stop agents' jobs asks first, then pauses agents, \
                     cancels their renders and downloads (a download keeps what it fetched) and stops a recording an \
                     agent started; nothing an agent asked for just before begins after that. Recent calls lists the \
                     last 20 requests to this window's host, agents' and your own Cancel in Activity, passwords \
                     masked; Show log shows the agents' log file.",
                ),
                (
                    "Quitting",
                    "Closing X5Desk while your exports, a live output, or an agent's render or recording still run \
                     asks first and lists them: Quit when done (agents get no new requests meanwhile, and X5Desk quits \
                     once they end; the live outputs stop then), Quit now (they end, your exports and the live \
                     outputs too) or Cancel; with only live outputs running, Quit now or Cancel. Agents' downloads go \
                     on when an agent next uses X5Desk. A project with changes not saved is asked about first: Save, \
                     Don't Save or Cancel.",
                ),
                (
                    "Where files go",
                    "At the side: where downloads, exports and agents' files go, Change the download folder…, and \
                     the download folder's disk with its free space. Each export can go elsewhere: Save as, in the \
                     Export sheet.",
                ),
            ],
        ),
        Page::Settings => (
            "What X5Desk keeps between starts: the language, folders, audio, thumbnails, the camera link, graphics \
             and AI agents.",
            "",
            &[
                (
                    "Language",
                    "Language: System follows this computer's language and region (British spelling where it is the \
                     custom, else US English), or pick English (US) or English (UK); it applies at once, dates and \
                     times too: Friday, January 16, 2026 and 3:29 PM in US English, Friday 16 January 2026 and 15:29 \
                     in UK English.",
                ),
                (
                    "Download folder and export preset",
                    "Camera downloads and card imports go into the download folder, and the Library lists the \
                     recordings in it. The default export preset is marked in the Export sheet, which starts with it \
                     until you export with a setting changed there; picking one sets the sheet to its format at \
                     once, its other settings staying as you left them.",
                ),
                (
                    "Audio and thumbnails",
                    "The audio output plays the player and the live outputs from the next file opened, the editor's \
                     preview from its next start. The thumbnail cache shows what it holds, with Clear, its limit \
                     (over it, the least recently used go first) and its folder.",
                ),
                (
                    "Camera link",
                    "The client id is what the camera remembers when you allow this computer on it.",
                ),
                (
                    "Graphics",
                    "Graphics shows the shared device (Vulkan on Linux, Metal on macOS): decode, encode and DMA-BUF \
                     export capabilities, and where the driver reports how each decode ended (NVIDIA), the pictures \
                     decoded again and recovered.",
                ),
                (
                    "GPU to use",
                    "With two GPUs X5Desk runs on the faster one, or on the other when the faster one doesn't come \
                     up (Graphics then says why). GPU to use picks one instead, from the next start; when it doesn't \
                     come up, X5Desk starts on the fastest that does and Graphics says why. Started as x5desk --gpu \
                     <name or number> it runs on that one for that start, or stops if it doesn't come up (x5desk --gpu \
                     list lists them with what they decode and encode). x5desk mcp takes --gpu too. If the GPU X5Desk \
                     runs on stops answering (a driver reset, a timeout, a card that went away), X5Desk has to close; \
                     at the next start it comes up on the other GPU and asks: keep using that one for now, always use \
                     it, or try the lost one again (X5Desk restarts on it). With only one GPU it starts on it again \
                     and Graphics says it was lost last time. Started with --gpu it asks nothing.",
                ),
                (
                    "AI agents",
                    "What an agent may do through x5desk mcp, tier by tier (read, local, camera, delete, untested, \
                     player), as x5desk mcp enable sets it; a server running picks a change up within 2 s. Player lets \
                     agents open files in the Viewer, play, seek, turn the view and see its picture, only while this \
                     window is open (Help › Viewer › Agents); an older x5desk mcp does not know it (the card says so \
                     while it is on). A tier a later X5Desk wrote that this one does not know is named and left as it \
                     is. While this window is open agents work through it; the line under the text says who hosts \
                     them, with Take over now while an agent's x5desk mcp finishes a job first and Retry after this \
                     window could not host. Copy gives the command that adds X5Desk to Claude Code.",
                ),
                #[cfg(not(target_os = "macos"))]
                (
                    "Where it is kept",
                    "Settings are kept in ~/.config/x5desk; thumbnails and what the library search saw in \
                     ~/.cache/x5desk.",
                ),
                #[cfg(target_os = "macos")]
                (
                    "Where it is kept",
                    "Settings are kept in ~/Library/Application Support/x5desk; thumbnails and what the library \
                     search saw in ~/Library/Caches/x5desk.",
                ),
            ],
        ),
        Page::About => (
            "A desktop app for the Insta360 X5, independent of Insta360. It talks to the camera with the camera's own \
             messages and uses no Insta360 software, models or online service; lens calibration comes from each \
             file.",
            "",
            &[],
        ),
    }
}

/// A text of a page in the active locale, the shortcuts' modifier in it.
fn para(p: &str) -> String {
    tr!(p, cmd = cmd!())
}

/// A bundled model or table: name, where it serves, licence, copyright and source, what is known about its data (⚠
/// first: terms to check before any commercial use), licence text, that data in short.
struct Model(
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    &'static str,
);

const MODELS: [Model; 11] = [
    Model(
        "RAFT-small",
        "seam flow (stitch)",
        "BSD-3-Clause",
        "torchvision weights Raft_Small_Weights.C_T_V2, exported to ONNX; Copyright (c) Soumith Chintala 2016",
        "⚠ Trained on FlyingChairs and FlyingThings3D, synthetic datasets the University of Freiburg provides for \
         research only (\"Any commercial use is prohibited\"); the weights are published under BSD-3-Clause by \
         torchvision, which notes that pre-trained weights may carry their training data's terms. Check the datasets' \
         terms before any commercial use.",
        include_str!("../../stitch/models/LICENSE-torchvision"),
        "FlyingChairs, FlyingThings3D: research only",
    ),
    Model(
        "YOLOX-nano",
        "subject detection (track)",
        "Apache-2.0",
        "Megvii-BaseDetection/YOLOX release 0.1.1rc0; Copyright (c) 2021-2022 Megvii Inc.",
        "Trained on COCO 2017.",
        include_str!("../../track/models/LICENSE-yolox"),
        "COCO 2017",
    ),
    Model(
        "VitTrack",
        "single-subject tracking (track)",
        "Apache-2.0",
        "OpenCV model zoo, object_tracking_vittrack_2023sep (Pengyu Liu, GSoC 2023)",
        "⚠ The zoo does not name its training data; its contributor's training configuration trains on LaSOT, \
         GOT-10k, COCO 2017 and TrackingNet, and GOT-10k is released under CC BY-NC-SA 4.0 (research use; commercial \
         use only by arrangement with its authors). The weights are published under Apache-2.0. Check the datasets' \
         terms before any commercial use.",
        include_str!("../../track/models/LICENSE-vittrack"),
        "includes GOT-10k: CC BY-NC-SA 4.0",
    ),
    Model(
        "YuNet",
        "face detection for the privacy blur (track)",
        "MIT",
        "OpenCV model zoo, face_detection_yunet_2023mar; Copyright (c) 2020 Shiqi Yu",
        "⚠ Trained on WIDER FACE, released under CC BY-NC-ND (non-commercial); the weights are published under MIT \
         by their authors. Check the dataset's terms before any commercial use.",
        include_str!("../../track/models/LICENSE-yunet"),
        "WIDER FACE: non-commercial",
    ),
    Model(
        "YOLOX-nano license plates",
        "license plate detection for the privacy blur (track)",
        "Apache-2.0 (YOLOX)",
        "This project's fine-tune of Megvii-BaseDetection/YOLOX's yolox_nano.pth; Copyright (c) 2021-2022 Megvii Inc.",
        "⚠ The base weights were trained on COCO 2017. The fine-tune added Open Images V7 (images under CC BY 2.0), \
         UC3M-LP (CC BY 4.0), a Romanian license plate dataset (MIT), our own X5 footage, whose boxes were judged by \
         eye among candidates from several detectors, the earlier YOLOv9-t one (trained with GPL-3.0 code) \
         included, and street photos of a Vietnamese plate dataset on Hugging Face \
         (hoanglvuit/Vietnam_License_Plate_Segment_Datasets) that states no license, so its terms are unknown. \
         Details: crates/track/models/README. Check the datasets' terms before any commercial use.",
        include_str!("../../track/models/LICENSE-yolox"),
        "open datasets, own footage, and one dataset without a stated license",
    ),
    Model(
        "PP-HumanSeg v1 (mobile)",
        "person segmentation for Freeze Trail, Echo Trail and the background behind a followed person (effects)",
        "Apache-2.0",
        "PaddleSeg via the OpenCV model zoo, human_segmentation_pphumanseg_2023mar; Copyright (c) 2021 PaddlePaddle \
         Authors",
        "Trained on a \"Baidu self-built dataset\", as PaddleHub's humanseg_mobile page names it.",
        include_str!("../../effects/models/LICENSE-pphumanseg"),
        "a Baidu dataset",
    ),
    Model(
        "EfficientViT-seg B1 (ADE20K)",
        "sky segmentation for New Sky (effects)",
        "Apache-2.0",
        "MIT HAN Lab, mit-han-lab/efficientvit, efficientvit_seg_b1_ade20k; Copyright 2023 Han Cai",
        "⚠ Trained on ADE20K, whose images MIT CSAIL lets researchers use only for non-commercial research and \
         educational purposes (its annotations BSD-3-Clause), from a backbone pre-trained on ImageNet (non-commercial \
         research and education); the weights are published under Apache-2.0 by their authors. Check the datasets' \
         terms before any commercial use.",
        include_str!("../../effects/models/LICENSE-efficientvit"),
        "ADE20K, ImageNet: non-commercial research and education",
    ),
    Model(
        "TinyCLIP ViT-39M/16 Text-19M",
        "library search: pictures and words (track)",
        "MIT",
        "Microsoft's TinyCLIP (wkcn/TinyCLIP-ViT-39M-16-Text-19M-YFCC15M) as ONNX (onnx-community), its two towers \
         with the weights stored as int8 and float16; Copyright (c) Microsoft Corporation",
        "⚠ Trained on YFCC-15M (Flickr photos under Creative Commons licenses, some of them non-commercial), distilled \
         from and started with OpenCLIP ViT-B/16, which was trained on LAION-2B (web images whose rights stay with \
         their owners). The weights are published under MIT. Check the datasets' terms before any commercial use.",
        include_str!("../../track/models/LICENSE-tinyclip"),
        "YFCC-15M (partly non-commercial), distilled from a LAION-2B model",
    ),
    Model(
        "CLIP vocabulary",
        "library search: the text model's tokenizer (track)",
        "MIT",
        "OpenAI CLIP's bpe_simple_vocab_16e6.txt, its first 48,894 merges; Copyright (c) 2021 OpenAI",
        "A byte-pair table, not a trained model.",
        include_str!("../../track/models/LICENSE-clip"),
        "A byte-pair table, not a trained model",
    ),
    Model(
        "RNNoise 0.2",
        "voice denoise (media)",
        "BSD-3-Clause",
        "Xiph.Org rnnoise model data; Copyright (c) 2007-2017, 2024 Jean-Marc Valin, (c) 2023 Amazon, (c) 2017 \
         Mozilla, (c) 2005-2017 Xiph.Org Foundation, (c) 2003-2004 Mark Borgerding",
        "Trained on public datasets (RNNoise's datasets.txt).",
        include_str!("../../media/models/LICENSE-rnnoise"),
        "public datasets",
    ),
    Model(
        "vo-aacenc tables",
        "AAC Huffman codebooks of the AAC encoder (media)",
        "Apache-2.0",
        "VisualOn's AAC encoder (mstorsjo/vo-aacenc); Copyright 2003-2010 VisualOn",
        "Code tables, not a trained model.",
        include_str!("../../media/src/aacenc/NOTICE-vo-aacenc"),
        "Code tables, not a trained model",
    ),
];

/// Name, what it sets, version, source and copyright; licence text.
const FONTS: [(&str, &str, &str, &str); 2] = [
    (
        "Inter",
        "the interface's text",
        "4.001 (release 4.1), rsms/inter; Copyright (c) 2016 The Inter Project Authors",
        include_str!("../fonts/LICENSE-inter"),
    ),
    (
        "JetBrains Mono",
        "timecodes, numbers and paths",
        "2.304, JetBrains/JetBrainsMono; Copyright 2020 The JetBrains Mono Project Authors",
        include_str!("../fonts/LICENSE-jetbrains-mono"),
    ),
];

/// Windows: what X5Desk carries besides, as macOS's below.
#[cfg(windows)]
const LIBS: [(&str, &str, &str, &str, &str); 1] = [(
    "x5desk-obs.dll",
    "the OBS source plugin, beside x5desk.exe: Install in OBS copies it into OBS (obs)",
    "GPL-2.0-or-later",
    "built from this X5Desk's source, crate crates/obs (with crate live's obs.rs and obs_win.rs), public at \
     github.com/anlumo/X5Desk; Copyright 2026 Andreas Monitzer",
    include_str!("../../obs/LICENSE"),
)];

/// What X5Desk.app carries besides (macOS): name, what it serves, licence, version, source and copyright; licence
/// text (packaging/macos/syphon.sh checks Syphon's against the source's; the plugin's is crate obs's own).
#[cfg(target_os = "macos")]
const LIBS: [(&str, &str, &str, &str, &str); 2] = [
    (
        "Syphon",
        "the Syphon output (live)",
        "BSD-3-Clause AND BSD-2-Clause",
        "Syphon.framework built from Syphon/Syphon-Framework at f476167; Copyright 2010 bangnoise (Tom Butterworth) & \
         vade (Anton Marini), its Metal parts 2020-2023 Maxime Touroute & Philippe Chaurand (millumin.com), bangnoise \
         & vade",
        include_str!("../../live/LICENSE-syphon"),
    ),
    (
        "x5desk-obs.plugin",
        "the OBS source plugin, inside X5Desk.app: Install in OBS copies it into OBS (obs)",
        "GPL-2.0-or-later",
        "built from this X5Desk's source, crate crates/obs (with crate live's obs.rs, obs_mach.rs and obs_unix.rs), \
         public at github.com/anlumo/X5Desk; Copyright 2026 Andreas Monitzer",
        include_str!("../../obs/LICENSE"),
    ),
];

/// The design's icons: a warning, a chevron down and up.
const WARN: &str = "M12 3.5l9.5 16.5h-19z M12 10v4.5 M12 17.2v.3";
const DOWN: &str = "M6 9l6 6 6-6";
const UP: &str = "M6 15l6-6 6 6";

/// A row of About's tables: name, what it serves, licence, data, whether its data has terms to check; what shows
/// under it opened: source, what is known about the data, licence text.
struct Row<'a>(
    &'a str,
    &'a str,
    &'a str,
    &'a str,
    bool,
    Option<&'a str>,
    &'a str,
    &'a str,
);

pub struct Help {
    pub page: Page,
    /// the shared device and its driver
    gpu: String,
    os: String,
    /// About's row opened (models, then fonts), its licence text shown
    open: Option<usize>,
    text: bool,
    /// test hook: About scrolled to the row opened
    go: bool,
}

/// The app's name as its logo (docs/logo/logo.py, the same measures) at text size `px`: the o is a small sphere, its
/// equator solid, a meridian in three dashes a side.
fn wordmark(ui: &mut Ui, px: f32) {
    let f = semibold(px);
    let [x, d] = ["X", "Desk"].map(|s| ui.painter().layout_no_wrap(s.into(), f.clone(), TEXT));
    // the o's height in Inter and a bit over it, its side bearing, its overshoot under the baseline
    let (r, side, under) = (0.334 * px, 0.045 * px, 0.011 * px);
    let w = x.size().x + 2.0 * (r + side) + d.size().x;
    let (rect, res) = ui.allocate_exact_size(vec2(w, x.size().y), Sense::hover());
    res.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, "X5Desk"));
    let base = rect.top() + x.rows[0].pos.y + x.rows[0].glyphs[0].pos.y;
    let c = pos2(rect.left() + x.size().x + side + r, base + under - r);
    let p = ui.painter();
    p.galley(rect.min, x, TEXT);
    p.galley(pos2(c.x + r + side, rect.top()), d, TEXT);
    let (outer, inner) = (0.2 * r, 0.1 * r);
    let r = r - outer / 2.0;
    p.circle_stroke(c, r, (outer, TEXT));
    p.add(egui::epaint::EllipseShape::stroke(
        c,
        vec2(r, 0.38 * r),
        (inner, TEXT),
    ));
    for half in [-90.0f32, 90.0] {
        for (a, b) in [(35.0, 58.0), (81.0, 99.0), (122.0, 145.0)] {
            let l = (0..=8).map(|i| {
                let t = (half + a + (b - a) * i as f32 / 8.0).to_radians();
                c + vec2(0.42 * r * t.cos(), r * t.sin())
            });
            p.add(egui::Shape::line(l.collect(), (inner, TEXT)));
        }
    }
}

impl Help {
    /// `h`: the test hook's `help=` ([`hook`]): its page, About's row opened with its licence text and scrolled to.
    pub fn new(g: &video::Gpu, h: Option<&str>) -> Help {
        let i = g.adapter.get_info();
        #[cfg(not(target_os = "macos"))]
        let rel = |f: &str, k: &str| {
            let s = std::fs::read_to_string(f).unwrap_or_default();
            let v = s
                .lines()
                .find_map(|l| l.strip_prefix(k))
                .map(|v| v.trim_matches('"').to_owned());
            v.unwrap_or_else(|| s.trim().to_owned())
        };
        let (page, open) = hook(h.unwrap_or(""));
        Help {
            page,
            gpu: format!("{}, {}", i.name, crate::settings::driver(&i)),
            #[cfg(not(target_os = "macos"))]
            os: format!(
                "{}, Linux {}",
                rel("/etc/os-release", "PRETTY_NAME="),
                rel("/proc/sys/kernel/osrelease", "")
            ),
            // the version is the <string> after the ProductVersion key
            #[cfg(target_os = "macos")]
            os: format!(
                "macOS {}",
                std::fs::read_to_string("/System/Library/CoreServices/SystemVersion.plist")
                    .ok()
                    .and_then(|s| {
                        let v = s.split("<key>ProductVersion</key>").nth(1)?;
                        Some(v.split("<string>").nth(1)?.split('<').next()?.to_owned())
                    })
                    .unwrap_or_default()
            ),
            open,
            text: open.is_some(),
            go: open.is_some(),
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        // the design's list is 250 wide, 220 at least
        let w = if ui.available_width() >= 810.0 {
            250.0
        } else {
            220.0
        };
        egui::Panel::left("help pages")
            .resizable(false)
            .exact_size(w)
            .frame(egui::Frame::new().fill(PANEL))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| {
                        egui::Frame::new()
                            .inner_margin(Margin::symmetric(12, 14))
                            .show(ui, |ui| self.list(ui))
                    })
            });
        egui::CentralPanel::no_frame().show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink(false)
                .show(ui, |ui| {
                    egui::Frame::new()
                        .inner_margin(Margin {
                            left: 28,
                            right: 28,
                            top: 16,
                            bottom: 24,
                        })
                        .show(ui, |ui| match self.page {
                            Page::About => self.about(ui),
                            p => self.place(ui, p),
                        })
                })
        });
    }

    /// The pages, each with what it holds.
    fn list(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            ui.label(RichText::new(t("Help")).font(semibold(20.0)).color(TEXT));
        });
        ui.add_space(8.0);
        for (p, title, sub, _) in PAGES {
            let on = p == self.page;
            let w = ui.available_width();
            let lay = |s: String, f: FontId, c| ui.painter().layout(s, f, c, w - 16.0);
            let a = lay(
                t(title).into(),
                medium(13.0),
                if on { TEXT } else { SECOND },
            );
            let b = lay(para(sub), FontId::proportional(12.0), QUIET);
            let h = 14.0 + a.size().y + 1.0 + b.size().y;
            let (r, res) = ui.allocate_exact_size(vec2(w, h), Sense::click());
            res.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, t(title)));
            if on || res.hovered() {
                ui.painter()
                    .rect_filled(r, 7.0, if on { RAISED } else { SURFACE });
            }
            let at = r.min + vec2(8.0, 7.0);
            ui.painter().galley(at, a.clone(), TEXT);
            ui.painter()
                .galley(at + vec2(0.0, a.size().y + 1.0), b, QUIET);
            if res
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                self.page = p;
            }
        }
    }

    /// A place's page: its paragraphs, its keys beside them when they fit (else under them); the Keys page: every
    /// place's keys.
    fn place(&mut self, ui: &mut Ui, p: Page) {
        let (intro, head, paras) = guide(p);
        let title = p.title();
        let text = |ui: &mut Ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.label(RichText::new(t(title)).font(semibold(20.0)).color(TEXT));
                ui.add(Label::new(RichText::new(t(intro)).size(12.0).color(QUIET)).wrap());
            });
            for (h, s) in paras {
                let f = |font_id, color| TextFormat {
                    font_id,
                    color,
                    line_height: Some(19.5),
                    ..Default::default()
                };
                let mut job = LayoutJob::default();
                job.append(&format!("{}.", t(h)), 0.0, f(semibold(13.0), TEXT));
                job.append(
                    &format!(" {}", para(s)),
                    0.0,
                    f(FontId::proportional(13.0), SECOND),
                );
                ui.add(Label::new(job).wrap());
            }
        };
        let w = ui.available_width();
        if p == Page::Keys {
            ui.set_max_width(ui.available_width().min(1060.0));
            text(ui);
            ui.add_space(4.0);
            keys(ui);
            return;
        }
        let keys = !rows(Some(title)).is_empty();
        if keys && w >= 420.0 + 24.0 + 260.0 {
            let aw = (w - 24.0 - 740.0).clamp(260.0, 340.0);
            let tw = (w - 24.0 - aw).min(740.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 24.0;
                let col = Layout::top_down(Align::Min);
                ui.allocate_ui_with_layout(vec2(tw, 0.0), col, |ui| {
                    ui.set_width(tw);
                    text(ui)
                });
                ui.allocate_ui_with_layout(vec2(aw, 0.0), col, |ui| {
                    ui.set_width(aw);
                    if card(ui, head, Some(title), true) {
                        self.page = Page::Keys
                    }
                });
            });
        } else {
            ui.set_max_width(ui.available_width().min(740.0));
            text(ui);
            if keys {
                ui.add_space(14.0);
                if card(ui, head, Some(title), true) {
                    self.page = Page::Keys
                }
            }
        }
    }

    fn about(&mut self, ui: &mut Ui) {
        ui.set_max_width(ui.available_width().min(1060.0));
        let w = ui.available_width();
        ui.spacing_mut().item_spacing.y = 12.0;
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            wordmark(ui, 34.0);
            ui.add_space(8.0);
            ui.label(RichText::new(t("About")).font(semibold(20.0)).color(TEXT));
            let s = guide(Page::About).0;
            ui.add(Label::new(RichText::new(t(s)).color(SECOND)).wrap());
        });
        let facts = [
            (
                "X5Desk",
                tr!(
                    "{version}, license {id}",
                    version = env!("CARGO_PKG_VERSION"),
                    id = env!("CARGO_PKG_LICENSE")
                ),
                false,
            ),
            ("Built with", env!("X5_RUSTC").into(), true),
            ("Graphics", self.gpu.clone(), false),
            ("System", self.os.clone(), false),
            ("Libraries", env!("X5_DEPS").into(), true),
        ];
        let pt = ui.painter().clone();
        let lw = |ks: &[usize]| {
            ks.iter()
                .map(|&k| {
                    let s = t(facts[k].0).to_owned();
                    pt.layout_no_wrap(s, FontId::proportional(12.0), QUIET)
                        .size()
                        .x
                })
                .fold(0.0, f32::max)
                .ceil()
        };
        let fact = |k: usize| {
            let (_, v, mono) = &facts[k];
            let s = RichText::new(v.as_str()).color(if k == 4 { SECOND } else { TEXT });
            match mono {
                true => s.font(FontId::monospace(12.0)),
                false => s.size(12.0),
            }
        };
        let label = |k: usize| RichText::new(t(facts[k].0)).size(12.0).color(QUIET);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing = vec2(16.0, 6.0);
            // four columns as the design has them, two in a narrow window
            let (a, b) = (lw(&[0, 2, 4]), lw(&[1, 3]));
            let v = (w - a - b - 48.0) / 2.0;
            if v >= 180.0 {
                for [k, j] in [[0, 1], [2, 3]] {
                    ui.horizontal_top(|ui| {
                        cell(ui, a, label(k));
                        cell(ui, v, fact(k));
                        cell(ui, b, label(j));
                        cell(ui, v, fact(j));
                    });
                }
                ui.horizontal_top(|ui| {
                    cell(ui, a, label(4));
                    cell(ui, w - a - 16.0, fact(4));
                });
            } else {
                let a = lw(&[0, 1, 2, 3, 4]);
                for k in 0..facts.len() {
                    ui.horizontal_top(|ui| {
                        cell(ui, a, label(k));
                        cell(ui, w - a - 16.0, fact(k));
                    });
                }
            }
        });
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            let head = RichText::new(t("Bundled models and tables"))
                .font(semibold(15.0))
                .color(TEXT);
            // the warning sign, then its meaning: added the other way round from the right
            let legend = |ui: &mut Ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let s = "data with terms to check before any commercial use";
                let s = RichText::new(t(s)).size(12.0).color(QUIET);
                let sign = |ui: &mut Ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
                    icon(ui.painter(), r, WARN, 1.75, SECOND);
                };
                if ui.layout().main_dir() == egui::Direction::RightToLeft {
                    ui.label(s);
                    sign(ui)
                } else {
                    sign(ui);
                    ui.label(s);
                }
            };
            if w >= 620.0 {
                ui.horizontal(|ui| {
                    ui.label(head);
                    ui.with_layout(Layout::right_to_left(Align::Center), legend);
                });
            } else {
                ui.label(head);
                ui.horizontal(legend);
            }
            let rows: Vec<Row> = (MODELS.iter())
                .map(|m| {
                    let n = t(m.4);
                    let (warn, n) = n.strip_prefix("⚠ ").map_or((false, n), |n| (true, n));
                    Row(t(m.0), t(m.1), m.2, t(m.6), warn, Some(t(m.3)), n, m.5)
                })
                .collect();
            let head = ["Model", "Used for", "License", "Training data"];
            self.table(ui, head, &rows, 0);
        });
        let s = "Person re-identification (track) uses no model: LOMO, a hand-made appearance feature from Liao et \
                 al., \"Person Re-identification by Local Maximal Occurrence Representation and Metric Learning\" \
                 (CVPR 2015, arXiv:1406.4216), written for this app from the paper, with no weights and no training \
                 data. It replaces OSNet-AIN, whose training data (MSMT17) is for research use only.";
        ui.add(Label::new(RichText::new(t(s)).size(12.0).color(QUIET)).wrap());
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.add_space(4.0);
            ui.label(
                RichText::new(t("Bundled fonts"))
                    .font(semibold(15.0))
                    .color(TEXT),
            );
            let rows: Vec<Row> = (FONTS.iter())
                .map(|f| Row(f.0, t(f.1), "OFL-1.1", t(f.2), false, None, "", f.3))
                .collect();
            let head = ["Font", "Used for", "License", "Version and source"];
            self.table(ui, head, &rows, MODELS.len());
        });
        #[cfg(any(target_os = "macos", windows))]
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.add_space(4.0);
            ui.label(
                RichText::new(t("Bundled libraries"))
                    .font(semibold(15.0))
                    .color(TEXT),
            );
            let rows: Vec<Row> = (LIBS.iter())
                .map(|l| Row(l.0, t(l.1), l.2, t(l.3), false, None, "", l.4))
                .collect();
            let head = ["Library", "Used for", "License", "Version and source"];
            self.table(ui, head, &rows, MODELS.len() + FONTS.len());
        });
    }

    /// The design's table of About: a row each, opened by a click (one at a time) for its source, data and licence text
    /// (`base`: the first row's index among all rows). Narrower than the columns need, a row's cells go under each
    /// other.
    fn table(&mut self, ui: &mut Ui, head: [&str; 4], rows: &[Row], base: usize) {
        let w = ui.available_width();
        let mono = FontId::monospace(12.0);
        let lw = (rows.iter())
            .map(|r| {
                ui.painter()
                    .layout_no_wrap(r.2.into(), mono.clone(), TEXT)
                    .size()
                    .x
            })
            .fold(70.0, f32::max)
            .ceil();
        // the name, what it serves and the data share the rest 1.1 : 1.3 : 1.8, as the design's columns
        let rest = w - lw - 28.0 - 4.0 * 12.0;
        let wide = rest >= 360.0;
        let [wn, wu, wd] = [1.1, 1.3, 1.8].map(|k| (rest * k / 4.2).floor());
        let line = |ui: &mut Ui, c| {
            let y = ui.cursor().top();
            ui.painter().hline(ui.max_rect().x_range(), y, (1.0, c));
        };
        let data = |ui: &mut Ui, w: f32, r: &Row| {
            ui.allocate_ui_with_layout(vec2(w, 0.0), Layout::left_to_right(Align::Min), |ui| {
                ui.set_width(w);
                ui.spacing_mut().item_spacing.x = 6.0;
                if r.4 {
                    let (q, _) = ui.allocate_exact_size(vec2(14.0, 15.0), Sense::hover());
                    let q = Rect::from_min_size(q.min + vec2(0.0, 1.0), vec2(14.0, 14.0));
                    icon(ui.painter(), q, WARN, 1.75, TEXT);
                }
                ui.add(Label::new(RichText::new(r.3).size(12.0).color(SECOND)).wrap());
            });
        };
        ui.spacing_mut().item_spacing.y = 0.0;
        if wide {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                for (s, w) in head.iter().zip([wn, wu, lw, wd]) {
                    let s = RichText::new(t(s).to_uppercase())
                        .font(semibold(11.0))
                        .color(QUIET)
                        .extra_letter_spacing(0.6);
                    cell(ui, w, s);
                }
            });
            ui.add_space(6.0);
            line(ui, LINE);
        }
        for (i, r) in rows.iter().enumerate() {
            let k = base + i;
            let on = self.open == Some(k);
            let top = ui.cursor().min;
            ui.add_space(6.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                let name = RichText::new(r.0).font(semibold(12.0)).color(TEXT);
                if wide {
                    cell(ui, wn, name);
                    cell(ui, wu, RichText::new(r.1).size(12.0).color(SECOND));
                    cell(ui, lw, RichText::new(r.2).font(mono.clone()).color(TEXT));
                    data(ui, wd, r);
                } else {
                    let w = w - 28.0 - 12.0;
                    ui.allocate_ui_with_layout(vec2(w, 0.0), Layout::top_down(Align::Min), |ui| {
                        ui.set_width(w);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let mut job = LayoutJob::default();
                        let f = |font_id, color| TextFormat {
                            font_id,
                            color,
                            ..Default::default()
                        };
                        job.append(r.0, 0.0, f(semibold(12.0), TEXT));
                        job.append(&format!(" · {}", r.2), 0.0, f(mono.clone(), TEXT));
                        ui.add(Label::new(job).wrap());
                        ui.add(Label::new(RichText::new(r.1).size(12.0).color(SECOND)).wrap());
                        data(ui, w, r);
                    });
                }
            });
            ui.add_space(6.0);
            let row = Rect::from_min_max(top, egui::pos2(top.x + w, ui.cursor().top()));
            let res = ui.interact(row, egui::Id::unique(("help row", k)), Sense::click());
            let tip = match on {
                true => tr!("Hide {name}: source and data", name = r.0),
                false => tr!("Show {name}: source and data", name = r.0),
            };
            res.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, &tip));
            let c = if res.hovered() { TEXT } else { SECOND };
            let q = Rect::from_min_size(
                egui::pos2(row.right() - 21.0, row.top() + 8.0),
                vec2(14.0, 14.0),
            );
            icon(ui.painter(), q, if on { UP } else { DOWN }, 2.0, c);
            if res
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
            {
                (self.open, self.text, self.go) = (if on { None } else { Some(k) }, false, false);
            }
            line(ui, DIVIDER);
            if self.open != Some(k) {
                continue;
            }
            ui.add_space(6.0);
            let r2 = egui::Frame::new()
                .fill(SURFACE)
                .stroke((1.0, DIVIDER))
                .corner_radius(8)
                .inner_margin(Margin::symmetric(12, 10))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 6.0;
                    for (s, c) in [(r.5.unwrap_or(""), QUIET), (r.6, SECOND)] {
                        if !s.is_empty() {
                            ui.add(Label::new(RichText::new(s).size(12.0).color(c)).wrap());
                        }
                    }
                    let s = tr!("{name} license text", name = r.0);
                    if small(ui, &s, self.text).clicked() {
                        self.text = !self.text
                    }
                    if self.text {
                        let s = RichText::new(r.7).monospace().size(11.0).color(SECOND);
                        ui.add(Label::new(s).wrap());
                    }
                })
                .response
                .rect;
            ui.add_space(6.0);
            if self.go {
                let a = egui::style::ScrollAnimation::none();
                ui.scroll_to_rect_animation(row.union(r2), Some(Align::TOP), a);
            }
        }
    }
}

/// Every place's keys, a card each, in two columns when they fit; the window's, then the menu commands' last.
fn keys(ui: &mut Ui) {
    let mut places: Vec<Option<&str>> = vec![];
    for k in KEYS {
        if !places.contains(&Some(k.0)) {
            places.push(Some(k.0))
        }
    }
    places.push(None);
    let n = if ui.available_width() >= 2.0 * 300.0 + 16.0 {
        2
    } else {
        1
    };
    ui.spacing_mut().item_spacing = vec2(16.0, 16.0);
    ui.columns(n, |c| {
        // each card into the shorter column
        let mut h = [0; 2];
        for p in places {
            let i = (n == 2 && h[1] < h[0]) as usize;
            h[i] += 2 + rows(p).len();
            card(&mut c[i], p.unwrap_or(MENU), p, false);
        }
    });
}

/// The Keys page's card of the menus' commands' keys.
const MENU: &str = "Menu commands";

/// A keys card's rows, key and what (source texts): `place`'s own ([`KEYS`]), then the menus' commands' with it
/// (`menu::help_rows`, built once: Undo and Redo on Edit's; on macOS their first key as the bar shows it,
/// `menu::mac::relabel`); with none the menus' commands' of no place (Keys page's last card).
fn rows(place: Option<&str>) -> Vec<(String, &'static str)> {
    static MENU: std::sync::LazyLock<Vec<crate::menu::Row>> =
        std::sync::LazyLock::new(|| crate::menu::help_rows(crate::menu::OS));
    let own = (KEYS.iter())
        .filter(|k| Some(k.0) == place)
        .map(|k| (t(k.1).to_string(), k.2));
    // macOS: the keys as the bar shows them, AppKit's localisation for the keyboard layout included
    #[cfg(target_os = "macos")]
    let shown = |r: &crate::menu::Row| crate::menu::mac::relabel(r.id, &r.keys);
    #[cfg(not(target_os = "macos"))]
    let shown = |_: &crate::menu::Row| None;
    let menu = (MENU.iter())
        .filter(|r| r.tag == place)
        .map(|r| (shown(r).unwrap_or_else(|| r.keys.clone()), r.title));
    own.chain(menu).collect()
}

/// `s` wrapped in a column `w` wide.
fn cell(ui: &mut Ui, w: f32, s: impl Into<egui::WidgetText>) {
    ui.allocate_ui_with_layout(vec2(w, 0.0), Layout::top_down(Align::Min), |ui| {
        ui.set_width(w);
        ui.add(Label::new(s).wrap());
    });
}

/// The design's keys card: `head` in small caps over `place`'s keys ([`rows`]; none: the menus' commands'); `more`: the
/// link to every place's keys, true when clicked.
fn card(ui: &mut Ui, head: &str, place: Option<&str>, more: bool) -> bool {
    let mut go = false;
    let rows = rows(place);
    egui::Frame::new()
        .fill(SURFACE)
        .stroke((1.0, DIVIDER))
        .corner_radius(10)
        .inner_margin(Margin::symmetric(16, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 10.0;
            caps(ui, head);
            let w = ui.available_width();
            let mono = FontId::monospace(12.0);
            // the keys' column as wide as its widest, at most two fifths of the card
            let kw = (rows.iter())
                .map(|k| {
                    ui.painter()
                        .layout_no_wrap(k.0.clone(), mono.clone(), TEXT)
                        .size()
                        .x
                })
                .fold(0.0, f32::max)
                .min(w * 0.4)
                .ceil();
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing = vec2(14.0, 8.0);
                for (k, d) in &rows {
                    ui.horizontal_top(|ui| {
                        cell(ui, kw, RichText::new(k).font(mono.clone()).color(TEXT));
                        let s = RichText::new(t(d)).size(12.0).color(SECOND);
                        ui.add(Label::new(s).wrap());
                    });
                }
            });
            let note = match place {
                Some("Viewer") => "The Viewer's keys act while no field or button has the focus and no menu is open.",
                Some("Edit") => {
                    "The keys without {cmd} act while no field or button has the focus and no menu is open; in a \
                     text field {cmd}+Z and {cmd}+Shift+Z undo and redo the typing."
                }
                _ => "",
            };
            if !note.is_empty() {
                ui.add(Label::new(RichText::new(para(note)).size(12.0).color(QUIET)).wrap());
            }
            if more {
                let s = RichText::new(t("Every place's keys: Keyboard and mouse"))
                    .size(12.0)
                    .color(TEXT)
                    .underline();
                go = ui
                    .add(Label::new(s).sense(Sense::click()))
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked();
            }
        });
    go
}

/// A small button of the design, 26 tall: `s` and a chevron, turned up while `on`.
fn small(ui: &mut Ui, s: &str, on: bool) -> egui::Response {
    let g = ui.painter().layout_no_wrap(s.into(), medium(12.0), TEXT);
    let (r, res) = ui.allocate_exact_size(vec2(g.size().x + 20.0 + 18.0, 26.0), Sense::click());
    res.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, s));
    let p = ui.painter();
    let fill = if res.hovered() { LINE } else { RAISED };
    p.rect(r, 7.0, fill, (1.0, LINE), egui::StrokeKind::Inside);
    p.galley(
        egui::pos2(r.left() + 10.0, r.center().y - g.size().y / 2.0),
        g.clone(),
        TEXT,
    );
    let q = Rect::from_center_size(egui::pos2(r.right() - 16.0, r.center().y), vec2(12.0, 12.0));
    icon(p, q, if on { UP } else { DOWN }, 2.0, SECOND);
    res.on_hover_cursor(egui::CursorIcon::PointingHand)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every place of the rail has its page, every page its text, every hook name of before its page, every model, font
    /// and library its licence text.
    #[test]
    fn pages() {
        assert_eq!(Page::parse("about"), Some(Page::About));
        assert_eq!(Page::parse("Keyboard and mouse"), Some(Page::Keys));
        assert_eq!(Page::parse("nope"), None);
        for (p, ..) in PAGES {
            assert_eq!(PAGES[p as usize].0, p);
        }
        // every place of the rail but Help itself, and the Viewer, the Library's open item
        let places = (crate::PLACES.iter().map(|p| p.0)).filter(|p| *p != "Help");
        for s in places.chain(["Viewer"]) {
            assert!(Page::parse(s).is_some_and(|p| p.title() == s), "{s}");
        }
        for (p, ..) in PAGES {
            let (intro, head, paras) = guide(p);
            assert!(!intro.is_empty(), "{p:?}");
            let keys = KEYS.iter().any(|k| k.0 == p.title());
            assert_eq!(keys, !head.is_empty(), "{p:?}");
            assert!(
                matches!(p, Page::Keys | Page::About) || paras.len() >= 4,
                "{p:?}"
            );
        }
        // the Viewer as HelpViewer draws it, its keys beside
        let v: Vec<&str> = guide(Page::Viewer).2.iter().map(|p| p.0).collect();
        for h in [
            "Playing",
            "View",
            "Stabilize",
            "Follow a subject",
            "Auto framing",
            "Privacy",
        ] {
            assert!(v.contains(&h), "{h}");
        }
        // the hook names of before, and the rows the hook opens
        for (s, p) in [
            ("keys", Page::Keys),
            ("library", Page::Library),
            ("editor", Page::Edit),
            ("lab", Page::Edit),
            ("camera", Page::Camera),
            ("capture", Page::Camera),
            ("live", Page::Stream),
            ("export", Page::Viewer),
            ("settings", Page::Settings),
            ("about", Page::About),
        ] {
            assert_eq!(Page::parse(s), Some(p), "{s}");
        }
        for m in &MODELS {
            assert!(
                m.5.len() > 900 && (m.5.contains("Copyright") || m.5.contains("License")),
                "{}",
                m.0
            );
            assert!(!m.6.is_empty() && !m.6.starts_with('⚠'), "{}", m.0);
        }
        for f in &FONTS {
            assert!(f.3.contains("SIL OPEN FONT LICENSE Version 1.1"), "{}", f.0);
        }
        // Syphon's notice: its License.txt (3-clause) and the Metal files' header (2-clause), as the column says
        #[cfg(target_os = "macos")]
        for k in [
            "Copyright 2010 bangnoise",
            "Copyright 2020-2023 Maxime Touroute",
            "in binary form",
        ] {
            assert!(LIBS[0].4.contains(k), "{k}");
        }
        #[cfg(target_os = "macos")]
        assert_eq!(LIBS[0].2, "BSD-3-Clause AND BSD-2-Clause");
        // the OBS plugin X5Desk carries (macOS, Windows): built from crate obs (the column names the crate), the GPL,
        // its full text, where its source is
        #[cfg(any(target_os = "macos", windows))]
        {
            let p = LIBS.last().unwrap();
            let n = ["x5desk-obs.plugin", "x5desk-obs.dll"][cfg!(windows) as usize];
            assert_eq!((p.0, p.2), (n, "GPL-2.0-or-later"));
            assert!(p.1.ends_with(" (obs)"), "{}", p.1);
            assert!(
                p.3.contains("github.com/anlumo/X5Desk") && p.3.contains("crates/obs"),
                "{}",
                p.3
            );
            assert!(
                p.4.contains("GNU GENERAL PUBLIC LICENSE") && p.4.contains("Version 2, June 1991")
            );
            assert!(p.4.contains("END OF TERMS AND CONDITIONS") && p.4.len() > 17000);
        }
        // the Stream page as this system has it: on macOS our plugin and Syphon, the PipeWire camera and Webcam Mode on
        // Linux alone, never what another system has
        let stream = guide(Page::Stream)
            .2
            .iter()
            .map(|p| p.1)
            .collect::<String>();
        assert!(stream.contains("X5 Camera (X5Desk)"));
        assert_eq!(
            stream.contains("Install in OBS"),
            !cfg!(target_os = "linux")
        );
        assert_eq!(stream.contains("x5desk-obs.dll"), cfg!(windows));
        let mac = [
            "x5desk-obs.plugin",
            "on OBS's OpenGL or Metal renderer",
            "Syphon Client",
            "[X5Desk] view",
            "Allow Transparency",
        ];
        for k in mac {
            assert_eq!(stream.contains(k), cfg!(target_os = "macos"), "{k}");
        }
        for k in ["x5desk-obs.so", "PipeWire camera", "Webcam Mode"] {
            assert_eq!(stream.contains(k), cfg!(target_os = "linux"), "{k}");
        }
        for k in ["macOS Audio Capture", "Linux only"] {
            assert!(!stream.contains(k), "{k}");
        }
        assert!(env!("X5_DEPS").contains("eframe 0.37"));
    }

    /// The shortcuts name the modifier egui's `command` is on this system, the keys table and the texts alike, and the
    /// menus' rows (`menu::help_rows`) the one of each OS.
    #[test]
    fn modifier() {
        let (on, off) = match cfg!(target_os = "macos") {
            true => ("Cmd+", "Ctrl+"),
            false => ("Ctrl+", "Cmd+"),
        };
        // Undo's row is the menus' (their table's), on the Edit card
        assert!(
            rows(Some("Edit"))
                .iter()
                .any(|k| k.0 == format!("{on}Z") && k.1 == "Undo")
        );
        use crate::menu::Os;
        for (os, off) in [
            (Os::Mac, "Ctrl+"),
            (Os::Linux, "Cmd+"),
            (Os::Windows, "Cmd+"),
        ] {
            for r in &crate::menu::help_rows(os) {
                assert!(!r.keys.contains(off), "{os:?}: {r:?}");
            }
        }
        let texts: Vec<String> = (PAGES.iter())
            .flat_map(|p| {
                let (a, b, c) = guide(p.0);
                [a, b, p.2]
                    .into_iter()
                    .chain(c.iter().flat_map(|x| [x.0, x.1]))
            })
            .map(para)
            .collect();
        for t in KEYS
            .iter()
            .map(|k| k.1)
            .chain(texts.iter().map(|s| s.as_str()))
        {
            assert!(!t.contains(off) && !t.contains("{cmd}"), "{t}");
        }
        assert!(para(PAGES[0].2).contains(&format!("{on}Plus")));
        assert!((guide(Page::Library).2.iter()).any(|t| para(t.1).contains(&format!("{on}click"))));
    }

    /// The menus' commands on Help's cards (`menu::help_rows`), for each OS: exactly the table's items whose key there
    /// has Cmd, Ctrl, Control or Alt, or is a function key, with its second keys (Shift alone, as Shift+←, is none of
    /// them), on macOS AppKit's own items of the bar too (Hide, Hide Others, Minimize) and X5Desk Help's row saying
    /// what Cmd-? does there, elsewhere F10's row, which opens the logo's menu; no key of theirs on a card twice, nor
    /// on a card beside a row of its own (`KEYS`); Undo and Redo on the Edit card, the rest on the Keys page's Menu
    /// commands card.
    #[test]
    fn menu_card() {
        use crate::menu::{Cmd, F10, HELP_MAC, Os, help_rows, items};
        for os in [Os::Mac, Os::Linux, Os::Windows] {
            let mut rows = help_rows(os);
            let mac = os == Os::Mac;
            // off macOS F10's, the logo's menu, last: no item's
            if !mac {
                let r = rows.pop().unwrap();
                assert_eq!(
                    (r.keys.as_str(), r.title, r.tag),
                    ("F10", "Open the menu", None)
                );
            }
            assert!(rows.iter().all(|r| r.id != F10.0), "{os:?}");
            // the rows as a multiset: each such item's title once (macOS's Help row its own), with its key first
            let title = |i: &crate::menu::Item| match i.cmd() {
                Some(Cmd::Help) if mac => HELP_MAC,
                _ => i.title,
            };
            let mut want: Vec<(&str, String)> = items()
                .filter(|i| !i.mac_only || mac)
                .filter_map(|i| Some((title(i), i.keys.on(os).filter(|k| !k.bare())?.text(os))))
                .collect();
            let mut got: Vec<(&str, String)> = (rows.iter())
                .map(|r| (r.title, r.keys.split(", ").next().unwrap().to_string()))
                .collect();
            want.sort();
            got.sort();
            assert_eq!(got, want, "{os:?}: {rows:#?}");
            let row = |t: &str| {
                rows.iter()
                    .find(|r| r.title == t)
                    .unwrap_or_else(|| panic!("{t}"))
            };
            let (z, y) = if mac {
                ("Cmd+Z", "Cmd+Shift+Z, Cmd+Y")
            } else {
                ("Ctrl+Z", "Ctrl+Shift+Z, Ctrl+Y")
            };
            assert_eq!(
                (row("Undo").keys.as_str(), row("Undo").tag),
                (z, Some("Edit"))
            );
            assert_eq!(
                (row("Redo").keys.as_str(), row("Redo").tag),
                (y, Some("Edit"))
            );
            let (full, help) = if mac {
                ("Control+Cmd+F", "Cmd+?")
            } else {
                ("F11", "F1")
            };
            assert_eq!(row("Enter Full Screen").keys, full);
            assert_eq!(row(if mac { HELP_MAC } else { "X5Desk Help" }).keys, help);
            let refresh = if mac { "Cmd+R" } else { "Ctrl+R, F5" };
            assert_eq!(row("Refresh").keys, refresh);
            // Find… on the Menu commands card
            let find = if mac { "Cmd+F" } else { "Ctrl+F" };
            assert_eq!((row("Find…").keys.as_str(), row("Find…").tag), (find, None));
            assert_eq!(
                row("Zoom In").keys,
                if mac {
                    "Cmd+Plus, Cmd+="
                } else {
                    "Ctrl+Plus, Ctrl+="
                }
            );
            assert!(
                rows.iter()
                    .all(|r| r.tag.is_none() || r.tag == Some("Edit"))
            );
            // AppKit's rows on macOS alone (the bar's Hide, Hide Others, Minimize); no plain key (Delete, Space, ←,
            // Shift+←)
            let appkit = [
                ("Hide X5Desk", "Cmd+H"),
                ("Hide Others", "Option+Cmd+H"),
                ("Minimize", "Cmd+M"),
            ];
            for (t, k) in appkit {
                match mac {
                    true => assert_eq!((row(t).keys.as_str(), row(t).tag), (k, None)),
                    false => assert!(rows.iter().all(|r| r.title != t), "{os:?}: {t}"),
                }
            }
            for t in ["Delete", "Play", "Back One Second", "Take Photo"] {
                assert!(rows.iter().all(|r| r.title != t), "{t}");
            }
            // each row names its item
            for r in &rows {
                assert!(crate::menu::find(r.id).is_some(), "{r:?}");
            }
        }
        // per card on this OS: the menus' keys once, and none of a row of the card's own
        let split = |k: &str| -> Vec<String> {
            k.split(", ")
                .flat_map(|x| x.split(" / "))
                .map(String::from)
                .collect()
        };
        let mut places: Vec<Option<&str>> = KEYS.iter().map(|k| Some(k.0)).collect();
        places.push(None);
        for p in places {
            let own: Vec<String> = KEYS
                .iter()
                .filter(|k| Some(k.0) == p)
                .flat_map(|k| split(k.1))
                .collect();
            let mut seen = std::collections::HashSet::new();
            for r in crate::menu::help_rows(crate::menu::OS)
                .iter()
                .filter(|r| r.tag == p)
            {
                for k in split(&r.keys) {
                    assert!(!own.contains(&k) && seen.insert(k.clone()), "{p:?}: {k}");
                }
            }
        }
        let edit: Vec<&str> = rows(Some("Edit")).iter().map(|r| r.1).collect();
        assert!(edit.contains(&"Undo") && edit.contains(&"Redo"), "{edit:?}");
        assert!(rows(None).iter().any(|r| r.1 == "Save Project"));
    }

    /// The test hook's page names and About's rows: today's, the old ones mapped, a model or font by part of its name.
    #[test]
    fn hooks() {
        assert_eq!(hook("about:TinyCLIP"), (Page::About, Some(7)));
        assert_eq!(hook("about:inter"), (Page::About, Some(MODELS.len())));
        #[cfg(target_os = "macos")]
        assert_eq!(
            hook("about:syphon"),
            (Page::About, Some(MODELS.len() + FONTS.len()))
        );
        #[cfg(target_os = "macos")]
        assert_eq!(
            hook("about:x5desk-obs"),
            (Page::About, Some(MODELS.len() + FONTS.len() + 1))
        );
        assert_eq!(hook("viewer"), (Page::Viewer, None));
        assert_eq!(hook("lab"), (Page::Edit, None));
        assert_eq!(hook(""), (Page::Keys, None));
    }

    /// The driver as wgpu reports it; Metal reports none, and no separator dangles then.
    #[test]
    fn driver() {
        let i = |d: &str, v: &str, b| wgpu::AdapterInfo {
            name: "GPU".into(),
            driver: d.into(),
            driver_info: v.into(),
            ..wgpu::AdapterInfo::new(wgpu::DeviceType::IntegratedGpu, b)
        };
        let d = crate::settings::driver;
        assert_eq!(
            d(&i("radv", "Mesa 25.1.0", wgpu::Backend::Vulkan)),
            "radv Mesa 25.1.0"
        );
        assert_eq!(d(&i("radv", "", wgpu::Backend::Vulkan)), "radv");
        assert_eq!(d(&i("", "", wgpu::Backend::Metal)), "Metal");
    }
}
