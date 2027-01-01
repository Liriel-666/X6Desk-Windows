//! Player: one open work. The audio clock (or the silent fallback) is the master; the media thread (`clip`) decodes
//! ahead; each UI frame takes the newest frame due and draws it with crate stitch's preview at window size, or,
//! paused, the RAFT stitch of that frame made on a worker thread. The UI never paces playback. Stabilisation
//! (`gyro`) turns each frame's view by its pose: the preview applies orientation and rolling shutter; the RAFT stitch
//! applies the rolling shutter and the preview turns the resulting body-frame equirect.
//!
//! Subject tracking (`ai`): with tracking armed, a box dragged around a subject in the perspective view starts a run
//! from the frame shown, or on a paused frame a click in any view: its people and animals show boxed (found on a
//! thread, `ai::pick`), and the one clicked is tracked (off the boxes, `Ai::pick` searches around the click). The run's
//! states show under the seek bar, the box on the picture, and once it is over the view follows the subject (the follow
//! view the export takes). Auto framing follows the clip's auto framing the same way, its analysis run on first use and
//! kept. Privacy preview: the faces and licence plates of the paused frame blurred as the export blurs them. Auto edit
//! hands the clip to the editor.
//!
//! The library shares the player with the live output thread (`Arc<Mutex<Player>>`), which takes the frame due and
//! draws it on its own clock while the UI may not run (a hidden window); the audio player sits on a thread of its own
//! for that ([`Aud`]).

use crate::{
    Test, ai,
    clip::{self, Pic, Video},
    gyro::{self, Stab},
    l10n::t,
    library::Work,
    theme::{AMBER, OFF, QUIET, SECOND, TEXT, btn, caps},
    viewer,
};
use eframe::{egui, egui_wgpu::RenderState};
use media::{
    audio, foa,
    insv::{Meta, Trailer},
    mp4::{Codec, Mp4},
};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering::Relaxed},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
use stitch::{Calib, Ctx, Flow, Frame, Mode, Opts, Pose, Preview, Raft, Stitcher, View};
use video::Gpu;

/// The viewer's texture: egui samples it as sRGB values, which is what the preview writes into a non-sRGB target.
pub const FMT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// Highlight marks on the seek bar and the editor's timeline: white, on a dark halo over the tracking band's grey.
pub const MARK: egui::Color32 = crate::theme::TEXT;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Perspective,
    Panini,
    Equirect,
    Planet,
}

impl Look {
    pub const ALL: [(Look, &str); 4] = [
        (Look::Perspective, "Perspective"),
        (Look::Panini, "Panini"),
        (Look::Equirect, "Equirect"),
        (Look::Planet, "Tiny planet"),
    ];

    pub fn parse(s: &str) -> Option<Look> {
        Some(match s {
            "perspective" => Look::Perspective,
            "panini" => Look::Panini,
            "equirect" => Look::Equirect,
            "planet" => Look::Planet,
            _ => return None,
        })
    }

    pub fn view(self) -> View {
        let v = View::default();
        match self {
            Look::Perspective => View { fov: 100.0, ..v },
            Look::Panini => View {
                fov: 170.0,
                panini: 1.0,
                ..v
            },
            Look::Equirect => View {
                mode: Mode::Equirect,
                ..v
            },
            Look::Planet => View {
                mode: Mode::Planet,
                pitch: -90.0,
                fov: 280.0,
                ..v
            },
        }
    }

    /// Field of view range for scrolling.
    pub fn fov(self) -> (f32, f32) {
        match self {
            Look::Perspective => (20.0, 160.0),
            Look::Panini => (60.0, 300.0),
            Look::Equirect => (360.0, 360.0),
            Look::Planet => (90.0, 350.0),
        }
    }

    /// The picture's rect in `rect`: the equirect keeps its 2:1.
    pub fn fit(self, rect: egui::Rect) -> egui::Rect {
        match self {
            Look::Equirect => {
                let w = rect.width().min(rect.height() * 2.0);
                egui::Rect::from_center_size(rect.center(), egui::vec2(w, w / 2.0))
            }
            _ => rect,
        }
    }

    /// [`steer`] within the look's limits, back to its view.
    pub fn steer(self, ui: &egui::Ui, resp: &egui::Response, r: egui::Rect, v: &mut View) -> bool {
        steer(
            ui,
            resp,
            r,
            v,
            self == Look::Equirect,
            self.fov(),
            self.view(),
        )
    }
}

/// A drag turns `v` with the pointer (`sphere`: the equirect, 360° across), scrolling zooms within `lim`, a double
/// click resets it to `home`; true if it changed. `r`: the picture's rect.
pub fn steer(
    ui: &egui::Ui,
    resp: &egui::Response,
    r: egui::Rect,
    v: &mut View,
    sphere: bool,
    lim: (f32, f32),
    home: View,
) -> bool {
    let mut ch = false;
    if resp.dragged() {
        let d = resp.drag_delta();
        // degrees per point: the picture follows the pointer
        let k = if sphere { 360.0 } else { v.fov.min(180.0) } / r.width().max(1.0);
        v.yaw = (v.yaw - d.x * k).rem_euclid(360.0);
        v.pitch = (v.pitch + d.y * k).clamp(-90.0, 90.0);
        ch = true;
    }
    if resp.hovered() {
        let y = ui.input(|i| i.smooth_scroll_delta().y);
        if y != 0.0 {
            v.fov = (v.fov * (-y * 0.002).exp()).clamp(lim.0, lim.1);
            ch = true;
        }
    }
    if resp.double_clicked() {
        *v = home;
        ch = true;
    }
    ch
}

/// The Viewer's lens presets, after the X5's (its MegaView is our Wide). Each is a field of view and a projection on
/// `edit::Proj`'s axis (−Panini distance, 0 rectilinear, + the eye distance of a general perspective): the wider, the
/// further out, up to the tiny planet's stereographic. Without Dewarp Wide and Linear keep some of a fisheye's bend,
/// so their edges stretch less; Dewarp takes Linear to rectilinear and Wide, too wide for that, to Panini (verticals
/// and the horizon straight). Their views are what a flat export of them gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lens {
    Planet,
    Wide,
    Linear,
    Narrow,
}

/// A preset: name, hook id, field of view (°) and its zoom range, axis without and with Dewarp.
type Preset = (&'static str, &'static str, f32, [f32; 2], [f32; 2]);
/// In [`Lens`]' order.
const LENSES: [Preset; 4] = [
    ("Tiny Planet", "planet", 280.0, [90.0, 350.0], [1.0, 1.0]),
    ("Wide", "wide", 150.0, [100.0, 220.0], [0.5, -1.0]),
    ("Linear", "linear", 100.0, [50.0, 140.0], [0.25, 0.0]),
    ("Narrow", "narrow", 70.0, [30.0, 110.0], [0.0, 0.0]),
];

impl Lens {
    pub const ALL: [Lens; 4] = [Lens::Planet, Lens::Wide, Lens::Linear, Lens::Narrow];

    pub fn name(self) -> &'static str {
        LENSES[self as usize].0
    }

    pub fn parse(s: &str) -> Option<Lens> {
        Lens::ALL.into_iter().find(|l| LENSES[*l as usize].1 == s)
    }

    /// Dewarp changes it.
    pub fn bends(self) -> bool {
        let x = LENSES[self as usize].4;
        x[0] != x[1]
    }

    /// Its view, level ahead (the tiny planet looking down).
    pub fn view(self, dewarp: bool) -> View {
        let (_, _, fov, _, x) = LENSES[self as usize];
        let (v, x) = (View::default(), x[dewarp as usize]);
        let pitch = if self == Lens::Planet { -90.0 } else { 0.0 };
        if x > 0.0 {
            View {
                mode: Mode::Planet,
                pitch,
                fov,
                planet: x,
                ..v
            }
        } else if x < 0.0 {
            View {
                fov,
                panini: -x,
                ..v
            }
        } else {
            View { fov, ..v }
        }
    }

    pub fn fov(self) -> [f32; 2] {
        LENSES[self as usize].3
    }
}

/// How the Viewer shows a 360 picture: a lens preset with or without Dewarp, or the whole sphere (the equirect).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Eye {
    pub lens: Lens,
    pub dewarp: bool,
    pub sphere: bool,
}

/// Linear with Dewarp: the rectilinear view the player always opened with.
impl Default for Eye {
    fn default() -> Eye {
        Eye {
            lens: Lens::Linear,
            dewarp: true,
            sphere: false,
        }
    }
}

impl Eye {
    /// The `view=` hook's names: perspective is Linear with Dewarp, Panini Wide with Dewarp.
    pub fn of(l: Look) -> Eye {
        let e = Eye::default();
        match l {
            Look::Perspective => e,
            Look::Panini => Eye {
                lens: Lens::Wide,
                ..e
            },
            Look::Equirect => Eye { sphere: true, ..e },
            Look::Planet => Eye {
                lens: Lens::Planet,
                ..e
            },
        }
    }

    pub fn view(self) -> View {
        match self.sphere {
            true => Look::Equirect.view(),
            false => self.lens.view(self.dewarp),
        }
    }

    pub fn fov(self) -> [f32; 2] {
        if self.sphere {
            [360.0; 2]
        } else {
            self.lens.fov()
        }
    }

    pub fn name(self) -> &'static str {
        if self.sphere {
            "Equirect"
        } else {
            self.lens.name()
        }
    }

    /// Rectilinear: a box drawn on it is a subject (`ai::subject`).
    pub fn straight(self) -> bool {
        let v = self.view();
        v.mode == Mode::Perspective && v.panini == 0.0
    }

    /// The picture's rect in `rect`: the equirect keeps its 2:1.
    pub fn fit(self, rect: egui::Rect) -> egui::Rect {
        match self.sphere {
            true => Look::Equirect.fit(rect),
            false => rect,
        }
    }

    /// [`steer`] within the zoom range, back to the preset's view.
    pub fn steer(self, ui: &egui::Ui, resp: &egui::Response, r: egui::Rect, v: &mut View) -> bool {
        let [a, b] = self.fov();
        steer(ui, resp, r, v, self.sphere, (a, b), self.view())
    }

    /// `v` turned to `to`'s preset: its view facing `v`'s yaw; Dewarp alone keeps the pitch and the zoom too.
    pub fn turn(self, to: Eye, v: &View) -> View {
        let [a, b] = to.fov();
        let n = View {
            yaw: v.yaw,
            ..to.view()
        };
        match (self.lens == to.lens, self.sphere, to.sphere) {
            (true, false, false) => View {
                pitch: v.pitch,
                fov: v.fov.clamp(a, b),
                ..n
            },
            _ => n,
        }
    }
}

static SRC_ID: AtomicU64 = AtomicU64::new(1);

/// A playable video (the full-resolution files or the proxy): media thread, preview renderer, the lens bind groups
/// of every ring slot.
pub(crate) struct Src {
    pub(crate) id: u64,
    pub(crate) v: Video,
    pub(crate) pv: Preview,
    /// per lens: ring and rect in its pictures
    lens: [(usize, [u32; 4]); 2],
    bg: [Vec<stitch::Src>; 2],
    cal: Calib,
    fr: Frame,
    /// lens picture width of the file (`fr.w`, but for a reduced preview)
    full_w: f32,
    blend: f64,
    /// RAFT stitch size
    pano: [u32; 2],
    /// camera time of the first frame, µs (maps it onto the posed video)
    ff: u64,
}

impl Src {
    /// `iw`: lens picture width of the full-resolution files (the proxy's window shift depends on it).
    pub(crate) fn open(
        g: &Arc<Gpu>,
        cx: &Ctx,
        files: &[PathBuf],
        m: &Meta,
        iw: f32,
        div: u32,
        ctx: &egui::Context,
    ) -> Result<Src, String> {
        let c = ctx.clone();
        let v = Video::open(g, files, div, move || c.request_repaint())?;
        let cal = export::recorded_calibration(m)?;
        let [x, y, w, h] = v.view;
        let (lens, fr) = if v.rings.len() == 1 {
            // both lenses side by side, lens 0 left; the proxy's window sits ½(crop/w − crop/iw) calibration px off
            // the full-resolution one (crate stitch, `Frame::shift`)
            let w = w / 2;
            let d = -(m.crop / w as f32 - m.crop / iw) / 2.0;
            let r = [[x, y, w, h], [x + w, y, w, h]];
            let fr = Frame {
                w,
                h,
                crop: m.crop,
                shift: m.shift.map(|s| s + d),
            };
            ([(0, r[0]), (0, r[1])], fr)
        } else {
            // reversed dual track (#131 = 4): track 0 holds lens 1
            let r = (m.stream == 4) as usize;
            let fr = Frame {
                w,
                h,
                crop: m.crop,
                shift: m.shift,
            };
            ([(r, v.view), (1 - r, v.view)], fr)
        };
        let blend = m.blend.unwrap_or(6.0);
        let pv = Preview::new(cx, &cal, fr, blend, Some(0.1), FMT);
        let bg = lens.map(|(r, rect)| {
            (0..v.rings[r].slots() as u64)
                .map(|s| cx.rect(&v.rings[r].planes(s), rect))
                .collect()
        });
        // a lens's 200° across its picture: 360° need about 1.8 × its width
        let pw = ((fr.w as f32 * 1.8) as u32)
            .next_multiple_of(64)
            .clamp(1024, 5760);
        let full_w = if v.rings.len() == 1 { fr.w as f32 } else { v.full[0] as f32 };
        Ok(Src {
            id: SRC_ID.fetch_add(1, Relaxed),
            v,
            pv,
            lens,
            bg,
            cal,
            fr,
            full_w,
            blend,
            pano: [pw, pw / 2],
            // the `.lrv` has its own trailer
            ff: Trailer::open(&files[0])
                .ok()
                .map(|t| t.meta.first_frame)
                .filter(|&f| f > 0)
                .unwrap_or(m.first_frame),
        })
    }

    pub(crate) fn src(&self, p: &Pic) -> [&stitch::Src; 2] {
        [0, 1].map(|i| &self.bg[i][p.f[self.lens[i].0] as usize % self.bg[i].len()])
    }

    /// A RAFT job for `p`: its lens pictures copied into `snap` (made or remade to fit), stitched with the rolling-shutter
    /// term `rs`.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn job(
        &self,
        g: &Gpu,
        p: &Pic,
        rs: [glam::Vec3; 2],
        key: Key,
        snap: &mut Option<Snap>,
        reply: &mpsc::Sender<Reply>,
        ctx: &egui::Context,
    ) -> Job {
        let (w, h) = (self.fr.w, self.fr.h);
        // the lens planes as they are: R8 / RG8, or R16 / RG16 for P010 (H.265 Main 10)
        let deep = self.v.rings[0].deep();
        let (fy, fc, b) = match deep {
            true => (
                wgpu::TextureFormat::R16Unorm,
                wgpu::TextureFormat::Rg16Unorm,
                2,
            ),
            false => (
                wgpu::TextureFormat::R8Unorm,
                wgpu::TextureFormat::Rg8Unorm,
                1,
            ),
        };
        if snap
            .as_ref()
            .is_none_or(|x| (x.w, x.h, x.y[0].format()) != (w, h, fy))
        {
            let tex = |w, h, format| {
                g.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("raft input"),
                    size: wgpu::Extent3d {
                        width: w,
                        height: h,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                    view_formats: &[],
                })
            };
            let bpr = (w * b).next_multiple_of(256) as u64;
            *snap = Some(Snap {
                y: [0, 1].map(|_| tex(w, h, fy)),
                uv: [0, 1].map(|_| tex(w / 2, h / 2, fc)),
                buf: g.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("raft input"),
                    size: bpr * h as u64 * 3,
                    usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }),
                w,
                h,
            });
        }
        let x = snap.as_ref().unwrap();
        let bpr = (w * b).next_multiple_of(256);
        let mut e = g.device.create_command_encoder(&Default::default());
        for i in 0..2 {
            let (r, [rx, ry, _, _]) = self.lens[i];
            let ring = &self.v.rings[r];
            let o = (i as u64) * bpr as u64 * h as u64 * 3 / 2;
            for (pl, d, off, dst) in [
                (0, 1, o, &x.y[i]),
                (1, 2, o + bpr as u64 * h as u64, &x.uv[i]),
            ] {
                let layout = wgpu::TexelCopyBufferLayout {
                    offset: off,
                    bytes_per_row: Some(bpr),
                    rows_per_image: None,
                };
                let ext = wgpu::Extent3d {
                    width: w / d,
                    height: h / d,
                    depth_or_array_layers: 1,
                };
                e.copy_texture_to_buffer(
                    wgpu::TexelCopyTextureInfo {
                        origin: wgpu::Origin3d {
                            x: rx / d,
                            y: ry / d,
                            z: 0,
                        },
                        ..ring.plane(p.f[r], pl)
                    },
                    wgpu::TexelCopyBufferInfo {
                        buffer: &x.buf,
                        layout,
                    },
                    ext,
                );
                e.copy_buffer_to_texture(
                    wgpu::TexelCopyBufferInfo {
                        buffer: &x.buf,
                        layout,
                    },
                    dst.as_image_copy(),
                    ext,
                );
            }
        }
        // decoder pictures go back to their home state before the decoder reuses them
        let home: Vec<_> = (0..self.v.rings.len())
            .flat_map(|r| self.v.rings[r].textures(p.f[r]))
            .map(|texture| wgpu::TextureTransition {
                texture,
                selector: None,
                state: wgpu::TextureUses::RESOURCE,
            })
            .collect();
        e.transition_resources(std::iter::empty(), home.into_iter());
        self.v.acquire(g, p);
        g.queue.submit([e.finish()]);
        Job {
            key,
            cal: self.cal.clone(),
            fr: self.fr,
            blend: self.blend,
            size: self.pano,
            rs,
            y: x.y.clone(),
            uv: x.uv.clone(),
            reply: reply.clone(),
            ctx: ctx.clone(),
        }
    }
}

/// Source id, frame, rolling-shutter term on.
pub(crate) type Key = (u64, usize, bool);
/// A frame of the main file under a stabilisation (lock, σ bits).
type PickKey = (usize, gyro::Mode, u64);
/// Tracking's pick: the people and animals found, or a click's subject.
type Picks = Result<Vec<track::Det>, String>;
/// The faces and plates (as asked: faces, plates) of a frame of the main file under a stabilisation (lock, σ bits).
type FaceKey = (usize, gyro::Mode, u64, [bool; 2]);
/// The regions, the faces first, and how many of them are faces.
type Faces = Result<(Vec<track::Region>, usize), String>;
pub(crate) type Reply = Result<(Key, wgpu::Texture), String>;

/// A RAFT stitch request: copies of the paused frame's lens pictures and what to stitch them with.
pub struct Job {
    key: Key,
    cal: Calib,
    fr: Frame,
    blend: f64,
    size: [u32; 2],
    /// the frame's rolling-shutter term (the preview turns the stitch, which stays in the body frame)
    rs: [glam::Vec3; 2],
    y: [wgpu::Texture; 2],
    uv: [wgpu::Texture; 2],
    reply: mpsc::Sender<Reply>,
    ctx: egui::Context,
}

/// The RAFT worker, one per app: the model and its autotuned kernels stay loaded. It stitches from copies, so the
/// UI keeps acquiring and releasing decoder frames as usual while a stitch runs.
pub fn still(g: &Arc<Gpu>, cx: &Ctx) -> mpsc::Sender<Job> {
    let (tx, rx) = mpsc::channel::<Job>();
    let (g, cx) = (g.clone(), cx.clone());
    let run = move || {
        // the stitcher per source and size
        let (mut raft, mut st): (Option<Raft>, Option<([u64; 2], Stitcher)>) = (None, None);
        while let Ok(j) = rx.recv() {
            let mut go = || {
                let raft = match &mut raft {
                    Some(r) => r,
                    None => raft.insert(Raft::new(&g.instance, &g.adapter, &g.device, &g.queue)?),
                };
                let k = [j.key.0, j.size[0] as u64];
                if st.as_ref().is_none_or(|s| s.0 != k) {
                    st = None;
                    let o = Opts {
                        blend: j.blend,
                        flow: Some(Flow::RAFT),
                        ..Default::default()
                    };
                    st = Some((
                        k,
                        Stitcher::new(&cx, &j.cal, j.fr, j.size[0], j.size[1], o)?,
                    ));
                }
                let s = &mut st.as_mut().unwrap().1;
                s.reset();
                s.pose(&Pose {
                    rs: j.rs,
                    ..Default::default()
                });
                let v = |t: &wgpu::Texture| t.create_view(&Default::default());
                let src = [0, 1].map(|i| cx.planes(&v(&j.y[i]), &v(&j.uv[i])));
                let src = [&src[0], &src[1]];
                let mut e = g.device.create_command_encoder(&Default::default());
                s.belt(&mut e, src, raft);
                g.queue.submit([e.finish()]);
                s.flow(raft)?;
                let mut e = g.device.create_command_encoder(&Default::default());
                s.encode(&mut e, src);
                g.queue.submit([e.finish()]);
                Ok((j.key, s.out.clone()))
            };
            // a surface configure the UI retries waits for the job (burn submits throughout); the outputs do not
            let r = {
                let _g = crate::BURN.lock();
                go()
            };
            let _ = j.reply.send(r);
            j.ctx.request_repaint();
        }
    };
    crate::gpu::spawn("raft", run).expect("RAFT thread");
    tx
}

/// RAFT on played frames (the player's RAFT seam option): a flow stitcher of the source playing, drawn through
/// `Preview::seam` once it has a flow, and a RAFT worker of its own. A new played frame's draw records the belt (RAFT's
/// input) when the worker is idle and `n` frames passed since the last run; the flow is held until the next run's
/// lands (it scored better than carried by the gyro's turn, interpolated or extrapolated: `TODO.md`). A frame late or
/// dropped doubles `n`, 64 on time take one off; past a second's frames RAFT stops (the template seam) until the source
/// or the option changes.
struct Seam {
    /// the source's id
    id: u64,
    st: Arc<Mutex<Stitcher>>,
    pv: Preview,
    /// the worker's model once loaded, its jobs, its replies (the model, then a run's end)
    raft: Option<Arc<Raft>>,
    go: mpsc::Sender<()>,
    rx: mpsc::Receiver<Result<Option<Arc<Raft>>, String>>,
    /// a run out; a flow of this position drawn; frames since the last run, least between runs, on time since a
    /// late one; a seek since the flow (reset before the next run); before the first run's end (it compiles kernels:
    /// lateness ignored); given up
    busy: bool,
    has: bool,
    since: usize,
    n: usize,
    calm: usize,
    stale: bool,
    cold: bool,
    off: bool,
}

impl Seam {
    fn new(g: &Arc<Gpu>, cx: &Ctx, s: &Src) -> Result<Seam, String> {
        let o = Opts {
            blend: s.blend,
            flow: Some(Flow::RAFT),
            ..Default::default()
        };
        // its output stays unused: the preview draws from the lenses through its flow
        let st = Arc::new(Mutex::new(Stitcher::new(cx, &s.cal, s.fr, 8, 2, o)?));
        let pv = Preview::seam(&st.lock().unwrap(), FMT);
        let ((go, jobs), (tx, rx)) = (mpsc::channel::<()>(), mpsc::channel());
        let (g, w) = (g.clone(), st.clone());
        crate::gpu::spawn("raft playing", move || {
            let raft = match Raft::new(&g.instance, &g.adapter, &g.device, &g.queue) {
                Ok(r) => Arc::new(r),
                Err(e) => return drop(tx.send(Err(e))),
            };
            let _ = tx.send(Ok(Some(raft.clone())));
            while jobs.recv().is_ok() {
                let r = {
                    let _b = crate::BURN.lock();
                    w.lock().unwrap().flow(&raft)
                };
                if tx.send(r.map(|_| None)).is_err() {
                    break;
                }
            }
        })
        .map_err(|e| e.to_string())?;
        Ok(Seam {
            id: s.id,
            st,
            pv,
            raft: None,
            go,
            rx,
            busy: false,
            has: false,
            since: 0,
            n: 1,
            calm: 0,
            stale: false,
            cold: true,
            off: false,
        })
    }

    /// The worker's replies; Err when RAFT failed.
    fn poll(&mut self) -> Result<(), String> {
        while let Ok(r) = self.rx.try_recv() {
            match r? {
                Some(r) => self.raft = Some(r),
                None => (self.busy, self.has, self.cold) = (false, !self.stale, false),
            }
        }
        Ok(())
    }

    /// A new played frame (posed): its colour fit and, when a run is due, its belt; true then, and the caller sends
    /// `go` after submitting `e`.
    fn frame(
        &mut self,
        e: &mut wgpu::CommandEncoder,
        src: [&stitch::Src; 2],
        reduced_preview: bool,
    ) -> bool {
        self.pv.colour(e, src, reduced_preview);
        self.since += 1;
        let Some(r) = self.raft.as_ref().filter(|_| !self.busy && !self.off) else {
            return false;
        };
        let mut st = self.st.lock().unwrap();
        if self.stale {
            st.reset();
            self.stale = false;
        }
        if self.since < self.n {
            return false;
        }
        st.belt(e, src, r);
        (self.busy, self.since) = (true, 0);
        true
    }

    /// A played frame shown, `bad` if late or after dropped ones; true when RAFT gives up with it.
    fn pace(&mut self, bad: bool, fps: f64) -> bool {
        if self.off || !bad || self.cold {
            self.calm += 1;
            if self.calm >= 64 && self.n > 1 {
                (self.n, self.calm) = (self.n - 1, 0);
            }
            return false;
        }
        (self.n, self.calm) = (self.n * 2, 0);
        self.off = self.n as f64 > fps;
        self.off
    }
}

/// Linux and macOS: a strained tick at `now` counted in `w` (the second since the first strained tick in it, and their
/// count); true at the tick that makes them a tenth of a second's frames at `fps`, once per such second.
#[cfg(unix)]
fn strain(w: &mut Option<(Instant, u32)>, now: Instant, fps: f64) -> bool {
    let (t0, n) = w.get_or_insert((now, 0));
    if now - *t0 >= Duration::from_secs(1) {
        (*t0, *n) = (now, 0);
    }
    *n += 1;
    *n == (fps / 10.0).ceil().max(1.0) as u32
}

/// Lens picture copies for a RAFT job: luma and chroma per lens, through one staging buffer.
pub(crate) struct Snap {
    y: [wgpu::Texture; 2],
    uv: [wgpu::Texture; 2],
    buf: wgpu::Buffer,
    w: u32,
    h: u32,
}

/// A viewer's texture, registered with egui.
pub struct Tgt {
    pub tex: wgpu::Texture,
    pub view: wgpu::TextureView,
    pub id: egui::TextureId,
    rs: RenderState,
}

impl Tgt {
    /// Makes `t` `size` (a new texture under the same egui id when it was another size); true if it did.
    pub fn fit(t: &mut Option<Tgt>, g: &Gpu, rs: &RenderState, size: [u32; 2]) -> bool {
        if t.as_ref()
            .is_some_and(|t| [t.tex.width(), t.tex.height()] == size)
        {
            return false;
        }
        let tex = g.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("viewer"),
            size: wgpu::Extent3d {
                width: size[0],
                height: size[1],
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FMT,
            // storage: the editor's effects write it; copy: tests read the picture back
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::STORAGE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        let mut r = rs.renderer.write();
        match t {
            Some(t) => {
                r.update_egui_texture_from_wgpu_texture(
                    &g.device,
                    &view,
                    wgpu::FilterMode::Linear,
                    t.id,
                );
                (t.tex, t.view) = (tex, view);
            }
            None => {
                let id = r.register_native_texture(&g.device, &view, wgpu::FilterMode::Linear);
                *t = Some(Tgt {
                    tex,
                    view,
                    id,
                    rs: rs.clone(),
                });
            }
        }
        true
    }
}

impl Drop for Tgt {
    fn drop(&mut self) {
        self.rs.renderer.write().free_texture(&self.id);
    }
}

const NS: usize = 4096;

/// The Viewer's plain keys pressed in a pass ([`keys`]).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pressed {
    pub play: bool,
    /// a frame back or on (-1, 1)
    pub step: Option<isize>,
    /// with Shift a second back or on
    pub hop: Option<f64>,
}

/// The player's plain keys in input `i`, none while `busy` (`menu::busy`: a menu's arrows and Space are its own) and
/// none with Cmd held (the menus' keys; off macOS Ctrl, nor Alt there): Space plays or pauses, ← and → a frame, with
/// Shift a second.
pub fn keys(i: &egui::InputState, busy: bool) -> Pressed {
    use crate::menu::bare;
    use egui::Key as K;
    if busy {
        return Pressed::default();
    }
    let arrow = bare(i, K::ArrowLeft)
        .map(|s| (-1, s))
        .or(bare(i, K::ArrowRight).map(|s| (1, s)));
    Pressed {
        play: bare(i, K::Space).is_some(),
        step: arrow.filter(|a| !a.1).map(|a| a.0),
        hop: arrow.filter(|a| a.1).map(|a| a.0 as f64),
    }
}

/// Pacing statistics over the last `NS` UI frames while playing.
struct Stats {
    last: Option<Instant>,
    /// UI frame gaps and A/V offsets (shown frame's time − clock), ms
    gap: Vec<f32>,
    av: Vec<f32>,
    ng: usize,
    na: usize,
    /// frames that became due (`clip::LAG` after their time), were shown, skipped, shown at least one UI frame after
    /// they were due
    due: usize,
    shown: usize,
    dropped: usize,
    late: usize,
    loops: usize,
    /// due frame at the previous UI frame
    d: Option<usize>,
    /// the last 64 due frames, 1 = late or dropped (automatic proxy), and how many are valid
    hist: u64,
    nh: u32,
}

impl Stats {
    fn new() -> Stats {
        Stats {
            last: None,
            gap: vec![0.0; NS],
            av: vec![0.0; NS],
            ng: 0,
            na: 0,
            due: 0,
            shown: 0,
            dropped: 0,
            late: 0,
            loops: 0,
            d: None,
            hist: 0,
            nh: 0,
        }
    }

    fn reset(&mut self) {
        (
            self.ng,
            self.na,
            self.due,
            self.shown,
            self.dropped,
            self.late,
            self.loops,
        ) = (0, 0, 0, 0, 0, 0, 0);
        (self.d, self.hist, self.nh) = (None, 0, 0);
    }

    fn bad(&mut self, b: bool) {
        self.hist = self.hist << 1 | b as u64;
        self.nh += 1;
    }

    fn pct(v: &[f32], n: usize) -> [f32; 4] {
        let mut v = v[..n.min(NS)].to_vec();
        if v.is_empty() {
            return [f32::NAN; 4];
        }
        v.sort_by(f32::total_cmp);
        let at = |p: f64| v[((v.len() - 1) as f64 * p).round() as usize];
        [at(0.01), at(0.5), at(0.99), v[v.len() - 1]]
    }

    fn report(&self) -> String {
        let g = Stats::pct(&self.gap, self.ng);
        let a = Stats::pct(&self.av, self.na);
        format!(
            "UI frames {}: gap ms p50 {:.2} p99 {:.2} max {:.2}; video frames due {}, shown {}, dropped {}, late {} \
             (loops {}); A/V (shown pts − clock) ms p1 {:.1} p50 {:.1} p99 {:.1} max {:.1}",
            self.ng,
            g[1],
            g[2],
            g[3],
            self.due,
            self.shown,
            self.dropped,
            self.late,
            self.loops,
            a[0],
            a[1],
            a[2],
            a[3]
        )
    }
}

/// Audio player commands.
pub(crate) enum Cmd {
    Play,
    Pause,
    Seek(f64),
    Vol(f32),
}

/// The audio player on a thread of its own: cpal's stream stays on the thread that made it, while the player (its
/// seeks and loops) runs on the UI thread and on the live output thread. A command returns once the audio player
/// has it, so after a seek `audio::Clock::get` reads None until the device takes it, on whichever thread asks.
pub(crate) struct Aud {
    tx: mpsc::Sender<Cmd>,
    ack: mpsc::Receiver<()>,
}

impl Aud {
    pub(crate) fn cmd(&self, c: Cmd) {
        if self.tx.send(c).is_ok() {
            let _ = self.ack.recv();
        }
    }
}

/// Whether `open_on` failed in the output stream (cpal's error inside: building or starting it), not in the file or
/// its decoder: media maps symphonia's errors to `ErrorKind::Other` too, and such a file fails on the default again.
fn lost(e: &std::io::Error) -> bool {
    e.get_ref().is_some_and(|x| x.is::<cpal::Error>())
}

/// The audio player of `p` on the output picked in Settings, or the silent clock when it has no AAC track or there
/// is no output device; its clock; the audio track's presentation offset (edit list) in seconds; whether it has sound.
/// `mode`: a recording's audio mode in its trailer, checked against the track (`foa::check`).
pub(crate) fn audio(p: &Path, end: f64, mode: Option<u32>) -> (Aud, audio::Clock, f64, bool) {
    let off = Mp4::open(p)
        .ok()
        .and_then(|m| {
            if let Some(x) = mode {
                foa::check(p, x, &m.tracks);
            }
            m.tracks
                .iter()
                .find(|t| matches!(t.codec, Codec::Aac { .. }))
                .map(|t| t.shift(m.timescale) as f64 / t.timescale as f64)
        })
        .unwrap_or(0.0);
    let (tx, rx) = mpsc::channel();
    let (atx, ack) = mpsc::sync_channel(0);
    let (itx, irx) = mpsc::sync_channel(1);
    let p = p.to_path_buf();
    thread::Builder::new()
        .name("audio control".into())
        .spawn(move || {
            // here, not on the UI thread (which waits for the open): `output` waits for a lookup under way
            let r = match audio::Player::open_on(&p, crate::settings::output()) {
                // the stream failed: the device picked may be gone since, the system default then
                Err(e) if lost(&e) => {
                    eprintln!("{}: {e}: the default output", p.display());
                    audio::Player::open(&p)
                }
                r => r,
            };
            let (a, sound) = match r {
                Ok(a) => (a, true),
                Err(e) => {
                    eprintln!("{}: {e}: silent clock", p.display());
                    (audio::Player::silent(end), false)
                }
            };
            let _ = itx.send((a.clock(), sound));
            for c in rx {
                match c {
                    Cmd::Play => a.play(),
                    Cmd::Pause => a.pause(),
                    Cmd::Seek(t) => a.seek(t),
                    Cmd::Vol(v) => a.volume(v),
                }
                if atx.send(()).is_err() {
                    break;
                }
            }
        })
        .expect("audio thread");
    let (clock, sound) = irx.recv().expect("audio thread");
    (Aud { tx, ack }, clock, if sound { off } else { 0.0 }, sound)
}

pub struct Player {
    g: Arc<Gpu>,
    cx: Ctx,
    ctx: egui::Context,
    pub work: Work,
    meta: Meta,
    /// highlight marks, s from frame 0 (the proxy's trailer has the main file's)
    marks: Vec<f64>,
    iw: f32,
    stab: Stab,
    /// the lock the stabilisation's switch turns on: the last picked
    lock: stab::Lock,
    audio: Aud,
    clock: audio::Clock,
    a_off: f64,
    sound: bool,
    /// full resolution, proxy
    src: [Option<Src>; 2],
    cur: usize,
    /// the frame shown (sampled by the viewer), when it came, whether it is new since the last render, whether
    /// its colour fit is recorded (by the viewer or a live output, whichever draws it first)
    held: Option<Pic>,
    held_at: Instant,
    fresh: bool,
    tinted: bool,
    /// seek target not shown yet; resume the audio once it is
    want: Option<usize>,
    resume: bool,
    playing: bool,
    looping: bool,
    vol: f32,
    /// Preview render scale, relative to the available display pixels.
    preview_scale: f32,
    /// the preview quality changed: reopen the video before the next frame is drawn
    reload: bool,
    /// User playback preferences are saved; test-hook runs must leave preferences alone.
    persist_volume: bool,
    pub eye: Eye,
    view: View,
    tgt: Option<Tgt>,
    size: [u32; 2],
    dirty: bool,
    // RAFT stitch of the paused frame
    still: mpsc::Sender<Job>,
    reply: (mpsc::Sender<Reply>, mpsc::Receiver<Reply>),
    busy: bool,
    raft_off: bool,
    snap: Option<Snap>,
    pano: Option<(Key, stitch::Pano)>,
    /// the RAFT seam option: RAFT on played frames too; its state for the source playing
    pub flow: bool,
    seam: Option<Seam>,
    /// Linux and macOS: the outputs' strained ticks ([`crate::live::Source::strained`]) in the second since the first
    /// of them
    #[cfg(unix)]
    strain: Option<(Instant, u32)>,
    stats: Stats,
    show_stats: bool,
    /// test hook: measure for this long once playing, then report; repaint period instead of vblank; no
    /// automatic proxy
    measure: Option<(f64, Option<Instant>, bool)>,
    tick: Option<Duration>,
    pin: bool,
    done: bool,
    note: Option<String>,
    /// the AAC track for live outputs, opened on first use
    tap: Option<Option<crate::live::Tap>>,
    /// tracking: the run on this clip; a box drawn in the view starts one (armed); the view follows the subject;
    /// the box being drawn
    pub trk: Option<Arc<ai::Track>>,
    arm: bool,
    pub follow: bool,
    from: Option<egui::Pos2>,
    /// tracking's pick (armed, paused): the frame's people and animals, boxed; a search out (with a click's
    /// direction: for its subject, which starts a run)
    dets: Option<(PickKey, Vec<track::Det>)>,
    dq: Option<(PickKey, Option<glam::Vec3>, mpsc::Receiver<Picks>)>,
    /// auto framing: the clip's run (kept while the player is open); the view follows it (tracking's or this one)
    pub frm: Option<Arc<ai::Track>>,
    pub framing: bool,
    /// privacy preview: the paused frame's faces, plates blurred; the regions found (and how many are faces), a search
    /// out, the unblurred picture and the pass
    pub blur: bool,
    pub plates: bool,
    regs: Option<(FaceKey, Vec<track::Region>, usize)>,
    fq: Option<(FaceKey, mpsc::Receiver<Faces>)>,
    bt: Option<(wgpu::Texture, wgpu::TextureView, crate::export::Blur)>,
    /// the editor is to make an auto edit of this clip
    pub auto: bool,
    /// test hook: the box to draw once the frame shows (0..1 of the view at 16:9); the stabilisation to switch to once
    /// its run is over
    tbox: Option<[f32; 4]>,
    restab: Option<(gyro::Mode, f64)>,
}

impl Player {
    pub fn open(
        g: &Arc<Gpu>,
        cx: &Ctx,
        work: Work,
        ctx: &egui::Context,
        still: &mpsc::Sender<Job>,
        gyro: &mpsc::Sender<gyro::Req>,
        test: Option<Test>,
    ) -> Result<Player, String> {
        let (first, marks, meta) = Player::trailer(&work)?;
        let cur = work.main.is_empty() as usize;
        let files = if cur == 0 {
            work.main.clone()
        } else {
            vec![first.clone()]
        };
        // the proxy alone: the X5's full-resolution lens size
        let preview_scale = if test.is_some() { 1.0 } else { crate::settings::preview_scale() };
        let div = crate::settings::preview_div(preview_scale);
        let s = Src::open(g, cx, &files, &meta, 3840.0, div, ctx)?;
        let iw = if cur == 0 { s.full_w } else { 3840.0 };
        let t = test.as_ref();
        let stab = Stab::new(
            gyro,
            first.clone(),
            s.v.times.clone(),
            s.ff,
            // the X5 frames its videos on lens 1, which reversed tracks put first
            if meta.stream == 4 { 180.0 } else { 0.0 },
            t.and_then(|t| t.stab).unwrap_or(Some(stab::Lock::Horizon)),
            t.and_then(|t| t.smooth).unwrap_or(gyro::SMOOTH),
            Some((g.clone(), cx.clone())),
            ctx,
        );
        let (audio, clock, a_off, sound) = audio(&first, s.v.end, Some(meta.audio_mode));
        let mut src = [None, None];
        src[cur] = Some(s);
        let mut p = Player {
            g: g.clone(),
            cx: cx.clone(),
            ctx: ctx.clone(),
            work,
            meta,
            marks,
            iw,
            lock: stab.mode.unwrap_or(stab::Lock::Horizon),
            stab,
            audio,
            clock,
            a_off,
            sound,
            src,
            cur,
            held: None,
            held_at: Instant::now(),
            fresh: false,
            tinted: false,
            want: None,
            resume: false,
            playing: false,
            looping: false,
            vol: if test.is_some() { 1.0 } else { crate::settings::playback_volume() },
            preview_scale,
            reload: false,
            persist_volume: test.is_none(),
            eye: Eye::default(),
            view: Eye::default().view(),
            tgt: None,
            size: [0; 2],
            dirty: true,
            still: still.clone(),
            reply: mpsc::channel(),
            busy: false,
            // Keep the first paused preview responsive on Windows; RAFT can be enabled from More.
            raft_off: cfg!(windows),
            snap: None,
            pano: None,
            // Optical-flow seam refinement is expensive during playback; keep it opt-in on Windows.
            flow: !cfg!(windows),
            seam: None,
            #[cfg(unix)]
            strain: None,
            stats: Stats::new(),
            show_stats: false,
            measure: None,
            tick: None,
            pin: false,
            done: false,
            note: None,
            tap: None,
            trk: None,
            arm: false,
            follow: false,
            from: None,
            dets: None,
            dq: None,
            frm: None,
            framing: false,
            blur: false,
            plates: false,
            regs: None,
            fq: None,
            bt: None,
            auto: false,
            tbox: None,
            restab: None,
        };
        // Request the first frame explicitly when opening a recording. Without an initial
        // seek the decoder can remain at its startup position with no held picture, leaving
        // the viewer's newly allocated texture black until the user presses Play or seeks.
        p.seek(0);
        if let Some(t) = test {
            (p.tbox, p.restab) = (t.tbox, t.restab);
            (p.blur, p.plates) = (t.blur, t.plates);
            p.auto = t.autoedit.is_some();
            p.vol = t.vol.unwrap_or(p.vol).clamp(0.0, 1.0);
            if let Some(e) = t.eye() {
                (p.eye, p.view) = (e, e.view());
            }
            if !t.marks.is_empty() {
                p.marks = t.marks.clone();
            }
            if let Some([y, x, f]) = t.aim {
                (p.view.yaw, p.view.pitch) = (y, x);
                p.view.fov = if f.is_nan() { p.view.fov } else { f };
            }
            p.looping = t.looping;
            p.tick = t.novsync.then(|| Duration::from_secs_f64(1.0 / 60.0));
            p.pin = t.full;
            if t.proxy {
                p.use_src(1);
            }
            if let Some(k) = t.seek {
                p.seek(k);
            }
            if let Some(s) = t.stats {
                p.measure = Some((s, None, false));
                p.show_stats = true;
            }
            if t.play || t.stats.is_some() {
                p.play();
            }
        }
        p.audio.cmd(Cmd::Vol(p.vol));
        Ok(p)
    }

    fn s(&self) -> &Src {
        self.src[self.cur].as_ref().unwrap()
    }

    /// Shows frame `k` next: from the previous sync sample, exactly `k`; the clock waits there until it is shown.
    pub fn seek(&mut self, k: usize) {
        let held = self.held.take();
        let Some(s) = self.src[self.cur].as_mut() else {
            return;
        };
        let k = k.min(s.v.times.len() - 1);
        s.v.seek(&self.g, k, held);
        let t = s.v.times[k];
        if self.playing {
            self.audio.cmd(Cmd::Pause);
            self.resume = true;
        }
        self.audio.cmd(Cmd::Seek(t - self.a_off));
        self.want = Some(k);
        if let Some(f) = &mut self.seam {
            (f.has, f.stale) = (false, true);
        }
        self.stats.d = None;
        self.stats.hist = 0;
        self.stats.nh = 0;
    }

    pub fn play(&mut self) {
        let s = self.s();
        let at = self.held.map_or(0.0, |p| p.t);
        if at + 1.0 / 60.0 >= s.v.times[s.v.times.len() - 1] && self.want.is_none() {
            self.seek(0);
        }
        self.playing = true;
        if self.want.is_some() {
            self.resume = true;
        } else {
            self.audio.cmd(Cmd::Play);
        }
    }

    pub fn pause(&mut self) {
        self.playing = false;
        self.resume = false;
        self.audio.cmd(Cmd::Pause);
    }

    /// The first file of `work` and its trailer as [`Player::open`] reads them first: the highlight marks, the
    /// metadata with a lens calibration; why it does not open.
    fn trailer(work: &Work) -> Result<(PathBuf, Vec<f64>, Meta), String> {
        let first = (work.main.first().or(work.lrv.as_ref()))
            .ok_or(t("nothing to play"))?
            .clone();
        let tr = Trailer::open(&first).map_err(|e| tr!("no Insta360 trailer ({e})", e))?;
        let marks = tr
            .marks()
            .map_err(|e| format!("{}: {e}", first.display()))?;
        let meta = tr.meta;
        if meta.calib.is_empty() {
            return Err(t("no lens calibration in the trailer").into());
        }
        Ok((first, marks, meta))
    }

    /// Whether `work` opens as far as its trailer and lens calibration say, no decoder made: an agent's open checks it
    /// before the open item goes (`Library::open_agent`). Why not.
    pub fn check(work: &Work) -> Result<(), String> {
        let (.., meta) = Player::trailer(work)?;
        Calib::parse(&meta.calib).map(drop)
    }

    /// Shows the frame at `t` s from the first frame (past the end: the last) as the seek bar does
    /// ([`clip::frame_at`]; nothing when it shows that frame already): agents' `seek` (`library::agent`).
    pub fn seek_t(&mut self, t: f64) {
        let times = &self.s().v.times;
        let (j, k) = (
            clip::frame_at(times, times[0] + t),
            self.want.or(self.held.map(|p| p.k)).unwrap_or(0),
        );
        if j != k {
            self.seek(j);
        }
    }

    /// The frame sought, else the one shown (0 before the first).
    pub(crate) fn at(&self) -> usize {
        self.want.or(self.held.map(|p| p.k)).unwrap_or(0)
    }

    /// A frame back or on (`d`), paused.
    pub(crate) fn step(&mut self, d: isize) {
        if self.playing {
            self.pause();
        }
        self.seek(self.at().saturating_add_signed(d));
    }

    /// A second back or on (`dt`) from the frame shown, as the editor's Shift+arrows; playing goes on.
    pub(crate) fn hop(&mut self, dt: f64) {
        let j = hop(&self.s().v.times, self.at(), dt);
        self.seek(j);
    }

    /// Plays source `i` (0 full resolution, 1 proxy) from the frame shown now.
    fn use_src(&mut self, i: usize) {
        let files = match (i, &self.work.lrv) {
            _ if i == self.cur => return,
            (0, _) if !self.work.main.is_empty() => self.work.main.clone(),
            (1, Some(l)) => vec![l.clone()],
            _ => return,
        };
        self.open_src(i, files);
    }

    /// Reopens the video shown, at the preview quality now set.
    fn reopen(&mut self) {
        let files = match &self.work.lrv {
            Some(l) if self.cur == 1 => vec![l.clone()],
            _ => self.work.main.clone(),
        };
        self.open_src(self.cur, files);
    }

    fn open_src(&mut self, i: usize, files: Vec<PathBuf>) {
        let div = crate::settings::preview_div(self.preview_scale);
        let s = match Src::open(&self.g, &self.cx, &files, &self.meta, self.iw, div, &self.ctx) {
            Ok(s) => s,
            Err(e) => {
                self.note = Some(match i {
                    1 => tr!("proxy: {e}", e),
                    _ => e,
                });
                return;
            }
        };
        let t = match self.want {
            Some(k) => self.s().v.times[k],
            None => self.held.map_or(0.0, |p| p.t),
        };
        if let Some(h) = self.held.take() {
            self.s().v.release(&self.g, &h);
        }
        // the old source's decoders go first
        self.src[self.cur] = None;
        let k = clip::frame_at(&s.v.times, t);
        self.src[i] = Some(s);
        self.cur = i;
        (self.pano, self.dirty) = (None, true);
        self.seek(k);
    }

    /// The main file's frame at `p` (a frame of the current source).
    fn main_k(&self, p: &Pic) -> usize {
        let s = self.s();
        self.stab.frame(p.t, s.v.times[0], s.ff)
    }

    /// The length (s) and the picture's equirect size (the trailer's lens square, twice as wide).
    pub fn facts(&self) -> (f64, [u32; 2]) {
        let [w, h] = self.meta.dimension;
        let dim = if w == h { [2 * w, w] } else { [w, h] };
        (self.s().v.end, dim)
    }

    /// The stabilisation shown: lock and σ.
    pub fn stab(&self) -> (gyro::Mode, f64) {
        (self.stab.mode, self.stab.smooth)
    }

    fn pkey(&self) -> Option<PickKey> {
        let p = self.held?;
        Some((self.main_k(&p), self.stab.mode, self.stab.smooth.to_bits()))
    }

    fn fkey(&self) -> Option<FaceKey> {
        let (k, m, s) = self.pkey()?;
        Some((k, m, s, [self.blur, self.plates]))
    }

    /// Tracking's search on frame `k`: its people and animals, or with `at` the subject at that direction
    /// (`ai::pick`), on a thread of its own; it replaces one out.
    fn find(&mut self, k: PickKey, at: Option<glam::Vec3>) {
        let Some(f) = self.work.main.first() else {
            return;
        };
        let (tx, rx) = mpsc::channel();
        let (g, cx, ctx, f) = (self.g.clone(), self.cx.clone(), self.ctx.clone(), f.clone());
        crate::gpu::spawn("subject pick", move || {
            let st = (k.1, f64::from_bits(k.2));
            let _ = tx.send(crate::export::scoped(&g.device, || {
                ai::pick(&g, &cx, &f, st, k.0, at)
            }));
            ctx.request_repaint();
        })
        .expect("subject pick thread");
        self.dq = Some((k, at, rx));
    }

    /// A click on direction `d` of frame `k`, tracking armed: the person or animal boxed there is tracked
    /// (`track::at`); off the boxes `Ai::pick` searches around it.
    fn click(&mut self, k: PickKey, d: glam::Vec3) {
        let x = (self.dets.as_ref()).filter(|x| x.0 == k);
        match x.and_then(|x| track::at(x.1.clone(), d)) {
            Some(s) => {
                if let Err(e) = self.track(s.into()) {
                    self.note = Some(e);
                }
            }
            None => self.find(k, Some(d)),
        }
    }

    /// Tracking of subject `s` (`ai::subject` of a box in the perspective view, or a pick's), from the frame shown to
    /// the clip's end; the view follows it once the run is over.
    pub fn track(&mut self, s: track::Subject) -> Result<(), String> {
        let f = (self.work.main.first().cloned())
            .ok_or(t("Tracking needs the main file, not the proxy alone"))?;
        let p = self.held.ok_or(t("no frame shown yet"))?;
        if let Some(t) = &self.trk {
            t.stop.store(true, Relaxed);
        }
        let k0 = self.main_k(&p);
        let st = (self.stab.mode, self.stab.smooth);
        self.trk = Some(ai::Track::start(
            &self.g,
            &self.cx,
            &self.ctx,
            f,
            st,
            k0,
            usize::MAX,
            s,
        ));
        (self.follow, self.framing, self.arm) = (true, false, false);
        Ok(())
    }

    /// The run the view follows: tracking's or auto framing's.
    fn followed(&self) -> Option<&Arc<ai::Track>> {
        (self.trk.as_ref().filter(|_| self.follow)).or(self.frm.as_ref().filter(|_| self.framing))
    }

    /// The stitch pose of `p` (a frame of the current source) and the key of its RAFT stitch.
    fn pose(&self, p: &Pic) -> (Pose, Key) {
        let s = self.s();
        let o = self.stab.pose(p.t, s.v.times[0], s.ff);
        (o, (s.id, p.k, o.rs[0] != glam::Vec3::ZERO))
    }

    /// Every UI frame, on any screen, and before each live output frame: the clock, the frame due, loop and end, RAFT
    /// and stabilisation replies, statistics. `ui`: the UI calls, which also measures its own pacing (frame gaps,
    /// A/V offset, the `stats=` hook); else the live output thread, which runs while the UI may not (a hidden window).
    pub fn tick(&mut self, ui: bool) {
        let now_i = Instant::now();
        if let Some(e) = self.s().v.err() {
            self.note = Some(e);
        }
        if self.stab.tick() {
            self.dirty = true;
        }
        if let Some(n) = self.stab.note.take() {
            self.note = Some(n);
        }
        while let Ok(r) = self.reply.1.try_recv() {
            self.busy = false;
            match r {
                Ok((k, t)) => {
                    self.pano = Some((k, self.cx.pano(&t.create_view(&Default::default()))));
                    self.dirty = true;
                }
                Err(e) => {
                    self.note = Some(tr!("RAFT stitch: {e}", e));
                    self.raft_off = true;
                }
            }
        }
        // RAFT on played frames: a seam for the source playing, its worker's replies
        if self.flow && self.playing && self.seam.as_ref().is_none_or(|f| f.id != self.s().id) {
            self.seam = Seam::new(&self.g, &self.cx, self.s())
                .map_err(|e| (self.note, self.flow) = (Some(tr!("RAFT seam: {e}", e)), false))
                .ok();
        }
        if let Some(f) = &mut self.seam
            && let Err(e) = f.poll()
        {
            (self.note, self.flow, self.seam) = (Some(tr!("RAFT seam: {e}", e)), false, None);
        }
        let gap = ui
            .then(|| self.stats.last.replace(now_i))
            .flatten()
            .map(|l| (now_i - l).as_secs_f32() * 1e3);
        if self.playing {
            // all covered (macOS), the window presents without waiting for vblank: a timer, as with `novsync`, at twice
            // the clip's rate (60 Hz at least), so no frame is skipped for want of a repaint
            let hid = crate::hidden().then(|| {
                let s = self.s();
                let fps = s.v.times.len() as f64 / s.v.end.max(1e-3);
                Duration::from_secs_f64(1.0 / (2.0 * fps).max(60.0))
            });
            match self.tick.or(hid) {
                Some(d) => self.ctx.request_repaint_after(d),
                None => self.ctx.request_repaint(),
            }
        }
        // a seek the clock has not taken yet: it still reads the old position
        let Some(now) = self.clock.get().map(|c| c + self.a_off) else {
            self.ctx.request_repaint_after(Duration::from_millis(2));
            return;
        };
        let s = self.s();
        if self.playing && self.want.is_none() && now >= s.v.end {
            if self.looping {
                self.stats.loops += 1;
                self.seek(0);
            } else {
                self.pause();
            }
            return;
        }
        let (p, skip) = s.v.take(now, false);
        // due: as late as the frame choice may show a frame
        let d = clip::frame_at(&s.v.times, now - clip::LAG);
        let (id, fps) = (s.id, s.v.times.len() as f64 / s.v.end.max(1e-3));
        let measuring = self.playing && self.want.is_none();
        if let Some(p) = p {
            s.v.release_before(&self.g, &p);
            let st = &mut self.stats;
            if self.want.take().is_some() {
                if self.resume {
                    self.resume = false;
                    self.audio.cmd(Cmd::Play);
                }
                // the seek target (a loop's restart): due and shown now
                if self.playing {
                    (st.due, st.shown, st.d) = (st.due + 1, st.shown + 1, Some(p.k));
                }
            } else if measuring {
                let late = st.d.is_some_and(|x| x >= p.k);
                (st.shown, st.dropped, st.late) =
                    (st.shown + 1, st.dropped + skip, st.late + late as usize);
                for _ in 0..skip {
                    st.bad(true);
                }
                st.bad(late);
                if let Some(f) = self.seam.as_mut().filter(|f| f.id == id)
                    && f.pace(late || skip > 0, fps)
                {
                    self.note = Some(t("RAFT seam: the GPU can't keep up while playing").into());
                }
            }
            (self.held, self.held_at, self.fresh, self.tinted) = (Some(p), now_i, true, false);
        }
        if measuring {
            let st = &mut self.stats;
            st.due += st.d.map_or(1, |x| d.saturating_sub(x));
            st.d = Some(d);
            if let Some(g) = gap {
                st.gap[st.ng % NS] = g;
                st.ng += 1;
            }
            if ui && let Some(p) = self.held {
                st.av[st.na % NS] = ((p.t - now) * 1e3) as f32;
                st.na += 1;
            }
            if ui && let Some((secs, t0, on)) = &mut self.measure {
                // from the first frame shown on time 3 s after the start of playback: the window's first presents
                // can take a second each while the compositor sends no frame callbacks
                let t = t0.get_or_insert(now_i + Duration::from_secs(3));
                if !*on && (now_i < *t || self.held.is_none_or(|p| p.k < d)) {
                    self.stats.reset();
                } else if !*on {
                    // this frame may still carry the catch-up's skips
                    self.stats.reset();
                    self.stats.d = Some(d);
                    (*t, *on) = (now_i, true);
                } else if t.elapsed().as_secs_f64() >= *secs && !self.done {
                    let t0 = *t;
                    let name = self.work.main.first().or(self.work.lrv.as_ref());
                    println!(
                        "x5desk stats: {} ({}, {}) {:.1} s from the first frame on time after 3 s: {}",
                        name.map_or("?".into(), |p| p.display().to_string()),
                        ["full resolution", "proxy"][self.cur],
                        if self.sound {
                            "audio clock"
                        } else {
                            "silent clock"
                        },
                        t0.elapsed().as_secs_f64(),
                        self.stats.report()
                    );
                    self.done = true;
                }
            }
            // full resolution falls behind: a quarter of the last 64 due frames late or dropped
            if self.cur == 0
                && !self.pin
                && self.work.lrv.is_some()
                && self.stats.nh >= 64
                && self.stats.hist.count_ones() > 16
            {
                self.note = Some(tr!(
                    "Full resolution fell behind ({n} of the last 64 frames late or dropped): playing the proxy",
                    n = self.stats.hist.count_ones()
                ));
                self.use_src(1);
            }
        }
        if let Some(m) = self.restab
            && self.trk.as_ref().is_some_and(|t| t.st().over())
        {
            (self.restab, (self.stab.mode, self.stab.smooth)) = (None, m);
            self.stab.ask();
            self.dirty = true;
        }
        // the view follows the tracked subject or the auto framing, turned from the run's frame into the frame shown
        // (the stabilisation may have changed since)
        if let (Some(t), Some(p)) = (self.followed(), self.held)
            && let k = self.main_k(&p)
            && let Some((d, r)) = t.dir(k).zip(t.turn(k, self.pose(&p).0.q))
        {
            let [yaw, pitch] = track::yaw_pitch(r * d);
            if (yaw - self.view.yaw).abs() + (pitch - self.view.pitch).abs() > 1e-3 {
                (self.view.yaw, self.view.pitch, self.dirty) = (yaw, pitch, true);
            }
        }
        if let Some((k, r)) = &self.fq
            && let Ok(x) = r.try_recv()
        {
            match x {
                Ok((v, n)) => self.regs = Some((*k, v, n)),
                Err(e) => {
                    (self.note, self.blur, self.plates) =
                        (Some(tr!("Blur preview: {e}", e)), false, false)
                }
            }
            (self.fq, self.dirty) = (None, true);
        }
        if (self.blur || self.plates)
            && !self.playing
            && self.want.is_none()
            && self.fq.is_none()
            && self.stab.ready()
            && let (Some(k), Some(f)) = (self.fkey(), self.work.main.first())
            && self.regs.as_ref().is_none_or(|r| r.0 != k)
        {
            let (tx, rx) = mpsc::channel();
            let (g, cx, ctx, f, st) = (
                self.g.clone(),
                self.cx.clone(),
                self.ctx.clone(),
                f.clone(),
                (k.1, f64::from_bits(k.2)),
            );
            crate::gpu::spawn("privacy", move || {
                let _ = tx.send(crate::export::scoped(&g.device, || {
                    ai::privacy(&g, &cx, &f, st, k.0, k.3)
                }));
                ctx.request_repaint();
            })
            .expect("privacy thread");
            self.fq = Some((k, rx));
        }
        // tracking armed on a paused frame: its people and animals boxed, a click's subject tracked (if it is still
        // the frame shown)
        if let Some((k, at, r)) = &self.dq
            && let Ok(x) = r.try_recv()
        {
            let (k, at) = (*k, *at);
            (self.dq, self.dirty) = (None, true);
            match (x, at) {
                (Ok(v), None) => self.dets = Some((k, v)),
                (Ok(v), Some(_)) if self.arm && Some(k) == self.pkey() => {
                    let r = match v.first() {
                        Some(d) => self.track((*d).into()),
                        None => Err(t("Tracking: no person or animal there").into()),
                    };
                    if let Err(e) = r {
                        self.note = Some(e);
                    }
                }
                (Ok(_), _) => {}
                (Err(e), _) => (self.note, self.arm) = (Some(tr!("Tracking: {e}", e)), false),
            }
        }
        if self.arm
            && !self.playing
            && self.want.is_none()
            && self.dq.is_none()
            && self.stab.ready()
            && let Some(k) = self.pkey()
            && self.dets.as_ref().is_none_or(|x| x.0 != k)
        {
            self.find(k, None);
        }
        // the hook's box is 0..1 of the view at 16:9 (a flat 1080p export's frame of it), whatever the window: the
        // picture changes shape while the window's layout settles and with its size, and the box with it
        if self.tbox.is_some() && self.held.is_some() && self.want.is_none() && self.stab.ready() {
            let s = ai::subject(&self.view, 16.0 / 9.0, self.tbox.take().unwrap());
            let [y, x] = track::yaw_pitch(s.dir);
            eprintln!(
                "x5desk: box: subject at yaw {y:.2}°, pitch {x:.2}°, {:.2}° × {:.2}°",
                s.size.x, s.size.y
            );
            let r = match self.eye.straight() {
                true => self.track(s),
                false => Err(t("Tracking: draw the box in Narrow, or Linear with Dewarp").into()),
            };
            if let Err(e) = r {
                eprintln!("x5desk: box: {e}");
                self.note = Some(e);
            }
        }
        // paused on a frame for a moment: RAFT stitch of it
        if let Some(p) = self.held
            && !self.playing
            && self.want.is_none()
            && !self.busy
            && !self.raft_off
            && self.stab.ready()
            && self.pano.as_ref().is_none_or(|x| x.0 != self.pose(&p).1)
            && now_i - self.held_at >= Duration::from_millis(150)
        {
            self.snap(p);
        } else if !self.playing && !self.busy && self.held.is_some() {
            self.ctx.request_repaint_after(Duration::from_millis(150));
        }
    }

    /// Copies the lens pictures of `p` and hands them to the RAFT worker.
    fn snap(&mut self, p: Pic) {
        let (o, key) = self.pose(&p);
        let s = self.src[self.cur].as_ref().unwrap();
        let j = s.job(
            &self.g,
            &p,
            o.rs,
            key,
            &mut self.snap,
            &self.reply.0,
            &self.ctx,
        );
        if self.still.send(j).is_ok() {
            self.busy = true;
        } else {
            self.raft_off = true;
        }
    }

    /// A frame is shown (no seek under way) with its stabilisation and, paused, its RAFT stitch (or RAFT is off): what
    /// agents' frames wait for (`library::agent`), not the runs the test hook's [`Player::idle`] waits for too.
    pub fn settled(&self) -> bool {
        let raft = self.playing
            || self.raft_off
            || self
                .held
                .is_some_and(|p| self.pano.as_ref().is_some_and(|x| x.0 == self.pose(&p).1));
        self.want.is_none() && self.held.is_some() && self.stab.ready() && raft
    }

    /// Nothing pending: [`Player::settled`]; a requested measurement, tracking and auto framing runs, the blur
    /// preview's and tracking pick's searches, the hook's box and restabilisation done.
    pub fn idle(&self) -> bool {
        let faces = !(self.blur || self.plates)
            || self.playing
            || (self.fkey()).is_some_and(|k| self.regs.as_ref().is_some_and(|r| r.0 == k));
        let pick = self.dq.is_none()
            && (!self.arm
                || self.playing
                || (self.pkey()).is_some_and(|k| self.dets.as_ref().is_some_and(|x| x.0 == k)));
        self.settled()
            && self.measure.is_none_or(|_| self.done)
            && self.tbox.is_none()
            && self.restab.is_none()
            && self.trk.as_ref().is_none_or(|t| t.st().over())
            && self.frm.as_ref().is_none_or(|t| t.st().over())
            && faces
            && pick
    }

    /// What an export takes: the main files, the frame shown, the view, the stabilisation; None while only the
    /// proxy is there.
    pub fn spec(&self) -> Option<crate::export::Spec> {
        let s = self.s();
        let k = self.want.or(self.held.map(|p| p.k)).unwrap_or(0);
        (!self.work.main.is_empty()).then(|| crate::export::Spec {
            files: self.work.main.clone(),
            photo: false,
            dur: s.v.end,
            t: s.v.times[k],
            view: self.view,
            eye: self.eye,
            stab: self.stab.mode,
            smooth: self.stab.smooth,
            follow: (self.followed().cloned()).filter(|t| t.st() == ai::St::Done),
            faces: self.blur,
            plates: self.plates,
        })
    }

    fn render(&mut self, rs: &RenderState, size: [u32; 2]) {
        let g = &self.g;
        Tgt::fit(&mut self.tgt, g, rs, size);
        self.size = size;
        let Some(p) = self.held else { return };
        // the privacy preview: the picture into a texture of its own, blurred from there into the viewer's
        let regs = (self.regs.as_ref())
            .filter(|r| (self.blur || self.plates) && !self.playing && Some(r.0) == self.fkey())
            .map(|r| &r.1);
        let mut bt = self.bt.take();
        if regs.is_some()
            && bt
                .as_ref()
                .is_none_or(|b| b.0.size() != self.tgt.as_ref().unwrap().tex.size())
        {
            let t = g.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("viewer before blur"),
                size: self.tgt.as_ref().unwrap().tex.size(),
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: FMT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let v = t.create_view(&Default::default());
            bt = Some((t, v, crate::export::Blur::new(&g.device, FMT)));
        }
        let ((o, key), t) = (self.pose(&p), self.tgt.as_ref().unwrap());
        let s = self.src[self.cur].as_ref().unwrap();
        let dst = match (regs, &bt) {
            (Some(_), Some(b)) => &b.1,
            _ => &t.view,
        };
        // the lenses take orientation and rolling shutter, the RAFT stitch (body frame) the orientation
        s.pv.pose(&o);
        let mut seam = self.seam.as_mut().filter(|f| self.playing && f.id == s.id);
        let mut e = g.device.create_command_encoder(&Default::default());
        let (mut tint, mut run) = (self.tinted, false);
        match self.pano.as_ref().filter(|x| !self.playing && x.0 == key) {
            Some((_, pano)) => s.pv.render(&mut e, dst, size, &self.view, pano),
            None => {
                let src = s.src(&p);
                if let Some(f) = &seam {
                    f.pv.pose(&o);
                }
                if !tint {
                    s.pv.colour(&mut e, src, self.preview_scale < 1.0);
                    run = seam.as_mut().is_some_and(|f| f.frame(&mut e, src, self.preview_scale < 1.0));
                    tint = true;
                }
                let pv = seam.as_ref().filter(|f| f.has && !f.off);
                pv.map_or(&s.pv, |f| &f.pv)
                    .render(&mut e, dst, size, &self.view, src);
                s.v.acquire(g, &p);
            }
        }
        if let (Some(r), Some(b)) = (regs, &mut bt) {
            b.2.run(&g.device, &g.queue, &mut e, &b.1, &t.view, &self.view, r);
        }
        g.queue.submit([e.finish()]);
        if let (true, Some(f)) = (run, seam) {
            let _ = f.go.send(());
        }
        self.bt = bt;
        (self.fresh, self.dirty, self.tinted) = (false, false, tint);
    }

    /// The player; the picture's rect.
    pub fn ui(&mut self, ui: &mut egui::Ui, rs: &RenderState) -> egui::Rect {
        // here, not at the click: nothing drawn this frame refers to the old video yet
        if std::mem::take(&mut self.reload) {
            self.reopen();
        }
        let busy = crate::menu::busy(ui.ctx());
        let p = ui.input(|i| keys(i, busy));
        if p.play {
            if self.playing {
                self.pause()
            } else {
                self.play()
            }
        }
        if let Some(d) = p.step {
            self.step(d)
        }
        if let Some(d) = p.hop {
            self.hop(d)
        }

        // Library::ui is already inside the app's central area. Allocate the
        // inspector and viewer as siblings so the viewer can never paint over
        // the right-hand settings column.
        let available = ui.available_size();
        let gap = ui.spacing().item_spacing.x;
        let side_w = (available.x * 0.28)
            .clamp(260.0, 360.0)
            .min((available.x - gap - 320.0).max(0.0));
        let main_w = (available.x - side_w - gap).max(1.0);
        let mut picture = ui.max_rect();
        ui.horizontal(|ui| {
            ui.allocate_ui_with_layout(
                egui::vec2(main_w, available.y),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.with_layout(
                        egui::Layout::bottom_up(egui::Align::Min),
                        |ui| {
                            viewer::under().show(ui, |ui| self.controls(ui));
                            picture = self.viewer(ui, rs);
                        },
                    );
                },
            );
            ui.allocate_ui_with_layout(
                egui::vec2(side_w, available.y),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    ui.set_max_width(side_w);
                    ui.set_min_width(0.0);
                    egui::Frame::new()
                        .fill(crate::theme::PANEL)
                        .show(ui, |ui| {
                            egui::ScrollArea::vertical()
                                .auto_shrink(false)
                                // Keep the content clear of egui's overlay scrollbar.
                                // Without this inset, long labels and right-aligned
                                // controls can sit underneath the scrollbar thumb.
                                .show(ui, |ui| {
                                    let content_w = (side_w - 18.0).max(1.0);
                                    ui.set_min_width(content_w);
                                    ui.set_max_width(content_w);
                                    self.side(ui);
                                    viewer::section(ui, true, |ui| {
                                        caps(ui, "Preview resolution");
                                        self.quality(ui);
                                    });
                                });
                        });
                },
            );
        });
        picture
    }

    /// Under the picture: the seek bar with the highlight marks and the tracking band, the transport row.
    fn controls(&mut self, ui: &mut egui::Ui) {
        let s = self.s();
        let (n, end) = (s.v.times.len(), s.v.end);
        let k = self.want.or(self.held.map(|p| p.k)).unwrap_or(0);
        let (to, x0, w) = viewer::seek(ui, s.v.times[k], end, &self.marks);
        if let Some(t) = to {
            let j = clip::frame_at(&self.s().v.times, t);
            if j != k {
                self.seek(j);
            }
        }
        // the tracking run's states under the rail, the finer state on hover
        if let Some(tr) = &self.trk
            && let Some(ts) = tr.times.get()
        {
            let (r, res) =
                ui.allocate_exact_size(egui::vec2(ui.available_width(), 9.0), egui::Sense::hover());
            let x = |k: usize| {
                Some(x0 + w * (ts.get(k).copied().unwrap_or(end) / end.max(1e-6)) as f32)
            };
            let y = egui::Rangef::new(r.top() + 2.0, r.top() + 7.0);
            if let Some((s, a, b)) = ai::strip(ui.painter(), tr, y, x, res.hover_pos().map(|q| q.x))
            {
                let tm = |f: usize| viewer::mmss(ts.get(f).copied().unwrap_or(end));
                res.on_hover_text(format!("{}, {}–{}", ai::named(s), tm(a), tm(b - 1)));
            }
        }
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if viewer::play(ui, self.playing) {
                if self.playing {
                    self.pause()
                } else {
                    self.play()
                }
            }
            if viewer::ghost(ui, viewer::PREV, "Previous frame (←)", false).clicked() {
                self.step(-1);
            }
            if viewer::ghost(ui, viewer::NEXT, "Next frame (→)", false).clicked() {
                self.step(1);
            }
            viewer::timecode(ui, self.s().v.times[k], end);
            viewer::frames(ui, k, n);
            if !self.marks.is_empty() {
                viewer::marks(ui, self.marks.len());
            }
            viewer::right(ui, viewer::quiet_w(ui, "Loop") + 114.0 + 68.0 + 24.0);
            if viewer::quiet(ui, Some(viewer::LOOP), "Loop", self.looping).clicked() {
                self.looping = !self.looping;
            }
            if viewer::volume(ui, &mut self.vol, self.sound) {
                self.audio.cmd(Cmd::Vol(self.vol));
                if self.persist_volume {
                    crate::settings::save_playback_volume(self.vol);
                }
            }
            let m = viewer::more(ui, "Playback: the proxy, flow seams while playing, statistics");
            egui::Popup::menu(&m).show(|ui| {
                let mut proxy = self.cur == 1;
                let can = self.work.lrv.is_some() && !self.work.main.is_empty();
                if ui
                    .add_enabled(can, egui::Checkbox::new(&mut proxy, t("Play the proxy (.lrv)")))
                    .on_hover_text(t("Play the .lrv proxy; it plays by itself when the full resolution falls behind"))
                    .changed()
                {
                    self.use_src(proxy as usize);
                }
                if ui
                    .checkbox(&mut self.flow, t("Flow seams while playing"))
                    .on_hover_text(
                        t("Optical flow (RAFT) at the seam while playing too, every few frames as the GPU allows \
                         (paused frames always have it); off: the template seam while playing"),
                    )
                    .changed()
                {
                    (self.seam, self.dirty) = (None, true);
                }
                let mut paused_raft = !self.raft_off;
                if ui
                    .checkbox(&mut paused_raft, t("AI seam on paused frames"))
                    .on_hover_text(t("Use the RAFT AI stitch on paused frames; it can take extra GPU time"))
                    .changed()
                {
                    self.raft_off = !paused_raft;
                    self.pano = None;
                    self.dirty = true;
                    if paused_raft {
                        self.ctx.request_repaint_after(Duration::from_millis(150));
                    }
                }
                ui.checkbox(&mut self.show_stats, t("Statistics"))
                    .on_hover_text(t("Playback pacing over the picture"));
                ui.separator();
                ui.label(t("Preview resolution"));
                self.quality(ui);
            });
            viewer::full(ui);
        });
    }

    /// The preview quality's three stages.
    fn quality(&mut self, ui: &mut egui::Ui) {
        for (scale, label) in crate::settings::PREVIEW_STAGES {
            if ui.radio_value(&mut self.preview_scale, scale, t(label)).changed() {
                if self.persist_volume {
                    crate::settings::save_preview_scale(scale);
                }
                (self.reload, self.dirty) = (true, true);
                ui.ctx().request_repaint();
            }
        }
    }

    /// The side panel: View, Stabilise, Follow a subject, Privacy, Auto edit.
    fn side(&mut self, ui: &mut egui::Ui) {
        viewer::section(ui, false, |ui| {
            self.dirty |= viewer::view(ui, &mut self.eye, &mut self.view);
        });
        viewer::section(ui, false, |ui| self.stabilise(ui));
        viewer::section(ui, false, |ui| self.subject(ui));
        viewer::section(ui, false, |ui| self.privacy(ui));
        viewer::section(ui, true, |ui| {
            caps(ui, "Auto edit");
            let s = "The clip's highlights, framed, as an edit; every highlight mark among them.";
            viewer::text(ui, s, 13.0, SECOND);
            let main = !self.work.main.is_empty();
            if btn(ui, Some(viewer::WAND), "Auto edit…", false, false, Some(ui.available_width()), main)
                .on_hover_text(
                    t("Highlights of this clip, framed automatically, as an editor timeline (cut to the beats of the \
                     editor's auto edit music, if one is chosen)"),
                )
                .on_disabled_hover_text(t("Auto edit needs the main file"))
                .clicked()
            {
                self.auto = true;
            }
        });
    }

    /// Stabilisation from the camera's gyro: on or off, the lock, the smoothing.
    fn stabilise(&mut self, ui: &mut egui::Ui) {
        const LOCKS: [stab::Lock; 4] = [
            stab::Lock::Free,
            stab::Lock::Horizon,
            stab::Lock::Direction,
            stab::Lock::Forward,
        ];
        let st = &mut self.stab;
        let was = (st.mode, st.smooth);
        ui.horizontal(|ui| {
            caps(ui, "Stabilize");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let ok = st.err.is_none();
                if viewer::switch(ui, st.mode.is_some(), ok, "Stabilize")
                    .on_hover_text(t("Stabilization from the camera's gyro"))
                    .clicked()
                {
                    st.mode = st.mode.xor(Some(self.lock));
                }
            });
        });
        if let Some(e) = &st.err {
            viewer::text(ui, &tr!("No stabilization: {e}", e), 12.0, QUIET);
            return;
        }
        let cur = st.mode.and_then(|m| LOCKS.iter().position(|&l| l == m));
        let tips = [
            "",
            "",
            "",
            "Looks along the direction of travel, not where the camera points; reads the whole clip's motion first",
        ];
        let names = ["Free", "Horizon", "Direction", "Forward"];
        if let Some(i) = viewer::seg(ui, "lock", &names, cur, 4, 12.0, &tips) {
            (st.mode, self.lock) = (Some(LOCKS[i]), LOCKS[i]);
        }
        let mut sm = st.smooth as f32;
        let shown = tr!("{n} s", n = format_args!("{:.2}", st.smooth));
        if viewer::slider(
            ui,
            "Smoothing",
            &shown,
            &mut sm,
            0.0,
            gyro::SMOOTH_MAX as f32,
            st.mode.is_some(),
        )
        .on_hover_text(t(
            "σ of the smoothed camera path (0: follow the camera; a lock still levels)",
        ))
        .changed()
        {
            st.smooth = (sm as f64 / 0.05).round() * 0.05;
        }
        if let Some(s) = &st.stage {
            viewer::text(ui, &tr!("Stabilizing: {stage}…", stage = s), 12.0, QUIET);
        }
        if (st.mode, st.smooth) != was {
            st.ask();
            self.dirty = true;
        }
    }

    /// Tracking a subject (pick it on a paused frame or draw a box), following it, auto framing.
    fn subject(&mut self, ui: &mut egui::Ui) {
        caps(ui, "Follow a subject");
        let s = "Pause and click a person or animal, or draw a box; the view turns with them.";
        viewer::text(ui, s, 13.0, SECOND);
        let main = !self.work.main.is_empty();
        let run = self.trk.as_ref().map(|t| t.st());
        // the button and auto framing on one row when it has room
        let wide = ui.available_width() >= 260.0;
        let bw = if wide {
            ui.available_width() - 136.0
        } else {
            ui.available_width()
        };
        ui.horizontal(|ui| {
            match &run {
                Some(st) if !st.over() => {
                    if btn(ui, None, "Stop tracking", false, true, Some(bw), true).clicked() {
                        self.trk.as_ref().unwrap().stop.store(true, Relaxed);
                    }
                }
                _ => {
                    let tip = "Paused, click a person or animal (those found are boxed), or drag a box around a \
                               subject in Narrow, or Linear with Dewarp: it is tracked from this frame on";
                    if btn(ui, Some(viewer::PICK), "Pick a subject", self.arm, false, Some(bw), main)
                        .on_hover_text(t(tip))
                        .on_disabled_hover_text(t("Tracking needs the main file"))
                        .clicked()
                    {
                        self.arm = !self.arm;
                    }
                }
            }
            if wide {
                self.framing(ui, main);
            }
        });
        if !wide {
            ui.horizontal(|ui| self.framing(ui, main));
        }
        if run.as_ref().is_some_and(|s| s.over()) {
            ui.horizontal(|ui| {
                let tip = "The view follows the tracked subject (and so does a flat export)";
                if viewer::switch(ui, self.follow, true, "Follow")
                    .on_hover_text(t(tip))
                    .clicked()
                {
                    self.follow = !self.follow;
                    (self.framing, self.dirty) = (self.framing && !self.follow, true);
                }
                ui.label(egui::RichText::new(t("Follow")).color(SECOND));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if viewer::quiet(ui, None, "Clear", false)
                        .on_hover_text(t("Forget the tracked subject"))
                        .clicked()
                    {
                        (self.trk, self.follow) = (None, false);
                    }
                });
            });
        }
        let mut lines = vec![];
        if let Some(k) = &self.trk {
            lines.push(match k.st() {
                ai::St::Done if self.follow => t("Tracking: following the subject").into(),
                st => st.line("Tracking"),
            });
        }
        match self.frm.as_ref().map(|t| t.st()) {
            Some(ai::St::Done) if self.framing => lines.push(t("Auto framing: following").into()),
            Some(ai::St::Done) | None => {}
            Some(st) => lines.push(st.line("Auto framing")),
        }
        for l in lines {
            viewer::text(ui, &l, 12.0, QUIET);
        }
    }

    /// Auto framing's label and switch: the analysis once (again after a failure), on while switched off.
    fn framing(&mut self, ui: &mut egui::Ui, main: bool) {
        let tip = "The view follows the clip's main subject, else the direction of travel (and so does a flat export); \
                   the whole clip is analyzed first, once";
        let c = if main { SECOND } else { OFF };
        ui.label(egui::RichText::new(t("Auto framing")).color(c))
            .on_hover_text(t(tip));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if !viewer::switch(ui, self.framing, main, "Auto framing")
                .on_hover_text(t(tip))
                .on_disabled_hover_text(t("Auto framing needs the main file"))
                .clicked()
            {
                return;
            }
            self.framing = !self.framing;
            if self.framing
                && (self.frm.as_ref())
                    .is_none_or(|t| matches!(t.st(), ai::St::Failed(_) | ai::St::Cancelled))
                && let Some(f) = self.work.main.first()
            {
                // framed for a flat 1080p export, as the hook's box
                let (f, st) = (f.clone(), self.stab());
                self.frm = Some(ai::Track::framing(
                    &self.g,
                    &self.cx,
                    &self.ctx,
                    f,
                    st,
                    16.0 / 9.0,
                ));
            }
            (self.follow, self.dirty) = (self.follow && !self.framing, true);
        });
    }

    /// The privacy preview: the paused frame's faces and licence plates blurred as the export blurs them.
    fn privacy(&mut self, ui: &mut egui::Ui) {
        caps(ui, "Privacy");
        let tip =
            "Preview the export's face blur on the paused frame (the export starts with it on)";
        if viewer::row(ui, "Blur faces", self.blur, tip) {
            (self.blur, self.dirty) = (!self.blur, true);
        }
        let tip = "Preview the export's license plate blur on the paused frame (the export starts with it on)";
        if viewer::row(ui, "Blur license plates", self.plates, tip) {
            (self.plates, self.dirty) = (!self.plates, true);
        }
        let s = "The paused frame, as exports blur it. The holder's own face may stay sharp.";
        viewer::text(ui, s, 12.0, QUIET);
        if !(self.blur || self.plates) {
            return;
        }
        let n = (self.regs.as_ref())
            .filter(|r| Some(r.0) == self.fkey())
            .map(|r| (r.2, r.1.len() - r.2));
        let faces = |n: usize| trn!(n, "{n} face", "{n} faces", n);
        let plates = |n: usize| trn!(n, "{n} plate", "{n} plates", n);
        let f = match (self.blur, self.plates) {
            (true, false) => "faces",
            (false, true) => "plates",
            _ => "faces and plates",
        };
        let l = match (self.playing, n) {
            (true, _) => t("Pause on a frame to see it blurred").into(),
            (_, Some((n, p))) => match (self.blur, self.plates) {
                (true, false) => tr!("Blurred: {what}", what = faces(n)),
                (false, true) => tr!("Blurred: {what}", what = plates(p)),
                _ => tr!(
                    "Blurred: {faces}, {plates}",
                    faces = faces(n),
                    plates = plates(p)
                ),
            },
            _ => tr!("Finding {what}…", what = t(f)),
        };
        viewer::text(ui, &l, 12.0, TEXT);
    }

    /// The picture with its overlays: the view's chips, the hint, yaw and pitch, the Dewarp button; tracking's boxes.
    /// Its rect.
    fn viewer(&mut self, ui: &mut egui::Ui, rs: &RenderState) -> egui::Rect {
        let (rect, resp) =
            ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
        let r = self.eye.fit(rect);
        let live = self.hand(ui, &resp, r);
        let ppp = ui.ctx().pixels_per_point();
        // Windows decodes smaller pictures instead and draws them at the panel's size
        let shrink = if cfg!(windows) { 1.0 } else { self.preview_scale };
        let size = [r.width(), r.height()].map(|x| ((x * ppp * shrink).round() as u32).max(1));
        if self.fresh || self.dirty || size != self.size {
            self.render(rs, size);
        }
        let p = ui.painter_at(rect);
        p.rect_filled(rect, 0.0, crate::theme::VIDEO);
        if let Some(t) = &self.tgt {
            let uv = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
            p.image(t.id, r, uv, egui::Color32::WHITE);
        }
        self.boxes(&p, r, live);
        // the chips: the view, the seam, the stabilisation, the proxy
        let seam = match (self.playing, self.held) {
            (true, _) if self.flow => match &self.seam {
                Some(f) if f.off => "Template seam",
                Some(f) if f.has => "Flow seams",
                _ => "Flow seams…",
            },
            (false, Some(h)) if !self.raft_off => match &self.pano {
                Some(x) if x.0 == self.pose(&h).1 => "AI seam",
                _ if self.busy => "AI seam…",
                _ => "Template seam",
            },
            _ => "Template seam",
        };
        let mut chips = vec![self.eye.name(), seam];
        if let Some(m) = (gyro::MODES.iter()).find(|m| m.0 == self.stab.mode && m.0.is_some()) {
            chips.push(m.1);
        }
        if self.cur == 1 {
            chips.push("Proxy");
        }
        let mut lines = vec![];
        if self.held.is_none() || self.want.is_some() {
            lines.push(t("Decoding…").to_string());
        }
        lines.extend(self.note.clone());
        if self.show_stats {
            lines.push(self.stats.report());
        }
        viewer::chips(&p, rect, &chips, &lines);
        let hint = match self.arm {
            false => t("Drag to look around · scroll to zoom").into(),
            true => self.hint(),
        };
        viewer::hint(&p, rect, &hint);
        viewer::compass(&p, rect, &self.view);
        if viewer::flip(ui, rect, &mut self.eye, &mut self.view) {
            self.dirty = true;
            ui.ctx().request_repaint();
        }
        rect
    }

    /// A hand on the picture of the view in `r` (`resp`, the Viewer's or the Stream place's preview): tracking armed,
    /// a box dragged in a straight view or a click on a paused frame picks the subject; else a drag steers the view
    /// (taking over from the follow view). The box being drawn.
    pub fn hand(
        &mut self,
        ui: &egui::Ui,
        resp: &egui::Response,
        r: egui::Rect,
    ) -> Option<egui::Rect> {
        let mut live = None;
        if self.arm && self.eye.straight() {
            let (l, b) = ai::drag_box(ui, resp, r, &mut self.from);
            live = l;
            if let Some(b) = b
                && let Err(e) = self.track(ai::subject(&self.view, r.aspect_ratio(), b))
            {
                self.note = Some(e);
            }
        } else if self.eye.steer(ui, resp, r, &mut self.view) {
            // a hand on the view takes over from the follow view
            self.follow &= !resp.dragged();
            self.framing &= !resp.dragged();
            self.dirty = true;
        }
        if self.arm
            && !self.playing
            && self.want.is_none()
            && resp.clicked()
            && let (Some(q), Some(k)) = (
                resp.interact_pointer_pos().filter(|q| r.contains(*q)),
                self.pkey(),
            )
        {
            let (m, mode, f, d) = crate::export::proj(&self.view);
            let (u, s) = (q - r.min, glam::Vec2::new(r.width(), r.height()));
            self.click(
                k,
                m * crate::export::ray(glam::Vec2::new(u.x, u.y), mode, f, d, s),
            );
        }
        live
    }

    /// Tracking's boxes over the picture of the view in `r`: the box being drawn (`live`), the people and animals
    /// found (armed, paused), the subject in its state's look. The subject's box on the picture, if it shows.
    pub fn boxes(
        &self,
        p: &egui::Painter,
        r: egui::Rect,
        live: Option<egui::Rect>,
    ) -> Option<(egui::Rect, track::State)> {
        if let Some(b) = live {
            ai::paint_box(p, b);
        }
        // clipped to the picture: a box across the equirect's edge shows on both sides
        let pr = p.with_clip_rect(r);
        if self.arm
            && !self.playing
            && let Some((k, v)) = &self.dets
            && Some(*k) == self.pkey()
        {
            for d in v {
                for l in ai::outline(&self.view, r, d.dir, d.size) {
                    pr.line(l, egui::Stroke::new(2.0, AMBER));
                }
            }
        }
        let (t, h) = (self.trk.as_ref()?, self.held?);
        let k = self.main_k(&h);
        let (s, q) = t.at(k).zip(t.turn(k, self.pose(&h).0.q))?;
        let mut b = egui::Rect::NOTHING;
        for l in ai::outline(&self.view, r, q * s.raw, s.size) {
            b = l.iter().fold(b, |b, q| b.union(egui::Rect::from_pos(*q)));
            ai::edge(&pr, l, s.state);
        }
        b.is_positive().then_some((b.intersect(r), s.state))
    }

    /// Tracking armed: what to do on the picture now.
    pub fn hint(&self) -> String {
        let drag = t(match self.eye.straight() {
            true => ", or drag a box around one",
            false => "; to draw a box, pick Narrow, or Linear with Dewarp",
        });
        let n = (self.dets.as_ref())
            .filter(|x| Some(x.0) == self.pkey())
            .map(|x| x.1.len());
        match (self.playing, &self.dq, n) {
            (true, ..) => tr!("Pause to pick a subject{drag}", drag),
            (_, Some((_, Some(_), _)), _) => t("Picking…").into(),
            (_, _, Some(n)) => {
                tr!(
                    "Click a subject ({n} people and animals found){drag}",
                    n,
                    drag
                )
            }
            _ => tr!("Finding people and animals…{drag}", drag),
        }
    }

    /// Playing, not paused.
    pub fn playing(&self) -> bool {
        self.playing
    }

    /// Tracking's pick is armed: a click on a person on a paused frame, or a box drawn, starts a run.
    pub fn armed(&self) -> bool {
        self.arm
    }

    pub fn arm(&mut self, on: bool) {
        self.arm = on;
    }

    /// The last failure to note (tracking's pick, the blur preview).
    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }

    /// The view follows the tracked subject (auto framing's then off), or no longer.
    pub fn set_follow(&mut self, on: bool) {
        (self.follow, self.framing) = (on, self.framing && !on);
        self.dirty = true;
    }

    /// The view turned to preset `to` ([`Eye::turn`]): the Stream place's lens presets and Dewarp.
    pub fn turn(&mut self, to: Eye) {
        (self.view, self.eye) = (self.eye.turn(to, &self.view), to);
        self.dirty = true;
    }

    /// The view shown.
    pub fn view(&self) -> View {
        self.view
    }

    /// Shows preset `e` with view `v` (agents' `set_view`, `library::agent::aim`); `looked`: where it looks was set,
    /// which takes over from the follow view as a hand on the picture does.
    pub fn set_view(&mut self, e: Eye, v: View, looked: bool) {
        (self.eye, self.view, self.dirty) = (e, v, true);
        if looked {
            (self.follow, self.framing) = (false, false);
        }
    }

    /// One pass of the window asked for, which shows a change made from another thread (agents' `seek`, `play`,
    /// `pause`, `set_view`): only a pass ticks the player and draws the Viewer, and a playing one asks for its own.
    pub fn wake(&self) {
        self.ctx.request_repaint()
    }

    /// What agents read of it (`library::agent`).
    pub fn shows(&self) -> Shows {
        let s = self.s();
        let times = &s.v.times;
        let k = self.want.or(self.held.map(|p| p.k)).unwrap_or(0);
        let path = match self.cur {
            0 => self.work.main.first(),
            _ => self.work.lrv.as_ref(),
        };
        let raft = |p: &Pic| self.pano.as_ref().is_some_and(|x| x.0 == self.pose(p).1);
        Shows {
            path: path.cloned().unwrap_or_default(),
            proxy: self.cur == 1,
            len: s.v.end - times[0],
            frames: times.len(),
            fps: times.len() as f64 / s.v.end.max(1e-3),
            // a trailer without it: the lens pictures', twice as wide
            size: match self.facts().1 {
                [0, _] | [_, 0] => [2 * self.iw as u32, self.iw as u32],
                d => d,
            },
            k,
            t: times[k] - times[0],
            held: self.held.map(|p| (p.k, p.t - times[0])),
            raft: !self.playing && self.held.is_some_and(|p| raft(&p)),
            playing: self.playing,
            eye: self.eye,
            view: self.view,
            shape: self.size,
        }
    }

    /// The frame shown drawn off the screen at `size` as the live outputs draw it ([`crate::live::Source::draw`]: the
    /// view, the paused frame's RAFT stitch, never the privacy preview's blur) and submitted, for agents' `view_frame`
    /// (`library::agent`, holding GATE shared as the outputs' thread does) to read back once it let the player go
    /// ([`Drawn::read`]). None while none is shown.
    pub fn picture(&mut self, [w, h]: [u32; 2]) -> Option<Drawn> {
        self.held?;
        let t = self.g.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("agent's frame"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FMT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        crate::live::Source::draw(self, &t.create_view(&Default::default()), [w, h], false);
        Some(Drawn(self.g.clone(), t))
    }

    /// What runs on this clip that closing it ends ([`Drop`]): subject tracking, auto framing's analysis.
    pub fn runs(&self) -> Option<&'static str> {
        let on = |t: &Option<Arc<ai::Track>>| t.as_ref().is_some_and(|t| !t.st().over());
        match (on(&self.trk), on(&self.frm)) {
            (true, _) => Some("subject tracking"),
            (_, true) => Some("auto framing's analysis"),
            _ => None,
        }
    }
}

/// An agent's frame drawn and submitted ([`Player::picture`]).
pub struct Drawn(Arc<Gpu>, wgpu::Texture);

impl Drawn {
    /// Its RGBA8 rows, read back: waits for all the GPU's work so far (the window's, the outputs', exports'), so not
    /// under the player's lock, which the window and the outputs' thread take every frame.
    pub fn read(&self) -> Vec<u8> {
        stitch::read_texture(&self.0.device, &self.0.queue, &self.1)
    }
}

/// What agents read of a player ([`Player::shows`]): the file playing (the `.lrv` while it plays the proxy), its
/// length from the first frame, its frames and rate, the picture's equirect size (the trailer's, else its lens
/// pictures'); the frame shown or a seek's target and its time from the first frame, the frame drawn now and its time
/// (none before the first), whether that is the paused frame's RAFT stitch; whether it plays, the view; the Viewer's
/// picture as drawn last (px; 0: never).
pub struct Shows {
    pub path: PathBuf,
    pub proxy: bool,
    pub len: f64,
    pub frames: usize,
    pub fps: f64,
    pub size: [u32; 2],
    pub k: usize,
    pub t: f64,
    pub held: Option<(usize, f64)>,
    pub raft: bool,
    pub playing: bool,
    pub eye: Eye,
    pub view: View,
    pub shape: [u32; 2],
}

/// The player as a live source: the frame shown now, drawn like the viewer draws it (the RAFT stitch when paused);
/// the AAC packets as the audio clock passes them.
impl crate::live::Source for Player {
    /// The file playing: the `.lrv` once it plays the proxy.
    fn name(&self) -> &str {
        let f = match self.cur {
            0 => self.work.main.first(),
            _ => self.work.lrv.as_ref(),
        };
        f.and_then(|p| p.file_name()?.to_str()).unwrap_or("")
    }

    fn tick(&mut self, _: u64) {
        Player::tick(self, false)
    }

    fn ready(&self) -> bool {
        self.held.is_some()
    }

    fn draw(&mut self, t: &wgpu::TextureView, [w, h]: [u32; 2], pano: bool) {
        let Some(p) = self.held else { return };
        let (g, (o, key)) = (&self.g, self.pose(&p));
        let s = self.src[self.cur].as_ref().unwrap();
        s.pv.pose(&o);
        let mut seam = self.seam.as_mut().filter(|f| self.playing && f.id == s.id);
        if let Some(f) = &seam {
            f.pv.pose(&o);
        }
        let (w, h) = (w as f32, h as f32);
        let (v, r) = match (pano, self.eye.sphere) {
            (true, _) => (
                View {
                    mode: Mode::Equirect,
                    ..View::default()
                },
                [0.0, 0.0, w, h],
            ),
            // the whole sphere keeps its 2:1 in a flat picture
            (false, true) => {
                let (a, b) = (w.min(2.0 * h), h.min(w / 2.0));
                (self.view, [(w - a) / 2.0, (h - b) / 2.0, a, b])
            }
            _ => (self.view, [0.0, 0.0, w, h]),
        };
        let raft = self.pano.as_ref().filter(|x| !self.playing && x.0 == key);
        let src = s.src(&p);
        let tint = raft.is_none() && !self.tinted;
        let mut e = g.device.create_command_encoder(&Default::default());
        let mut run = false;
        if tint {
            s.pv.colour(&mut e, src, false);
            run = seam.as_mut().is_some_and(|f| f.frame(&mut e, src, false));
        }
        let pv = seam.as_ref().filter(|f| f.has && !f.off);
        let pv = pv.map_or(&s.pv, |f| &f.pv);
        pv.set(&v, r);
        {
            let mut rp = e.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("live"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: t,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            rp.set_viewport(r[0], r[1], r[2], r[3], 0.0, 1.0);
            match raft {
                Some((_, x)) => pv.draw(&mut rp, x),
                None => pv.draw(&mut rp, src),
            }
        }
        if raft.is_none() {
            s.v.acquire(g, &p);
        }
        g.queue.submit([e.finish()]);
        if let (true, Some(f)) = (run, seam) {
            let _ = f.go.send(());
        }
        self.tinted |= tint;
    }

    fn asc(&mut self) -> Option<&[u8]> {
        if self.tap.is_none() {
            let f = self.work.main.first().or(self.work.lrv.as_ref());
            self.tap = Some(f.and_then(|f| crate::live::Tap::open(f)));
        }
        self.tap.as_ref()?.as_ref().map(|t| &t.asc[..])
    }

    fn audio(&mut self, f: &mut dyn FnMut(Option<u64>, &[u8])) {
        if let (Some(c), Some(Some(t))) = (self.clock.get(), &mut self.tap) {
            t.take(c, crate::live::mono(), f);
        }
    }

    /// RAFT seams back off as for a late frame (in time they give up), once per second in which a tenth of the ticks
    /// or more were strained: the outputs need the GPU they take. A short burst (a catch-up, going live) costs one
    /// step, which frames on time undo.
    #[cfg(unix)]
    fn strained(&mut self) {
        let s = self.src[self.cur].as_ref().unwrap();
        let (id, fps) = (s.id, s.v.times.len() as f64 / s.v.end.max(1e-3));
        if strain(&mut self.strain, Instant::now(), fps)
            && let Some(f) = self.seam.as_mut().filter(|f| self.playing && f.id == id)
            && f.pace(true, fps)
        {
            self.note = Some(t("RAFT seam: the GPU can't keep up while playing").into());
        }
    }

    /// The tracked subject's box as the Viewer boxes it (missing or lost, their last one), while the view follows them
    /// (the run over); none for the whole sphere, which is drawn letterboxed.
    fn subject(&mut self, size: [u32; 2]) -> Option<Option<[f32; 4]>> {
        let t = (self.trk.as_ref()).filter(|t| self.follow && t.st() == ai::St::Done)?;
        let h = self.held.filter(|_| !self.eye.sphere)?;
        let k = self.main_k(&h);
        let s = t.at(k).zip(t.turn(k, self.pose(&h).0.q));
        Some(s.and_then(|(s, q)| crate::export::rect(&self.view, size, q * s.raw, s.size)))
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        if let (Some(h), Some(s)) = (self.held.take(), &self.src[self.cur]) {
            s.v.release(&self.g, &h);
        }
        // a run on this clip would hold the models to its end
        for t in self.trk.iter().chain(&self.frm) {
            t.stop.store(true, Relaxed);
        }
    }
}

/// The frame `dt` s from frame `k` of a video whose frames start at `times`, within its first and last.
fn hop(times: &[f64], k: usize, dt: f64) -> usize {
    let k = k.min(times.len().saturating_sub(1));
    clip::frame_at(times, times.get(k).map_or(0.0, |t| t + dt))
}

#[cfg(test)]
mod verify;

#[cfg(test)]
mod tests {
    use super::*;
    use child::Only;

    /// Linux and macOS: the outputs' strained ticks step RAFT back once per second with a tenth of its ticks strained: a
    /// burst of 5 (going live, a catch-up) one step, not the 5 that turned RAFT off at 29.97 fps; 3 a second for 5 s, 5
    /// steps.
    #[cfg(unix)]
    #[test]
    fn strain_steps() {
        let (t0, fps) = (Instant::now(), 30000.0 / 1001.0);
        let ms = |m: u64| t0 + Duration::from_millis(m);
        let mut w = None;
        let burst = (0..5).filter(|&i| strain(&mut w, ms(i * 34), fps)).count();
        assert_eq!(burst, 1);
        let mut w = None;
        let steady = (0..5)
            .flat_map(|s| (0..3).map(move |i| 2000 + s * 1000 + i * 100))
            .filter(|&m| strain(&mut w, ms(m), fps))
            .count();
        assert_eq!(steady, 5);
        // 2 a second: no step
        let mut w = None;
        let few = (0..10)
            .filter(|&i| strain(&mut w, ms(i * 500), fps))
            .count();
        assert_eq!(few, 0);
    }

    /// Shift+← / → go a second from the frame shown, to the frame showing then: at 30 fps 30 frames, from a frame
    /// between the start and a second the first, near the end the last.
    #[test]
    fn hop_second() {
        let t: Vec<f64> = (0..300).map(|i| i as f64 / 30.0).collect();
        assert_eq!(super::hop(&t, 45, 1.0), 75);
        assert_eq!(super::hop(&t, 45, -1.0), 15);
        assert_eq!(super::hop(&t, 20, -1.0), 0);
        assert_eq!(super::hop(&t, 290, 1.0), 299);
        // a variable rate: the frame showing a second on
        let v = [0.0, 0.5, 0.9, 1.2, 2.0];
        assert_eq!((super::hop(&v, 0, 1.0), super::hop(&v, 4, -1.0)), (2, 2));
    }

    /// The seek area in narrow panels (the hardware run's COSMIC-tiled window, 753 px with the side panels, once cut
    /// the volume slider off at its right edge): the transport row wraps, and all it paints, the volume's slider
    /// with its knob the last, ends inside the panel; at 420 px the right group (Loop, volume, menu, full screen)
    /// goes on a row of its own, below the timecode's.
    #[test]
    fn narrow_controls() {
        let Some(d) = std::env::var_os("X5_SAMPLES").map(PathBuf::from) else {
            eprintln!("X5_SAMPLES not set: skipping");
            return;
        };
        let g = Arc::new(Gpu::new().unwrap());
        let cx = Ctx::new(&g.device, &g.queue);
        let ctx = egui::Context::default();
        crate::theme::apply(&ctx);
        let w = crate::library::pair(&d.join("v635.insv"));
        let mut p = Player::open(&g, &cx, w, &ctx, &still(&g, &cx), &gyro::worker(), None).unwrap();
        p.marks = vec![1.0, 4.5];
        for width in (420..=760).step_by(20).map(|w| w as f32) {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 900.0),
                )),
                ..Default::default()
            };
            // twice: egui sizes some widgets from the frame before
            let mut o = None;
            for _ in 0..2 {
                let mut x = ctx.run_ui(input.clone(), |ui| {
                    egui::CentralPanel::default().show(ui, |ui| p.controls(ui));
                });
                // no renderer takes them (epaint's debug check panics on dropped deltas)
                x.textures_delta.clear();
                o = Some(x);
            }
            let o = o.unwrap();
            // the panel's own fill aside
            let rects: Vec<egui::Rect> = (o.shapes.iter())
                .map(|c| c.shape.visual_bounding_rect())
                .filter(|r| r.is_finite() && r.left() > 0.0)
                .collect();
            let end = rects.iter().map(|r| r.right()).fold(0.0, f32::max);
            assert!(
                end <= width - 8.0,
                "{width} px: it paints up to {end}, past the panel"
            );
            let text = |s: &str| {
                (o.shapes.iter()).find_map(|c| match &c.shape {
                    egui::Shape::Text(t) if t.galley.text().starts_with(s) => {
                        Some(t.galley.rect.translate(t.pos.to_vec2()))
                    }
                    _ => None,
                })
            };
            let (tc, lp) = (text("0:00.00").unwrap(), text("Loop").unwrap());
            if width == 420.0 {
                assert!(
                    lp.top() > tc.bottom(),
                    "{width} px: Loop beside the timecode"
                );
            }
        }
    }

    /// The lens presets: each one's projection and field of view, Dewarp's change (Wide to Panini, Linear to
    /// rectilinear, Narrow and Tiny Planet as they are), the default the rectilinear view the player always opened
    /// with; `view=`'s names and the hook ids; each preset's view through the editor's key (`to_edit`, a project
    /// file saved and loaded, `export::view`) the same projection, distance and field of view.
    #[test]
    fn lenses() {
        let p = |v: View| (v.mode, v.panini, v.planet, v.fov, v.pitch);
        let l = |l: Lens, d| p(l.view(d));
        assert_eq!(
            l(Lens::Planet, false),
            (Mode::Planet, 0.0, 1.0, 280.0, -90.0)
        );
        assert_eq!(l(Lens::Wide, false), (Mode::Planet, 0.0, 0.5, 150.0, 0.0));
        assert_eq!(
            l(Lens::Wide, true),
            (Mode::Perspective, 1.0, 1.0, 150.0, 0.0)
        );
        assert_eq!(
            l(Lens::Linear, false),
            (Mode::Planet, 0.0, 0.25, 100.0, 0.0)
        );
        assert_eq!(
            l(Lens::Linear, true),
            (Mode::Perspective, 0.0, 1.0, 100.0, 0.0)
        );
        assert_eq!(
            l(Lens::Narrow, false),
            (Mode::Perspective, 0.0, 1.0, 70.0, 0.0)
        );
        for x in [Lens::Planet, Lens::Narrow] {
            assert_eq!(l(x, true), l(x, false));
        }
        for x in Lens::ALL {
            let ([a, b], f) = (x.fov(), x.view(false).fov);
            assert!(a <= f && f <= b, "{x:?}");
            assert_eq!(x.bends(), matches!(x, Lens::Wide | Lens::Linear));
            assert_eq!(Lens::parse(LENSES[x as usize].1), Some(x));
        }
        assert_eq!(Lens::parse("megaview"), None);
        let e = |lens, dewarp| Eye {
            lens,
            dewarp,
            sphere: false,
        };
        let straight: Vec<Eye> = (Lens::ALL.iter())
            .flat_map(|&x| [e(x, false), e(x, true)])
            .filter(|e| e.straight())
            .collect();
        assert_eq!(
            straight,
            [
                e(Lens::Linear, true),
                e(Lens::Narrow, false),
                e(Lens::Narrow, true)
            ]
        );
        assert_eq!(p(Eye::default().view()), p(Look::Perspective.view()));
        // the hook's names: the same projection the look had, in its preset
        for (s, x) in [
            ("perspective", Eye::default()),
            ("panini", e(Lens::Wide, true)),
            ("planet", e(Lens::Planet, true)),
            (
                "equirect",
                Eye {
                    sphere: true,
                    ..Eye::default()
                },
            ),
        ] {
            let look = Look::parse(s).unwrap();
            assert_eq!(Eye::of(look), x, "{s}");
            let (a, b) = (x.view(), look.view());
            assert_eq!(
                (a.mode, a.panini, a.planet, a.pitch),
                (b.mode, b.panini, b.planet, b.pitch),
                "{s}"
            );
        }
        // Dewarp alone keeps where it looks and the zoom (within the range); another preset only the heading
        let v = View {
            yaw: 30.0,
            pitch: 10.0,
            fov: 230.0,
            ..e(Lens::Wide, false).view()
        };
        let w = e(Lens::Wide, false).turn(e(Lens::Wide, true), &v);
        assert_eq!(p(w), (Mode::Perspective, 1.0, 1.0, 220.0, 10.0));
        assert_eq!(w.yaw, 30.0);
        let n = e(Lens::Wide, false).turn(e(Lens::Narrow, true), &v);
        assert_eq!((p(n), n.yaw), (l(Lens::Narrow, true), 30.0));
        // the editor's keys and project files
        let mut pj = edit::Project::new(edit::Rate { num: 30, den: 1 }).unwrap();
        let f = pj.file("/v/a.insv", 10.0).unwrap();
        pj.insert(0, edit::Clip::new(f, 0.0, 9.0)).unwrap();
        let eyes: Vec<Eye> = (Lens::ALL.iter())
            .flat_map(|&x| [e(x, false), e(x, true)])
            .collect();
        for (i, x) in eyes.iter().enumerate() {
            let k = crate::editor::to_edit(&x.view());
            pj.key(edit::On::Out, i as f64, k, edit::Ease::Hold)
                .unwrap();
        }
        let back = edit::Project::load(&pj.save()).unwrap();
        let keys = &back.tl().out.view;
        assert_eq!(keys.len(), eyes.len());
        for (k, x) in keys.iter().zip(&eyes) {
            let (a, b) = (::export::view(&k.v), x.view());
            assert_eq!(
                (a.mode, a.panini, a.planet),
                (b.mode, b.panini, b.planet),
                "{x:?}"
            );
            assert!(
                (a.fov - b.fov).abs() < 1e-3 && (a.pitch - b.pitch).abs() < 1e-3,
                "{x:?}"
            );
        }
    }

    /// The audio goes to the default output only when the stream on the picked device failed (media hands cpal's
    /// error over inside an `Other`): a file whose AAC layout only a program config element gives (ffmpeg's of the
    /// quad layout), which `media::audio::Aac::of` refuses (`Other` as well), is no stream failure and goes to the
    /// silent clock without a second open, nor is a file without an AAC track.
    #[test]
    fn fallback_kind() {
        let f = std::env::var_os("X5_FIXTURES")
            .map_or_else(std::env::temp_dir, PathBuf::from)
            .join(format!("x5desk-pce-{}.mp4", std::process::id()));
        let o = std::process::Command::new("ffmpeg")
            .stdio_only()
            .args(["-v", "error", "-y", "-f", "lavfi", "-i", "sine=f=440:d=1"])
            .args(["-af", "aformat=channel_layouts=quad", "-c:a", "aac"])
            .arg(&f)
            .status()
            .expect("ffmpeg");
        assert!(o.success());
        let r = audio::Player::open_on(&f, None).map(|_| ());
        let (_, _, _, sound) = audio(&f, 1.0, None);
        std::fs::remove_file(&f).unwrap();
        let e = r.unwrap_err();
        println!("a PCE: {e} ({:?}), sound {sound}", e.kind());
        assert!(e.to_string().contains("program config element"), "{e}");
        assert!(e.kind() == std::io::ErrorKind::Other && !lost(&e) && !sound);
        let dev = cpal::Error::new(cpal::ErrorKind::DeviceNotAvailable);
        assert!(lost(&std::io::Error::other(dev)));
        assert!(!lost(&std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "no AAC track"
        )));
    }

    /// A file without an AAC track plays on the silent clock: held at open, wall time while playing, exactly on a
    /// seek target.
    #[test]
    fn fallback_clock() {
        let Some(d) = std::env::var_os("X5_SAMPLES").map(PathBuf::from) else {
            eprintln!("X5_SAMPLES not set: skipping");
            return;
        };
        let f = std::env::var_os("X5_FIXTURES")
            .map_or_else(std::env::temp_dir, PathBuf::from)
            .join(format!("x5desk-noaudio-{}.mp4", std::process::id()));
        let o = std::process::Command::new("ffmpeg")
            .stdio_only()
            .args(["-v", "error", "-y", "-i"])
            .arg(d.join("v635.lrv"))
            .args(["-map", "0:v", "-c", "copy"])
            .arg(&f)
            .status()
            .expect("ffmpeg");
        assert!(o.success());
        let (a, c, off, sound) = audio(&f, 5.77, None);
        std::fs::remove_file(&f).unwrap();
        assert!(!sound);
        assert_eq!(off, 0.0);
        thread::sleep(Duration::from_millis(50));
        assert_eq!(c.get(), Some(0.0), "held at open");
        let t0 = Instant::now();
        a.cmd(Cmd::Play);
        thread::sleep(Duration::from_millis(200));
        let (x, w) = (c.get().unwrap(), t0.elapsed().as_secs_f64());
        println!("silent clock {x:.4} s after {w:.4} s wall");
        assert!((x - w).abs() < 0.02);
        a.cmd(Cmd::Seek(2.0));
        let t1 = Instant::now();
        let x = loop {
            if let Some(x) = c.get() {
                break x;
            }
            assert!(t1.elapsed() < Duration::from_secs(1));
            thread::yield_now();
        };
        assert!((2.0..2.01).contains(&x), "after seek {x}");
    }

    /// A readback target of the viewer's format.
    fn target(g: &Gpu, w: u32, h: u32) -> (wgpu::Texture, wgpu::TextureView) {
        let t = g.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FMT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let v = t.create_view(&Default::default());
        (t, v)
    }

    /// Tracking's pick on v606's frame 0 (`X5_SAMPLES`; `X5_PICK` = `<file>:<frame>` entries, `;` between them,
    /// instead): armed on the paused frame the player finds its people and animals (on v606 a person or more); a click
    /// on the centre of the biggest person's box starts a run from that frame whose first box is that box. What
    /// `Ai::pick` finds there (a click off the boxes searches so) is printed, with its IoU against the box. The paused
    /// view with the boxes as the viewer draws them (yellow; the click's run's first box green, the search's blue)
    /// goes to `X5_FIXTURES` as `pick-<file>-<frame>-<view>.jpg`: perspective and Panini on that person (else the
    /// first found), the equirect, the equirect with them on its edge, the tiny planet, a perspective view on the box
    /// nearest a pole.
    #[test]
    fn pick() {
        let Some(d) = std::env::var_os("X5_SAMPLES").map(PathBuf::from) else {
            eprintln!("X5_SAMPLES not set: skipping");
            return;
        };
        let out = std::env::var_os("X5_FIXTURES").map_or_else(std::env::temp_dir, PathBuf::from);
        let _e = crate::gpu::Engine::busy();
        let g = Arc::new(Gpu::new().unwrap());
        let cx = Ctx::new(&g.device, &g.queue);
        let ctx = egui::Context::default();
        let (st, gw) = (still(&g, &cx), gyro::worker());
        let v606 = format!("{}:0", d.join("v606.insv").display());
        let list = std::env::var("X5_PICK").unwrap_or(v606.clone());
        // every entry's pictures first
        let mut bad = vec![];
        for e in list.split(';') {
            let (f, k) = e.rsplit_once(':').unwrap();
            let w = crate::library::pair(Path::new(f));
            let mut p = Player::open(&g, &cx, w, &ctx, &st, &gw, None).unwrap();
            p.seek(k.parse().unwrap());
            p.arm = true;
            let t0 = Instant::now();
            let run = |p: &mut Player, done: &dyn Fn(&Player) -> bool| {
                while !done(p) {
                    p.tick(false);
                    assert!(t0.elapsed().as_secs() < 600, "{e}: stuck");
                    thread::sleep(Duration::from_millis(5));
                }
            };
            run(&mut p, &|p| p.idle());
            let (k0, v) = p.dets.clone().unwrap();
            let name = |c: u32| track::CLASSES[c as usize];
            eprintln!(
                "{e}: frame {} found in {:.1} s: {:?}",
                k0.0,
                t0.elapsed().as_secs_f64(),
                (v.iter())
                    .map(|x| (name(x.cls), track::yaw_pitch(x.dir), x.size, x.score))
                    .collect::<Vec<_>>()
            );
            let b = (v.iter().filter(|x| x.cls == 0)).max_by(|a, b| {
                a.size
                    .element_product()
                    .total_cmp(&b.size.element_product())
            });
            assert!(b.is_some() || e != v606, "{e}: no person");
            let s = b.map(|b| {
                // the run's start frame and first box, and its IoU against the box
                let go = |p: &mut Player, click: bool| {
                    (p.trk, p.arm) = (None, true);
                    match click {
                        true => p.click(k0, b.dir),
                        false => p.find(k0, Some(b.dir)),
                    }
                    run(p, &|p| (p.trk.as_ref()).is_some_and(|t| t.at(k0.0).is_some()));
                    let t = p.trk.clone().unwrap();
                    t.stop.store(true, Relaxed);
                    crate::ai::tests::wait(|| t.st(), 60);
                    let s = t.at(k0.0).unwrap();
                    (t.k0, s, track::iou((b.dir, b.size), (s.raw, s.size), false))
                };
                let ((k1, s1, i1), (k2, s2, i2)) = (go(&mut p, true), go(&mut p, false));
                eprintln!(
                    "{e}: clicked at {:?} {:?}: the run's first box IoU {i1:.3}; Ai::pick's there {:?} {:?}, \
                     IoU {i2:.3}",
                    track::yaw_pitch(b.dir),
                    b.size,
                    track::yaw_pitch(s2.raw),
                    s2.size
                );
                if k1 != k0.0 || k2 != k0.0 || i1 < 0.999 {
                    bad.push(format!("{e}: from frames {k1}, {k2}, IoU {i1}"));
                }
                [s1, s2]
            });
            let [yaw, pitch] = (b.or(v.first())).map_or([0.0; 2], |x| track::yaw_pitch(x.dir));
            let [py, pp] = (v.iter().map(|x| track::yaw_pitch(x.dir)))
                .max_by(|a, b| a[1].abs().total_cmp(&b[1].abs()))
                .unwrap_or([0.0; 2]);
            let stem = Path::new(f).file_stem().unwrap().to_string_lossy();
            for (name, l, yaw, pitch) in [
                ("perspective", Look::Perspective, yaw, pitch),
                ("panini", Look::Panini, yaw, pitch),
                ("equirect", Look::Equirect, 0.0, 0.0),
                ("wrap", Look::Equirect, yaw + 180.0, 0.0),
                ("planet", Look::Planet, yaw, -90.0),
                // the box nearest a pole, the view on it
                ("pole", Look::Perspective, py, pp),
            ] {
                (p.eye, p.view) = (
                    Eye::of(l),
                    View {
                        yaw,
                        pitch,
                        ..l.view()
                    },
                );
                let (w, h) = if l == Look::Equirect {
                    (1600, 800)
                } else {
                    (1280, 720)
                };
                let (tex, tv) = target(&g, w, h);
                crate::live::Source::draw(&mut p, &tv, [w, h], false);
                let mut px = stitch::read_texture(&g.device, &g.queue, &tex);
                let r = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(w as f32, h as f32));
                let runs = (s.iter().flatten()).zip([[0, 230, 60], [40, 120, 255]]);
                let boxes = (v.iter().map(|x| (x.dir, x.size, [255, 230, 0])))
                    .chain(runs.map(|(s, c)| (s.raw, s.size, c)));
                for (dir, size, c) in boxes {
                    for l in crate::ai::outline(&p.view, r, dir, size) {
                        for ab in l.windows(2) {
                            // the side clipped to 1 px inside the picture (Liang–Barsky), then 3 px thick
                            let (a, d) = (ab[0], ab[1] - ab[0]);
                            let (mut u0, mut u1) = (0f32, 1f32);
                            let (x1, y1) = (w as f32 - 2.0, h as f32 - 2.0);
                            for (p, q) in [
                                (-d.x, a.x - 1.0),
                                (d.x, x1 - a.x),
                                (-d.y, a.y - 1.0),
                                (d.y, y1 - a.y),
                            ] {
                                if p == 0.0 {
                                    u1 = if q < 0.0 { -1.0 } else { u1 };
                                } else if p < 0.0 {
                                    u0 = u0.max(q / p);
                                } else {
                                    u1 = u1.min(q / p);
                                }
                            }
                            let n = (d.length() * (u1 - u0)).ceil().max(1.0) as usize;
                            for i in (0..=n).filter(|_| u0 <= u1) {
                                // a far end's rounding can land a hair outside
                                let q = (a + d * (u0 + (u1 - u0) * i as f32 / n as f32))
                                    .clamp(egui::pos2(1.0, 1.0), egui::pos2(x1, y1));
                                for j in 0..9 {
                                    let (x, y) = (q.x as u32 + j % 3 - 1, q.y as u32 + j / 3 - 1);
                                    px[(y * w + x) as usize * 4..][..3].copy_from_slice(&c);
                                }
                            }
                        }
                    }
                }
                let o = out.join(format!("pick-{stem}-{}-{name}.jpg", k0.0));
                std::fs::write(&o, media::jpeg::encode(&px, w, h, 90, None).unwrap()).unwrap();
            }
        }
        assert!(bad.is_empty(), "{bad:?}");
    }

    /// RAFT on played frames holds its flow between runs: on a static scene (v635's frame 0 shown again and again,
    /// a run every 3rd time) the flow drawn at every frame is that of a fresh RAFT run on the frame.
    #[test]
    fn seam_static() {
        let Some(d) = std::env::var_os("X5_SAMPLES").map(PathBuf::from) else {
            eprintln!("X5_SAMPLES not set: skipping");
            return;
        };
        let _e = crate::gpu::Engine::busy();
        let g = Arc::new(Gpu::new().unwrap());
        let cx = Ctx::new(&g.device, &g.queue);
        let ctx = egui::Context::default();
        let f = d.join("v635.insv");
        let m = Trailer::open(&f).unwrap().meta;
        let mut s = Src::open(&g, &cx, std::slice::from_ref(&f), &m, 3840.0, 1, &ctx).unwrap();
        s.v.seek(&g, 0, None);
        let t0 = Instant::now();
        let p = loop {
            if let (Some(p), _) = s.v.take(s.v.times[0], false) {
                break p;
            }
            assert!(t0.elapsed().as_secs() < 10, "no frame");
            thread::sleep(Duration::from_millis(1));
        };
        let o = Pose::euler(0.0, 0.0, if m.stream == 4 { 180.0 } else { 0.0 });
        let src = s.src(&p);
        // fresh: a stitcher of its own, one colour fit and one run
        let raft = Raft::new(&g.instance, &g.adapter, &g.device, &g.queue).unwrap();
        let opts = Opts {
            blend: s.blend,
            flow: Some(Flow::RAFT),
            ..Default::default()
        };
        let mut st = Stitcher::new(&cx, &s.cal, s.fr, 8, 2, opts).unwrap();
        st.pose(&o);
        let mut e = g.device.create_command_encoder(&Default::default());
        st.encode(&mut e, src);
        st.belt(&mut e, src, &raft);
        s.v.acquire(&g, &p);
        g.queue.submit([e.finish()]);
        st.flow(&raft).unwrap();
        let fresh = st.flows().unwrap();
        let mut f = Seam::new(&g, &cx, &s).unwrap();
        while f.raft.is_none() {
            f.poll().unwrap();
            assert!(t0.elapsed().as_secs() < 60, "no model");
            thread::sleep(Duration::from_millis(1));
        }
        f.n = 3;
        let mut runs = 0;
        for k in 0..10 {
            f.pv.pose(&o);
            let mut e = g.device.create_command_encoder(&Default::default());
            let run = f.frame(&mut e, src, false);
            s.v.acquire(&g, &p);
            g.queue.submit([e.finish()]);
            if run {
                f.go.send(()).unwrap();
                runs += 1;
            }
            while f.busy {
                f.poll().unwrap();
                thread::sleep(Duration::from_millis(1));
            }
            if !f.has {
                continue;
            }
            let fl = f.st.lock().unwrap().flows().unwrap();
            let dev = (fl.iter().flatten())
                .zip(fresh.iter().flatten())
                .map(|(a, b)| (a - b).abs())
                .fold(0f32, f32::max);
            eprintln!("frame {k}: run {run}, flow drawn vs fresh: max |Δ| {dev:e} px");
            assert!(dev < 1e-3, "frame {k}: {dev} px");
        }
        assert_eq!(runs, 3);
        s.v.release(&g, &p);
    }

    /// Linux: the player as the outputs see it, `back` false keeping their strained ticks from it (no back-off).
    #[cfg(target_os = "linux")]
    struct Strain {
        p: Player,
        back: bool,
        strained: u32,
        steps: u32,
    }

    #[cfg(target_os = "linux")]
    impl crate::live::Source for Strain {
        fn name(&self) -> &str {
            crate::live::Source::name(&self.p)
        }

        /// The player's own back-off (its frames late) left out: it depends on the phase of the clip's clock against the
        /// outputs', another each run.
        fn tick(&mut self, at: u64) {
            let was = self.p.seam.as_ref().map(|f| (f.n, f.off));
            crate::live::Source::tick(&mut self.p, at);
            if let (Some(f), Some(w)) = (&mut self.p.seam, was)
                && f.n > w.0
            {
                (f.n, f.off) = w;
            }
        }

        fn ready(&self) -> bool {
            self.p.ready()
        }

        fn draw(&mut self, t: &wgpu::TextureView, size: [u32; 2], pano: bool) {
            crate::live::Source::draw(&mut self.p, t, size, pano)
        }

        fn asc(&mut self) -> Option<&[u8]> {
            None
        }

        fn audio(&mut self, _: &mut dyn FnMut(Option<u64>, &[u8])) {}

        fn strained(&mut self) {
            self.strained += 1;
            if self.back {
                let n = self.p.seam.as_ref().map(|f| f.n);
                self.p.strained();
                self.steps += (self.p.seam.as_ref().map(|f| f.n) != n) as u32;
            }
        }
    }

    /// A measurement (Linux): v635 playing with the RAFT seam option into both OBS sources for 20 s, without the
    /// back-off and with it: the strained ticks, the frames between RAFT runs at the end (`off`: it gave up), and when
    /// the GPU finished the view's frames after their tick. `cargo test --release -p app raft_outputs -- --ignored
    /// --nocapture`.
    #[cfg(target_os = "linux")]
    #[test]
    #[ignore]
    fn raft_outputs() {
        use crate::live::{Hook, Live, Src};
        use live::obs::{Client, Msg};
        use std::{
            os::fd::{AsFd, AsRawFd},
            sync::atomic::AtomicBool,
        };
        let d = PathBuf::from(std::env::var_os("X5_SAMPLES").expect("X5_SAMPLES"));
        let _e = crate::gpu::Engine::busy();
        let g = Arc::new(Gpu::new().unwrap());
        let cx = Ctx::new(&g.device, &g.queue);
        let ctx = egui::Context::default();
        let run =
            std::env::var_os("XDG_RUNTIME_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
        for back in [false, true] {
            let w = crate::library::pair(&d.join("v635.insv"));
            let mut p =
                Player::open(&g, &cx, w, &ctx, &still(&g, &cx), &gyro::worker(), None).unwrap();
            (p.looping, p.flow, p.view.yaw) = (true, true, 90.0);
            p.play();
            let src = Arc::new(Mutex::new(Strain {
                p,
                back,
                strained: 0,
                steps: 0,
            }));
            let sock = run.join(format!(
                "x5desk-raft-{}-{back}/obs.sock",
                std::process::id()
            ));
            let hook = Hook {
                obs: true,
                fps: Some(60),
                sock: Some(sock.clone()),
                ..Default::default()
            };
            let mut l = Live::new(&g, &cx, &ctx, Some(hook));
            l.tick(Some(src.clone() as Src));
            let stop = Arc::new(AtomicBool::new(false));
            // the view's frames: ms from their tick to the GPU done with them
            let ms = Arc::new(Mutex::new(vec![]));
            let th = [1, 2].map(|id| {
                let (mut c, stop) = (Client::connect(&sock, 0, &[]).unwrap(), stop.clone());
                let ms = ms.clone();
                thread::spawn(move || {
                    while !stop.load(Relaxed) {
                        match c.recv(Some(Duration::from_millis(5))) {
                            Ok(Msg::Hello(_)) => c.select(id).unwrap(),
                            Ok(Msg::Frame { src, f, sync, .. }) => {
                                let mut pf = libc::pollfd {
                                    fd: sync.as_ref().unwrap().as_fd().as_raw_fd(),
                                    events: libc::POLLIN,
                                    revents: 0,
                                };
                                assert_eq!(unsafe { libc::poll(&mut pf, 1, 5000) }, 1);
                                if id == 2 {
                                    let t = (crate::live::mono() - f.ts) as f64 / 1e6;
                                    ms.lock().unwrap().push(t);
                                }
                                c.done(src, f.buf).unwrap();
                            }
                            _ => {}
                        }
                    }
                })
            });
            // from the first flow on (it compiles kernels first)
            let t0 = Instant::now();
            while !src.lock().unwrap().p.seam.as_ref().is_some_and(|f| f.has) {
                assert!(t0.elapsed().as_secs() < 120, "no flow");
                thread::sleep(Duration::from_millis(10));
            }
            let (a, i) = (src.lock().unwrap().strained, ms.lock().unwrap().len());
            let mut ns = vec![];
            for _ in 0..20 {
                thread::sleep(Duration::from_secs(1));
                let s = src.lock().unwrap();
                let f = s.p.seam.as_ref().unwrap();
                ns.push(if f.off { 0 } else { f.n });
            }
            let (k, steps) = {
                let s = src.lock().unwrap();
                (s.strained - a, s.steps)
            };
            stop.store(true, Relaxed);
            th.into_iter().for_each(|t| t.join().unwrap());
            drop(l);
            let _ = std::fs::remove_dir(sock.parent().unwrap());
            let mut ms = ms.lock().unwrap().split_off(i);
            ms.sort_by(f64::total_cmp);
            let q = |x: f64| ms[((ms.len() - 1) as f64 * x) as usize];
            println!(
                "back-off {back}: {k} strained ticks in 20 s, {steps} steps, frames between RAFT runs each second \
                 (0: given up) {ns:?}; {} frames done after ms p50 {:.1} p90 {:.1} p99 {:.1} max {:.1}, {} over 17 ms",
                ms.len(),
                q(0.5),
                q(0.9),
                q(0.99),
                q(1.0),
                ms.iter().filter(|&&x| x > 17.0).count()
            );
        }
    }

    /// The RAFT seam option while playing v635 (drawn as the live output draws, 640 × 360, across the seam): off, a
    /// played frame is the template preview's picture, as before the option; on, once its first flow is in, the seam
    /// preview's.
    #[test]
    fn seam_option() {
        let Some(d) = std::env::var_os("X5_SAMPLES").map(PathBuf::from) else {
            eprintln!("X5_SAMPLES not set: skipping");
            return;
        };
        let _e = crate::gpu::Engine::busy();
        let g = Arc::new(Gpu::new().unwrap());
        let cx = Ctx::new(&g.device, &g.queue);
        let ctx = egui::Context::default();
        let w = crate::library::pair(&d.join("v635.insv"));
        let mut p = Player::open(&g, &cx, w, &ctx, &still(&g, &cx), &gyro::worker(), None).unwrap();
        // looking along the seam
        (p.looping, p.flow, p.view.yaw) = (true, false, 90.0);
        p.play();
        let (tex, tv) = target(&g, 640, 360);
        // the next new frame drawn, and the same frame through the template preview and through the seam's
        let shot = |p: &mut Player| {
            let t0 = Instant::now();
            while !p.fresh || p.want.is_some() {
                p.tick(false);
                assert!(t0.elapsed().as_secs() < 60, "no frame");
                thread::sleep(Duration::from_millis(1));
            }
            p.fresh = false;
            crate::live::Source::draw(p, &tv, [640, 360], false);
            let a = stitch::read_texture(&g.device, &g.queue, &tex);
            let h = p.held.unwrap();
            let (o, _) = p.pose(&h);
            let s = p.s();
            let r = |pv: &Preview| {
                pv.pose(&o);
                let mut e = g.device.create_command_encoder(&Default::default());
                pv.render(&mut e, &tv, [640, 360], &p.view, s.src(&h));
                s.v.acquire(&g, &h);
                g.queue.submit([e.finish()]);
                stitch::read_texture(&g.device, &g.queue, &tex)
            };
            let tpl = r(&s.pv);
            let flow = (p.seam.as_ref().filter(|f| f.has && !f.off)).map(|f| r(&f.pv));
            (a, tpl, flow)
        };
        for _ in 0..5 {
            let (a, tpl, flow) = shot(&mut p);
            assert!(
                flow.is_none() && a == tpl,
                "off: the template preview's picture"
            );
        }
        p.flow = true;
        let t0 = Instant::now();
        // once a flow is in no run starts, and a frame is compared with none out; the pacing left out (this loop,
        // reading pictures back, drops frames of its own)
        loop {
            let ready = p.seam.as_mut().is_some_and(|f| {
                // a late frame doubles `n`, and a run still out ends `cold`
                (f.n, f.off) = (if f.has { 1 << 32 } else { 1 }, false);
                f.cold |= f.has;
                f.has && !f.busy
            });
            let (a, tpl, flow) = shot(&mut p);
            if let (true, Some(flow)) = (ready, flow) {
                let n = a.iter().zip(&tpl).filter(|(x, y)| x != y).count();
                eprintln!(
                    "on, {:.1} s in: the seam preview's picture, {n} bytes from the template's",
                    t0.elapsed().as_secs_f64()
                );
                assert!(a == flow && n > 0);
                break;
            }
            assert!(t0.elapsed().as_secs() < 120, "no flow");
        }
    }
}
