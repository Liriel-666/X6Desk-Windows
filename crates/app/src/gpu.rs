//! The one GPU setup of a process, the window's and the headless MCP server's: the device (`video::Gpu`; the next
//! adapter when the default's device doesn't open; only on the adapter the self-test child passed, an MCP host's at
//! its first job, the window's at every start: `export::agent::Check`, [`CHECK`]), burn's
//! cache dir before burn attaches (else cubecl keeps it under its Target root: an MCP client's project's `target/`),
//! burn attached, the device's error policy, the export threads' locks. The window panics on an uncaptured error, as
//! wgpu does (`crate::errors`: a bug), and remembers a lost device for the next start ([`Lost`], [`ask`]); a headless
//! host logs and counts it instead ([`Policy::Log`]): the handler runs on whatever thread made the failing call, a
//! lane's or a tokio worker's, in the process that holds the camera. wgpu hands a lost device to no error handler, and
//! cubecl only logs it (a host keeps its device-lost callback: replacing it blinds burn), so a headless host also
//! installs a `log` logger, which notes cubecl's loss line ([`Watch`]).

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, OnceLock, PoisonError,
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime},
};

/// What the window's start check (`export::agent::Check`) failed on: Settings' Graphics says so, its alert once
/// (`settings::Settings::alert`).
pub static CHECK: OnceLock<Failed> = OnceLock::new();

/// [`CHECK`]'s.
#[derive(Clone, Debug, PartialEq)]
pub enum Failed {
    /// it passed over the GPU this start would have taken (name, why up to the passing over's next `; `): the window
    /// runs on another
    Over(String, String),
    /// no GPU passed (why): the window runs on what it would have taken anyway; `--gpu`'s value when it chose that one
    Anyway(String, Option<String>),
}

/// What `open(.., attach: false)` says instead of attaching.
pub const NOATTACH: &str = "attach turned off (X5DESK_TEST=mcp-noattach)";
/// Log lines a minute at most (warn and up).
const LINES: u32 = 20;

/// What a headless device reports to: its log lines (the newest host's sink), the uncaptured errors so far, whether a
/// probe is due (an out-of-memory or internal error outside a scope, cubecl's loss line).
pub struct Watch {
    pub sink: Mutex<Arc<dyn Fn(String) + Send + Sync>>,
    pub errors: AtomicU32,
    pub suspect: AtomicBool,
}

impl Default for Watch {
    fn default() -> Watch {
        Watch {
            sink: Mutex::new(Arc::new(|_| {})),
            errors: AtomicU32::new(0),
            suspect: AtomicBool::new(false),
        }
    }
}

impl Watch {
    /// `l` into the sink, with no lock held while it writes.
    pub fn line(&self, l: String) {
        let f = self
            .sink
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        f(l)
    }
}

/// The device's error policy: the window's panic (and the file a lost device is remembered in: [`Lost::file`]), or a
/// headless host's log.
pub enum Policy {
    Panic(Option<PathBuf>),
    Log(Arc<Watch>),
}

/// The adapter whose device the window lost, as `gpu-lost` beside the settings file remembers it until the user
/// decides at a start (`settings::chosen`): name, vendor, device and driver, when (Unix time), how the loss showed
/// (the device-lost callback's reason, or the error before it).
#[derive(Clone, Debug, PartialEq)]
pub struct Lost {
    pub name: String,
    pub vendor: u32,
    pub device: u32,
    pub driver: String,
    pub at: u64,
    pub why: String,
}

impl Lost {
    /// Beside the settings file `f`.
    pub fn file(f: &Path) -> PathBuf {
        f.with_file_name("gpu-lost")
    }

    /// Adapter `i`, lost now.
    pub fn of(i: &wgpu::AdapterInfo, why: &str) -> Lost {
        Lost {
            name: i.name.clone(),
            vendor: i.vendor,
            device: i.device,
            driver: crate::settings::driver(i),
            at: (SystemTime::now().duration_since(SystemTime::UNIX_EPOCH))
                .map_or(0, |d| d.as_secs()),
            why: why.replace('\n', " "),
        }
    }

    /// `key=value` lines, written whole (a new file renamed over it, as the settings file is).
    pub fn write(&self, f: &Path) -> std::io::Result<()> {
        let s = format!(
            "name={}\nvendor={:04x}\ndevice={:04x}\ndriver={}\nat={}\nwhy={}\n",
            self.name, self.vendor, self.device, self.driver, self.at, self.why
        );
        let t = f.with_extension("new");
        std::fs::write(&t, s).and_then(|_| std::fs::rename(&t, f))
    }

    /// None: no file, or no name in it.
    pub fn read(f: &Path) -> Option<Lost> {
        let s = std::fs::read_to_string(f).ok()?;
        let v =
            |k: &str| (s.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix('='))).unwrap_or("");
        let x = |k| u32::from_str_radix(v(k), 16).unwrap_or(0);
        let name = v("name").to_string();
        (!name.is_empty()).then(|| Lost {
            name,
            vendor: x("vendor"),
            device: x("device"),
            driver: v("driver").into(),
            at: v("at").parse().unwrap_or(0),
            why: v("why").into(),
        })
    }

    /// `i` is this adapter: name, vendor and device (with another driver too).
    pub fn is(&self, i: &wgpu::AdapterInfo) -> bool {
        (i.name.as_str(), i.vendor, i.device) == (self.name.as_str(), self.vendor, self.device)
    }
}

/// What a start without `--gpu` does about a [`Lost`] adapter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ask {
    /// the start takes another (picked in Settings; under Automatic the fastest, or the lost one is missing)
    No,
    /// it takes the lost one, the only adapter: the window comes up on it, Settings says so at this start alone (the
    /// marker cleared)
    Only,
    /// it would take the lost one: the window comes up on another and asks; `here`: listed now (else the Settings
    /// pick names it, unplugged or its driver gone)
    Other { here: bool },
}

/// [`Ask`] about `l` given the GPU picked in Settings (`pick`, an adapter's name; None: Automatic) and the adapters
/// (`list`: each one's info, whether it is Automatic's: `video::infos`). The start would take the pick when it is
/// here, else Automatic's; a pick naming `l` while it is missing asks too.
pub fn ask(l: &Lost, pick: Option<&str>, list: &[(wgpu::AdapterInfo, bool)]) -> Ask {
    let took = match (pick, pick.and_then(|n| list.iter().find(|x| x.0.name == n))) {
        (_, Some(x)) => l.is(&x.0),
        (Some(n), None) if n == l.name => true,
        _ => list.iter().any(|x| x.1 && l.is(&x.0)),
    };
    let here = list.iter().any(|x| l.is(&x.0));
    match (took, list.iter().any(|x| !l.is(&x.0))) {
        (false, _) => Ask::No,
        (true, false) => Ask::Only,
        (true, true) => Ask::Other { here },
    }
}

/// Once per process: the device (the default adapter, else the next whose device opens: `video::Gpu::first`, of the
/// adapters `take` accepts, and the window's start check `ck`, awaited at the first, whose passing over leads the
/// device's); `cache` for burn (None: memory only); burn attached (`attach`; a headless host's panic in it is an error,
/// the window's ends the app), first, as cubecl installs its own error handler then; the error policy; `GATE` and
/// `BURN` for the export threads. Err: no device. Ok: it, and whether burn attached (RAFT off when not).
pub fn open(
    cache: Option<&Path>,
    p: Policy,
    attach: bool,
    take: impl Fn(&wgpu::AdapterInfo) -> bool,
    ck: Option<&crate::export::agent::Check>,
) -> Result<(Arc<video::Gpu>, Result<(), String>), String> {
    let started = Instant::now();
    eprintln!("x5desk: GPU startup: enumerating adapters and opening device");
    let (mut g, ()) = video::Gpu::first(
        |_, a| take(a) && ck.is_none_or(|c| c.take(a)),
        |_, _| Ok::<_, video::Error>(()),
    )
    .map_err(|e| e.to_string())?;
    if let Some(c) = ck {
        c.seal(&mut g)
    }
    let g = Arc::new(g);
    eprintln!("x5desk: GPU startup: device ready in {:.1}s", started.elapsed().as_secs_f32());
    let phase = Instant::now();
    stitch::cache(cache, &g.adapter);
    eprintln!("x5desk: GPU startup: shader/model cache configured in {:.1}s", phase.elapsed().as_secs_f32());
    let phase = Instant::now();
    let at = || stitch::attach(&g.instance, &g.adapter, &g.device, &g.queue).map(drop);
    let a = match (attach, &p) {
        (false, _) => Err(NOATTACH.into()),
        (true, Policy::Panic(_)) => at(),
        (true, Policy::Log(_)) => catch_unwind(AssertUnwindSafe(at))
            .map_err(|_| "burn's attach panicked".to_string())
            .and_then(|r| r),
    };
    eprintln!("x5desk: GPU startup: compute engine attach finished in {:.1}s", phase.elapsed().as_secs_f32());
    match p {
        Policy::Panic(f) => crate::errors(&g.device, f.map(|f| (f, g.adapter.get_info()))),
        Policy::Log(w) => logged(&g.device, w),
    }
    ::export::locks(&crate::GATE, &crate::BURN);
    Ok((g, a))
}

/// The threads that own GPU state (wgpu or Vulkan objects, a `video::Gpu`, burn's models and tensors), by name, from
/// their spawn until all they hold is dropped. The window's `main` returns once none is left ([`settle`]): libc's
/// exit handlers unload the Vulkan loader, its layers and the driver then, and a thread still in them crashes (the
/// RAFT worker destroying its pipelines through a debug build's validation layer, torn down meanwhile: SIGSEGV).
static LIVE: (Mutex<Vec<&'static str>>, Condvar) = (Mutex::new(Vec::new()), Condvar::new());

/// A thread named `name` that owns GPU state, counted in [`LIVE`] until `f` and everything it holds are dropped (a
/// panic's unwinding too).
pub fn spawn(
    name: &'static str,
    f: impl FnOnce() + Send + 'static,
) -> std::io::Result<JoinHandle<()>> {
    struct Out(&'static str);
    impl Drop for Out {
        fn drop(&mut self) {
            let mut l = LIVE.0.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(i) = l.iter().position(|&n| n == self.0) {
                l.swap_remove(i);
            }
            LIVE.1.notify_all();
        }
    }
    LIVE.0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(name);
    let o = Out(name);
    thread::Builder::new().name(name.into()).spawn(move || {
        let _o = o;
        f()
    })
}

/// The names of the threads [`spawn`] counts that still hold GPU state.
pub fn live() -> Vec<&'static str> {
    LIVE.0
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// Waits until no thread of [`spawn`]'s holds GPU state, then for burn's work on its device threads (`stitch::sync`):
/// nothing goes into the driver once `main` returns. Unbounded: a thread stuck in the driver (a hung device) holds it
/// up, and the window's exit watch bounds the exit (`crate::watch`).
pub fn settle() {
    let l = LIVE.0.lock().unwrap_or_else(PoisonError::into_inner);
    drop(LIVE.1.wait_while(l, |l| !l.is_empty()));
    stitch::sync();
}

/// A headless device's policy: each uncaptured error logged and counted, out-of-memory and internal ones make the
/// GPU suspect; never a panic, never a probe on the failing call's thread. And the `log` logger.
fn logged(dev: &wgpu::Device, w: Arc<Watch>) {
    let v = w.clone();
    dev.on_uncaptured_error(Arc::new(move |e| {
        v.errors.fetch_add(1, Relaxed);
        if matches!(
            e,
            wgpu::Error::OutOfMemory { .. } | wgpu::Error::Internal { .. }
        ) {
            v.suspect.store(true, Relaxed);
        }
        v.line(format!("uncaptured wgpu error: {e}"))
    }));
    if WATCH.set(w).is_ok() && log::set_logger(&LOGGER).is_ok() {
        log::set_max_level(log::LevelFilter::Warn)
    }
}

/// The window's logger: wgpu's errors on stderr, so the log says which D3D12 call failed and how before a device is
/// lost (wgpu reports the loss itself only as "Device is lost").
pub fn log_errors() {
    WINDOW.store(true, Relaxed);
    if log::set_logger(&LOGGER).is_ok() {
        log::set_max_level(log::LevelFilter::Warn)
    }
}

/// [`log_errors`] ran, and the errors it may still write (a lost device repeats them every frame).
static WINDOW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static WINDOW_LINES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(40);

/// The headless logger's watch.
static WATCH: OnceLock<Arc<Watch>> = OnceLock::new();
static LOGGER: Logger = Logger {
    rate: Mutex::new(None),
};

/// Warn and up into the watch's sink, [`LINES`] a minute at most (the lines past them counted in the next minute's
/// first); cubecl's "the wgpu device was lost" makes the GPU suspect.
struct Logger {
    /// this minute's start, its lines, the lines dropped
    rate: Mutex<Option<(Instant, u32, u32)>>,
}

impl log::Log for Logger {
    fn enabled(&self, m: &log::Metadata) -> bool {
        m.level() <= log::Level::Warn
    }

    fn log(&self, r: &log::Record) {
        if r.level() == log::Level::Error
            && WINDOW.load(Relaxed)
            && WINDOW_LINES.fetch_update(Relaxed, Relaxed, |n| n.checked_sub(1)).is_ok()
        {
            eprintln!("x5desk: {}: {}", r.target(), r.args());
        }
        let Some(w) = WATCH.get().filter(|_| self.enabled(r.metadata())) else {
            return;
        };
        let m = r.args().to_string();
        if m.contains("device was lost") {
            w.suspect.store(true, Relaxed);
        }
        let dropped = {
            let mut g = self.rate.lock().unwrap_or_else(PoisonError::into_inner);
            let now = Instant::now();
            let (t, n, d) = g.get_or_insert((now, 0, 0));
            if now.duration_since(*t) >= Duration::from_secs(60) {
                (*t, *n) = (now, 0);
            }
            if *n >= LINES {
                *d += 1;
                return;
            }
            *n += 1;
            std::mem::take(d)
        };
        let more = match dropped {
            0 => String::new(),
            d => format!(" ({d} lines dropped before)"),
        };
        w.line(format!("{} {}: {m}{more}", r.level(), r.target()))
    }

    fn flush(&self) {}
}

/// The GPU's video engine (Vulkan Video: VCN, NVDEC / NVENC) takes the jobs of all its devices in turn: a test that
/// streams through it in real time needs it to itself ([`Engine::alone`]); the tests that decode or encode footage as
/// fast as it goes keep it busy ([`Engine::busy`], any number at once). Behind theirs, a live-preview picture's decode
/// waited 200 ms and more at the suite's start (2026-12-01).
#[cfg(test)]
pub struct Engine(bool);

/// tests keeping the engine busy, one having it alone
#[cfg(test)]
static ENGINE: (Mutex<(u32, bool)>, std::sync::Condvar) =
    (Mutex::new((0, false)), std::sync::Condvar::new());

#[cfg(test)]
impl Engine {
    /// Once none has it alone.
    pub fn busy() -> Engine {
        Engine::take(false)
    }

    /// Once none keeps it busy, and none until this ends: it may wait for the suite's last footage test, which never
    /// waits for it longer than it runs.
    pub fn alone() -> Engine {
        Engine::take(true)
    }

    fn take(alone: bool) -> Engine {
        let (m, cv) = &ENGINE;
        let s = m.lock().unwrap_or_else(PoisonError::into_inner);
        let mut s = cv
            .wait_while(s, |s| s.1 || alone && s.0 > 0)
            .unwrap_or_else(PoisonError::into_inner);
        match alone {
            true => s.1 = true,
            false => s.0 += 1,
        }
        Engine(alone)
    }
}

#[cfg(test)]
impl Drop for Engine {
    fn drop(&mut self) {
        let (m, cv) = &ENGINE;
        let mut s = m.lock().unwrap_or_else(PoisonError::into_inner);
        match self.0 {
            true => s.1 = false,
            false => s.0 -= 1,
        }
        cv.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::{Ask, Lost, ask};
    use child::Only;

    fn info(name: &str, vendor: u32, device: u32, t: wgpu::DeviceType) -> wgpu::AdapterInfo {
        wgpu::AdapterInfo {
            name: name.into(),
            vendor,
            device,
            driver: "drv".into(),
            driver_info: "1.0".into(),
            ..wgpu::AdapterInfo::new(t, wgpu::Backend::Vulkan)
        }
    }

    /// The marker as written and read back; a file without a name is none, the vendor and device in hex; the same
    /// adapter by name, vendor and device, whatever its driver.
    #[test]
    fn marker() {
        let d = std::env::var_os("X5_FIXTURES")
            .map_or_else(std::env::temp_dir, std::path::PathBuf::from)
            .join(format!("x5desk-marker-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let f = Lost::file(&d.join("settings"));
        assert_eq!(f, d.join("gpu-lost"));
        let i = info(
            "NVIDIA GeForce RTX 4090",
            0x10de,
            0x2684,
            wgpu::DeviceType::DiscreteGpu,
        );
        let l = Lost::of(
            &i,
            "device-lost callback, Unknown: VK_ERROR_DEVICE_LOST\nmore",
        );
        assert_eq!(
            (l.driver.as_str(), l.why.as_str()),
            (
                "drv 1.0",
                "device-lost callback, Unknown: VK_ERROR_DEVICE_LOST more"
            )
        );
        l.write(&f).unwrap();
        let s = std::fs::read_to_string(&f).unwrap();
        assert!(
            s.starts_with(
                "name=NVIDIA GeForce RTX 4090\nvendor=10de\ndevice=2684\ndriver=drv 1.0\nat="
            ),
            "{s}"
        );
        assert_eq!(Lost::read(&f), Some(l.clone()));
        assert!(l.is(&info(
            "NVIDIA GeForce RTX 4090",
            0x10de,
            0x2684,
            wgpu::DeviceType::Cpu
        )));
        assert!(l.is(&wgpu::AdapterInfo {
            driver: "new".into(),
            ..i.clone()
        }));
        assert!(!l.is(&wgpu::AdapterInfo {
            device: 0x2685,
            ..i.clone()
        }));
        assert!(!l.is(&wgpu::AdapterInfo {
            name: "NVIDIA GeForce RTX 4080".into(),
            ..i
        }));
        std::fs::write(&f, "vendor=10de\n").unwrap();
        assert_eq!(Lost::read(&f), None);
        assert_eq!(Lost::read(&d.join("missing")), None);
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// What a start asks: the lost adapter is what it would take (Automatic's, or the Settings pick when it is here;
    /// Automatic's when the pick is not) and another is here: the alert, on another one; the only one: no alert, on
    /// it; the pick naming the lost one while it is missing: the alert saying so; anything else: nothing.
    #[test]
    fn ask_start() {
        let nv = info(
            "NVIDIA GeForce RTX 4090",
            0x10de,
            0x2684,
            wgpu::DeviceType::DiscreteGpu,
        );
        let amd = info(
            "AMD Radeon 8060S Graphics (RADV GFX1151)",
            0x1002,
            0x1586,
            wgpu::DeviceType::IntegratedGpu,
        );
        let lost = |i: &wgpu::AdapterInfo| Lost::of(i, "test");
        let (both, radeon) = (
            [(nv.clone(), true), (amd.clone(), false)],
            [(amd.clone(), true)],
        );
        let (n4090, nradeon) = (Some(nv.name.as_str()), Some(amd.name.as_str()));
        for (l, pick, list, a) in [
            (&nv, None, &both[..], Ask::Other { here: true }),
            (&amd, None, &both[..], Ask::No),
            (&amd, nradeon, &both[..], Ask::Other { here: true }),
            (&nv, nradeon, &both[..], Ask::No),
            (&nv, n4090, &both[..], Ask::Other { here: true }),
            (&nv, Some("Old GPU"), &both[..], Ask::Other { here: true }),
            (&amd, None, &radeon[..], Ask::Only),
            (&amd, nradeon, &radeon[..], Ask::Only),
            (&nv, None, &radeon[..], Ask::No),
            (&nv, n4090, &radeon[..], Ask::Other { here: false }),
            (&nv, nradeon, &radeon[..], Ask::No),
        ] {
            assert_eq!(
                ask(&lost(l), pick, list),
                a,
                "{} lost, {pick:?} picked, {} listed",
                l.name,
                list.len()
            );
        }
        // another adapter with the same name is another one
        let nv2 = wgpu::AdapterInfo {
            device: 0x2685,
            ..nv.clone()
        };
        assert_eq!(ask(&lost(&nv2), None, &both), Ask::No);
    }

    /// The exit's order: their senders gone, `settle` returns once the GPU workers dropped all they held (the RAFT
    /// worker's stitcher's pipelines: a debug build's exit crashed in their drop after `main` returned, 2026-12). In a
    /// child process of this binary: `settle` waits for every GPU thread of the process, the suite's others too.
    #[test]
    fn exit_order() {
        use std::sync::Arc;
        if std::env::var_os("X5_EXIT_ORDER").is_none() {
            let o = std::process::Command::new(std::env::current_exe().unwrap())
                .stdio_only()
                .args(["gpu::tests::exit_order", "--exact", "--nocapture"])
                .env("X5_EXIT_ORDER", "1")
                .output()
                .unwrap();
            let (out, err) = (
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr),
            );
            assert!(o.status.success() && out.contains("1 passed"), "{out}{err}");
            return;
        }
        let g = Arc::new(video::Gpu::new().expect("GPU"));
        let cx = stitch::Ctx::new(&g.device, &g.queue);
        // the worker's clones are the last: its end drops the pipelines
        drop((crate::player::still(&g, &cx), cx));
        super::settle();
        assert_eq!(
            Arc::strong_count(&g),
            1,
            "the RAFT worker still holds the device"
        );
    }
}
