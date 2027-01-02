//! The Syphon servers end to end (macOS), from another process as OBS's "Syphon Client" source sees them. This
//! process's main thread pumps its run loop, through which the framework's directory (`syphon::Dir`) hears servers,
//! and models of OBS 33's source (`Obs`) follow what the directory posts:
//! - `pattern`: this binary again as a publisher (`X5_SYPHON_PUB`), each frame read back exact, in lockstep: straight
//!   alpha, the right way up, BGRA, the frame just published (its number in its pixels).
//! - `quit`: the app (cargo's X5Desk, or `X5_SYPHON_APP`: a binary or an .app) under the test hook on a synthetic X5
//!   recording, paused: `view <sfx>` and `360 <sfx>` of app "x5desk" heard through the app's main run loop, the same
//!   servers past the marks (7 s, 7 s after that) while watched; its quit (the screenshot hook's) clears the surfaces
//!   the models keep, then retires the servers.
//! - `kill`: SIGKILLed, nothing retired: the models keep drawing its last frame. Relaunched at once: they heed none of
//!   the new servers' announces while they hold the dead ones, which the directory retires at the end of a ping round
//!   begun after the death (6 s); then they take the servers made again at a mark, whose frames equal the app's grabs.
//!   Twice: soon after the dead one's launch (the second mark) and later (the first); then quit as above.
//!
//! Home, config, cache and temp dirs point into a temp dir, `CFFIXED_USER_HOME` too; the hook connects no camera.
//! Fails, naming the script that builds it, without Syphon.framework. Not libtest (`harness = false`): its threads
//! leave the main run loop unpumped. It reads libtest's arguments as one test named `syphon` would ([`wanted`]), so
//! `cargo test -p app <filter>`, `--skip syphon` and `--list` don't run it.

fn main() {
    if !wanted(std::env::args().skip(1).collect()) {
        return;
    }
    #[cfg(not(target_os = "macos"))]
    println!("Syphon: macOS only");
    #[cfg(target_os = "macos")]
    mac::main()
}

/// Whether libtest's arguments `a` run a test named `syphon`: not with a filter it doesn't hold (`--exact`: isn't),
/// one it holds after `--skip`, or `--ignored`; `--list` answered as libtest does (none with `--ignored`), not run.
fn wanted(a: Vec<String>) -> bool {
    let exact = a.iter().any(|x| x == "--exact");
    let hit = |f: &str| {
        if exact {
            f == "syphon"
        } else {
            "syphon".contains(f)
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
            println!("syphon: test");
        }
        return false;
    }
    run
}

#[cfg(target_os = "macos")]
mod mac {
    use child::Only;
    use live::syphon::{self, Client, Desc, Dir, Heard, Image, Server};
    use std::{
        io::{BufRead, BufReader, Lines, Write},
        os::unix::ffi::OsStrExt,
        path::{Path, PathBuf},
        process::{Child, ChildStdin, ChildStdout, Command, Stdio},
        sync::LazyLock,
        time::Instant,
    };
    use video::Gpu;

    /// The pattern's size.
    const W: u32 = 960;
    const H: u32 = 540;
    /// The app's sources: name, size.
    const SRC: [(&str, u32, u32); 2] = [("view", 1920, 1080), ("360", 3840, 1920)];
    /// What Syphon lists the app as (the bundle's name and the binary's).
    const APP: [&str; 2] = ["X5Desk", "x5desk"];
    /// 'BGRA'
    const BGRA: u32 = 0x42475241;

    /// When the test began.
    static T0: LazyLock<Instant> = LazyLock::new(Instant::now);

    /// Seconds since the test began.
    fn now() -> f64 {
        T0.elapsed().as_secs_f64()
    }

    pub fn main() {
        if let Ok(name) = std::env::var("X5_SYPHON_PUB") {
            return publish(&name);
        }
        LazyLock::force(&T0);
        // the directory comes with the framework's load, on this thread: the one whose run loop it hears servers on
        let lib = syphon::lib().unwrap_or_else(|e| panic!("{e}"));
        println!("Syphon.framework: {}", lib.path.display());
        let ml = lib.path.join("Resources/default.metallib");
        assert!(
            ml.is_file(),
            "{}: missing ({} builds it)",
            ml.display(),
            syphon::SCRIPT
        );
        let t = Tmp::new();
        let mut e = E2e {
            g: Gpu::new().expect("GPU"),
            dir: Dir::new().unwrap(),
            obs: vec![],
            heard: vec![],
        };
        e.pattern(&t);
        e.quit(&t);
        e.kill(&t);
        println!("Syphon e2e: passed");
    }

    /// RGBA (straight alpha) of pixel (x, y) in frame `n`: red rows at the top and blue ones at the bottom (the right
    /// way up); between them a third transparent with its colour kept, a third at half alpha, a third opaque, red
    /// ramping across, green down, blue the frame's number.
    fn px(n: u32, x: u32, y: u32) -> [u8; 4] {
        match () {
            _ if y < 4 => [255, 0, 0, 255],
            _ if y >= H - 4 => [0, 0, 255, 255],
            _ => {
                let a = [0, 128, 255][(x * 3 / W) as usize];
                [
                    (x * 255 / (W - 1)) as u8,
                    (y * 255 / (H - 1)) as u8,
                    n as u8,
                    a,
                ]
            }
        }
    }

    /// Frame `n`, RGBA rows.
    fn frame(n: u32) -> Vec<u8> {
        (0..H)
            .flat_map(|y| (0..W).flat_map(move |x| px(n, x, y)))
            .collect()
    }

    /// The publisher (`X5_SYPHON_PUB=<name>`): a server of that name; for each frame number on stdin that frame
    /// uploaded and published, then the number on stdout; anything else retires it.
    fn publish(name: &str) {
        let g = Gpu::new().expect("GPU");
        let mut s = Server::new(&g, name).unwrap();
        let t = g.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Syphon e2e"),
            size: wgpu::Extent3d {
                width: W,
                height: H,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let layout = wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(W * 4),
            rows_per_image: None,
        };
        for l in std::io::stdin().lines() {
            let Ok(n) = l.unwrap().parse() else {
                break;
            };
            g.queue
                .write_texture(t.as_image_copy(), &frame(n), layout, t.size());
            // the upload goes with the next submit: before the publish's command buffer
            g.queue.submit([]);
            s.publish(&g, &t).unwrap();
            println!("{n}");
        }
        s.retire(&g);
    }

    /// The test's temp dir, removed when it drops, with the lock files of its servers' names.
    struct Tmp {
        d: PathBuf,
        /// what its servers' names end in
        sfx: String,
        /// the synthetic recording the app shows
        rec: PathBuf,
    }

    impl Tmp {
        fn new() -> Tmp {
            let id = std::process::id();
            let d = std::env::temp_dir().join(format!("x5syphon-{id}"));
            let _ = std::fs::remove_dir_all(&d);
            for s in ["home", "config", "cache", "data", "tmp"] {
                std::fs::create_dir_all(d.join(s)).unwrap();
            }
            let rec = d.join("synth.insv");
            export::synth::insv(&rec, 300, 256).unwrap();
            Tmp {
                d,
                sfx: format!("e2e{id}"),
                rec,
            }
        }

        /// The app under the hook's `tokens` (also `syname` and the recording), its stdout and stderr in
        /// `<run>.log`; with `quit` the screenshot hook ends it once that many seconds passed and its player is idle.
        fn app(&self, run: &str, tokens: &str, quit: Option<f64>) -> Kid {
            // a relative one from the workspace's root (cargo runs the test in crates/app)
            let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
            let bin = match std::env::var_os("X5_SYPHON_APP").map(|p| root.join(p)) {
                Some(p) if p.extension().is_some_and(|e| e == "app") => {
                    p.join("Contents/MacOS/x5desk")
                }
                Some(p) => p,
                None => env!("CARGO_BIN_EXE_x5desk").into(),
            };
            let log = self.d.join(format!("{run}.log"));
            let f = std::fs::File::create(&log).unwrap();
            let mut c = Command::new(&bin);
            c.stdio_only()
                .arg(&self.rec)
                .env("X5DESK_TEST", format!("{tokens},syname={}{run}", self.sfx))
                .env("HOME", self.d.join("home"))
                .env("CFFIXED_USER_HOME", self.d.join("home"))
                .env("XDG_CONFIG_HOME", self.d.join("config"))
                .env("XDG_CACHE_HOME", self.d.join("cache"))
                .env("XDG_DATA_HOME", self.d.join("data"))
                .env("TMPDIR", self.d.join("tmp"))
                .env_remove("X5DESK_SHOT")
                .env_remove("X5DESK_SHOT_AFTER")
                // a hook window hosts agents only at an endpoint this names: none here
                .env_remove("X5DESK_MCP_ENDPOINT")
                .stdin(Stdio::null())
                .stdout(f.try_clone().unwrap())
                .stderr(f);
            if let Some(s) = quit {
                c.env("X5DESK_SHOT", self.d.join(format!("{run}.png")))
                    .env("X5DESK_SHOT_AFTER", s.to_string());
            }
            let c = c
                .spawn()
                .unwrap_or_else(|e| panic!("{}: {e}", bin.display()));
            println!(
                "{run}: {} (pid {}) at {:.1} s",
                bin.display(),
                c.id(),
                now()
            );
            Kid { c, log }
        }

        /// A server's name in run `run`.
        fn name(&self, src: &str, run: &str) -> String {
            format!("{src} {}{run}", self.sfx)
        }

        /// The lock file of the names of run `run`: in `x5desk` of the user's own temp dir (live.rs `sydir`), which
        /// the app removes as it gives the lock back (a suffixed name's), not when killed.
        fn lock(&self, run: &str) -> PathBuf {
            let mut b = [0u8; 1024];
            let n = unsafe {
                libc::confstr(
                    libc::_CS_DARWIN_USER_TEMP_DIR,
                    b.as_mut_ptr().cast(),
                    b.len(),
                )
            };
            assert!(n > 0 && n <= b.len(), "no temp dir of this user's");
            let d = Path::new(std::ffi::OsStr::from_bytes(&b[..n - 1]));
            d.join(format!("x5desk/syphon-{}{run}.lock", self.sfx))
        }
    }

    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.d);
            for run in ["quit", "kill"] {
                let _ = std::fs::remove_file(self.lock(run));
            }
        }
    }

    /// A child, killed and reaped when it drops (also when a check fails); the app's output in `log`.
    struct Kid {
        c: Child,
        log: PathBuf,
    }

    impl Kid {
        /// The app's output's last lines.
        fn tail(&self) -> String {
            let s = std::fs::read_to_string(&self.log).unwrap_or_default();
            let v: Vec<&str> = s.lines().collect();
            v[v.len().saturating_sub(25)..].join("\n")
        }
    }

    impl Drop for Kid {
        fn drop(&mut self) {
            let _ = self.c.kill();
            let _ = self.c.wait();
        }
    }

    /// OBS 33's Syphon Client source (plugins/mac-syphon/syphon.m) as far as finding its server goes. Made, or
    /// `create`d again, it takes the server of its UUID, else the first of its app and name (keeping its UUID, as
    /// OBS does). It takes an announce only while inactive, of its UUID or its app and name, and becomes inactive
    /// at a retire of its UUID, keeping the client and the surface it drew.
    struct Obs {
        name: String,
        app: String,
        uuid: String,
        active: bool,
        c: Option<Client>,
        /// new-frame calls read
        seen: usize,
        /// the surface last read, which it keeps drawing
        kept: Option<Image>,
    }

    impl Obs {
        /// A source the user picked server `d` for (properties carry its UUID).
        fn picked(g: &Gpu, dir: &Dir, d: &Desc) -> Obs {
            let (name, app) = syphon::names(d).unwrap();
            let mut o = Obs {
                name,
                app,
                uuid: d.uuid(),
                active: false,
                c: None,
                seen: 0,
                kept: None,
            };
            o.create(g, dir);
            o
        }

        fn create(&mut self, g: &Gpu, dir: &Dir) {
            self.c = None;
            let v = dir.matching(&self.name, &self.app);
            let Some(d) = v.iter().find(|d| d.uuid() == self.uuid).or(v.first()) else {
                return;
            };
            (self.c, self.seen) = (Client::new(g, d).ok(), 0);
            self.active = true;
        }

        fn heard(&mut self, g: &Gpu, dir: &Dir, h: &Heard) {
            match h {
                Heard::Announce(d) if !self.active => {
                    let (n, a) = syphon::names(d).unwrap_or_default();
                    if d.uuid() == self.uuid || (a == self.app && n == self.name) {
                        self.uuid = d.uuid();
                        self.create(g, dir);
                    }
                }
                Heard::Retire(d) if d.uuid() == self.uuid => self.active = false,
                _ => {}
            }
        }

        /// The surface's bytes (BGRA) once a frame came since the last read.
        fn read(&mut self, g: &Gpu) -> Option<Vec<u8>> {
            let c = self.c.as_ref()?;
            let n = c.frames();
            if n == self.seen {
                return None;
            }
            let img = c.image()?;
            let (b, fmt) = syphon::read(g, &img).unwrap();
            assert_eq!(
                fmt, BGRA,
                "{}: the surface's pixel format {fmt:#010x}",
                self.name
            );
            (self.seen, self.kept) = (n, Some(img));
            Some(b)
        }

        /// The non-zero bytes of the surface it keeps.
        fn kept(&self, g: &Gpu) -> usize {
            let k = self.kept.as_ref().expect("no surface kept");
            let (b, _) = syphon::read(g, k).unwrap();
            b.iter().filter(|&&x| x != 0).count()
        }
    }

    /// This process's side: the GPU it reads surfaces on, the directory, the models of OBS sources.
    struct E2e {
        g: Gpu,
        dir: Dir,
        obs: Vec<Obs>,
        /// what the directory posted: when ([`now`]), the server's name, its UUID, retired
        heard: Vec<(f64, String, String, bool)>,
    }

    impl E2e {
        /// Pumps the main run loop until `f` holds, handing the models what the directory posts; false after `secs`.
        fn until(&mut self, secs: f64, mut f: impl FnMut(&mut E2e) -> bool) -> bool {
            let t = Instant::now();
            loop {
                for h in self.dir.heard() {
                    let (d, r) = match &h {
                        Heard::Announce(d) => (d, false),
                        Heard::Retire(d) => (d, true),
                    };
                    let (n, _) = syphon::names(d).unwrap_or_default();
                    self.heard.push((now(), n, d.uuid(), r));
                    for o in &mut self.obs {
                        o.heard(&self.g, &self.dir, &h);
                    }
                }
                if f(self) {
                    return true;
                }
                if t.elapsed().as_secs_f64() > secs {
                    return false;
                }
                syphon::pump(0.01);
            }
        }

        /// What the directory posted of servers named `name` since `t` ([`now`]): when, UUID, retired.
        fn of(&self, name: &str, t: f64) -> Vec<(f64, String, bool)> {
            let v = self.heard.iter().filter(|h| h.1 == name && h.0 >= t);
            v.map(|h| (h.0, h.2.clone(), h.3)).collect()
        }

        /// The servers the directory knows: names and apps.
        fn known(&self) -> Vec<(String, String)> {
            let v = self.dir.servers();
            v.iter().filter_map(|d| syphon::names(d)).collect()
        }

        /// The server named `name`, as the directory heard of it within `secs`; fails when `k` ends first.
        fn find(&mut self, name: &str, secs: f64, k: &mut Kid) -> Desc {
            let mut d = None;
            let mut gone = None;
            self.until(secs, |e| {
                d = e.dir.matching(name, "").into_iter().next();
                gone = k.c.try_wait().unwrap();
                d.is_some() || gone.is_some()
            });
            match d {
                Some(d) => d,
                None => panic!(
                    "no server {name:?} within {secs} s (exit: {gone:?}); the directory knows {:?}\n{}",
                    self.known(),
                    k.tail()
                ),
            }
        }

        /// Waits until `k` ends (`secs`), pumping; its exit status.
        fn exit(&mut self, k: &mut Kid, secs: f64) -> std::process::ExitStatus {
            let mut s = None;
            self.until(secs, |_| {
                s = k.c.try_wait().unwrap();
                s.is_some()
            });
            s.unwrap_or_else(|| panic!("still running after {secs} s\n{}", k.tail()))
        }

        /// Frames in a second process, in lockstep with this binary as the publisher: each exact and the one just
        /// published; its retire clears the surface a client keeps.
        fn pattern(&mut self, t: &Tmp) {
            let name = t.name("pattern", "");
            let mut c = Command::new(std::env::current_exe().unwrap());
            c.stdio_only()
                .env("X5_SYPHON_PUB", &name)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped());
            let mut k = Kid {
                c: c.spawn().unwrap(),
                log: PathBuf::new(),
            };
            let mut tx: ChildStdin = k.c.stdin.take().unwrap();
            let mut rx: Lines<BufReader<ChildStdout>> =
                BufReader::new(k.c.stdout.take().unwrap()).lines();
            let d = self.find(&name, 20.0, &mut k);
            let o = Obs::picked(&self.g, &self.dir, &d);
            assert!(o.c.is_some(), "{name}: no client");
            self.obs = vec![o];
            for n in 0..20 {
                writeln!(tx, "{n}").unwrap();
                // published (committed); the client hears of it once the GPU ran it
                assert_eq!(rx.next().unwrap().unwrap(), n.to_string());
                let mut b = None;
                assert!(
                    self.until(5.0, |e| {
                        b = e.obs[0].read(&e.g);
                        b.is_some()
                    }),
                    "{name}: frame {n} not heard of"
                );
                if let Some(e) = diff(&b.unwrap(), &bgra(&frame(n)), W) {
                    panic!("{name}: frame {n}: {e}");
                }
                assert_eq!(self.obs[0].seen, n as usize + 1, "{name}: new-frame calls");
            }
            writeln!(tx).unwrap();
            let id = d.uuid();
            let t1 = now();
            assert!(
                self.until(5.0, |e| e.of(&name, t1).iter().any(|h| h.1 == id && h.2)),
                "{name}: no retire heard"
            );
            let s = self.exit(&mut k, 10.0);
            assert!(s.success(), "{name}: the publisher: {s}");
            let z = self.obs[0].kept(&self.g);
            assert_eq!(
                z, 0,
                "{name}: retired, the kept surface holds {z} non-zero bytes"
            );
            assert!(!self.obs[0].active);
            println!(
                "pattern: 20 frames exact (BGRA, straight alpha, the right way up), cleared before the retire"
            );
            self.obs.clear();
        }

        /// Models of OBS sources picked for the app's servers of run `run` once it shows them, each with a frame read.
        fn watch(&mut self, t: &Tmp, run: &str, k: &mut Kid) -> [Desc; 2] {
            let ds = SRC.map(|(s, ..)| self.find(&t.name(s, run), 120.0, k));
            for d in &ds {
                let (n, a) = syphon::names(d).unwrap();
                assert!(APP.contains(&a.as_str()), "{n}: the app's name: {a}");
            }
            self.obs = ds
                .iter()
                .map(|d| Obs::picked(&self.g, &self.dir, d))
                .collect();
            self.frames(run, k);
            ds
        }

        /// A frame of each model, of its source's size.
        fn frames(&mut self, run: &str, k: &Kid) {
            for (i, (s, w, h)) in SRC.into_iter().enumerate() {
                let mut b = None;
                let ok = self.until(10.0, |e| {
                    b = e.obs[i].read(&e.g);
                    b.is_some()
                });
                assert!(ok, "{run}: {s}: no frame\n{}", k.tail());
                assert_eq!(b.unwrap().len(), (w * h * 4) as usize, "{run}: {s}'s size");
            }
        }

        /// Waits for the app's grabs `<grab>-<src>.png` (a paused frame's are taken once its RAFT stitch is done), then
        /// for frames of each model, which must equal them.
        fn grabs(&mut self, t: &Tmp, run: &str, grab: &str, k: &mut Kid) {
            let mut want: [Option<(u32, u32, Vec<u8>)>; 2] = [None, None];
            let fill = |want: &mut [Option<_>; 2]| {
                for (w, (s, ..)) in want.iter_mut().zip(SRC) {
                    if w.is_none() {
                        *w = png(&t.d.join(format!("{grab}-{s}.png")));
                    }
                }
                want.iter().all(Option::is_some)
            };
            self.until(180.0, |_| {
                fill(&mut want) || k.c.try_wait().unwrap().is_some()
            });
            assert!(fill(&mut want), "{run}: no grabs\n{}", k.tail());
            println!("{run}: grabs at {:.1} s", now());
            for (i, ((s, w, h), want)) in SRC.into_iter().zip(want).enumerate() {
                let (gw, gh, px) = want.unwrap();
                assert_eq!((gw, gh), (w, h), "{run}: {s}'s grab");
                let px = bgra(&px);
                // the frames read now came after the grab, of the same paused picture
                for _ in 0..2 {
                    let mut b = None;
                    let ok = self.until(10.0, |e| {
                        b = e.obs[i].read(&e.g);
                        b.is_some()
                    });
                    assert!(ok, "{run}: {s}: no frame\n{}", k.tail());
                    if let Some(e) = diff(&b.unwrap(), &px, w) {
                        panic!("{run}: {s} against the grab: {e}");
                    }
                }
            }
            println!("{run}: view and 360 equal to the grabs");
        }

        /// Ended by the hook: retired after a cleared frame; while watched no server was made again at the marks.
        fn quit(&mut self, t: &Tmp) {
            let run = "quit";
            let t1 = now();
            // past both marks (the shot also waits for the paused frame's RAFT stitch)
            let mut k = t.app(run, "live,syphon,seek=60", Some(16.0));
            let ds = self.watch(t, run, &mut k);
            let s = self.exit(&mut k, 120.0);
            assert!(s.success(), "{run}: {s}\n{}", k.tail());
            let ids = ds.clone().map(|d| d.uuid());
            let names = SRC.map(|(s, ..)| t.name(s, run));
            let ok = self.until(5.0, |e| {
                (0..2).all(|i| e.of(&names[i], t1).iter().any(|h| h.2))
            });
            assert!(ok, "{run}: no retires heard: {:?}", self.heard);
            for i in 0..2 {
                // one announce and its retire: watched, no server was made again
                let v = self.of(&names[i], t1);
                let want = vec![(ids[i].clone(), false), (ids[i].clone(), true)];
                let got: Vec<_> = v.iter().map(|h| (h.1.clone(), h.2)).collect();
                assert_eq!(got, want, "{}: what the directory posted", names[i]);
                let o = &self.obs[i];
                assert!(!o.active, "{}: active after the retire", names[i]);
                let z = o.kept(&self.g);
                assert_eq!(
                    z, 0,
                    "{}: retired, the kept surface holds {z} non-zero bytes",
                    names[i]
                );
            }
            let l = t.lock(run);
            assert!(!l.exists(), "{run}: the quit left {}", l.display());
            println!(
                "{run}: one server each throughout; the quit cleared both surfaces before the retires, the lock's \
                 file removed"
            );
            self.obs.clear();
        }

        /// Killed, then relaunched at once, twice: the models keep drawing the dead servers' last frames, then take
        /// new ones. The first time soon after the dead one's launch: its framework load's ping round, still running,
        /// swallows the new one's, so the dead servers go at the end of the round the 7 s mark's request begins, and
        /// the models take those made again at the second mark. The second time at the first mark.
        fn kill(&mut self, t: &Tmp) {
            let run = "kill";
            let mut a = t.app(run, "live,syphon,seek=60", None);
            self.watch(t, run, &mut a);
            self.killed(t, run, a);
            let again = t.d.join("again");
            let tokens = format!("live,syphon,seek=60,grab={}", again.display());
            let (mut b, s) = self.relaunch(t, run, &tokens, None);
            assert!(
                s < 20.0,
                "{run}: the models took the new servers {s:.1} s after the relaunch"
            );
            self.grabs(t, run, "again", &mut b);
            self.killed(t, run, b);
            // past the 7 s mark
            let (mut c, s) = self.relaunch(t, run, "live,syphon,seek=60", Some(12.0));
            assert!(
                s < 12.0,
                "{run}: the models took the new servers {s:.1} s after the relaunch"
            );
            let s = self.exit(&mut c, 120.0);
            assert!(s.success(), "{run}: {s}\n{}", c.tail());
            self.until(5.0, |e| e.obs.iter().all(|o| !o.active));
            for o in &self.obs {
                assert!(!o.active, "{}: active after the quit", o.name);
                let z = o.kept(&self.g);
                assert_eq!(
                    z, 0,
                    "{}: quit, the kept surface holds {z} non-zero bytes",
                    o.name
                );
            }
            let l = t.lock(run);
            assert!(!l.exists(), "{run}: the quit left {}", l.display());
            println!(
                "{run}: the quit cleared both surfaces before the retires, the lock's file removed"
            );
            self.obs.clear();
        }

        /// `k` SIGKILLed: nothing retired, the models still on its servers, drawing their last frames.
        fn killed(&mut self, t: &Tmp, run: &str, mut k: Kid) {
            k.c.kill().unwrap();
            k.c.wait().unwrap();
            let t1 = now();
            self.until(1.0, |_| false);
            for (o, (s, ..)) in self.obs.iter().zip(SRC) {
                let n = t.name(s, run);
                assert!(self.of(&n, t1).is_empty(), "{n}: {:?}", self.heard);
                assert!(o.active && o.kept(&self.g) > 0, "{n}: not frozen");
            }
        }

        /// The app relaunched at once (`tokens`, `quit`) after its servers died; how long the models took to take new
        /// ones (s).
        fn relaunch(&mut self, t: &Tmp, run: &str, tokens: &str, quit: Option<f64>) -> (Kid, f64) {
            let dead: Vec<String> = self.obs.iter().map(|o| o.uuid.clone()).collect();
            let t1 = now();
            let k = t.app(run, tokens, quit);
            let ok = self.until(30.0, |e| {
                e.obs.iter().all(|o| {
                    o.active && !dead.contains(&o.uuid) && o.c.as_ref().is_some_and(Client::valid)
                })
            });
            let at = now() - t1;
            // what the directory posted since the relaunch
            let mut log = vec![];
            for (s, ..) in SRC {
                let n = t.name(s, run);
                let v = self.of(&n, t1).into_iter().map(|(at, id, r)| {
                    let what = ["announce", "retire"][r as usize];
                    let d = if dead.contains(&id) { " (dead)" } else { "" };
                    format!("{:.1} s {what} {}{d}", at - t1, &id[17..25])
                });
                log.push(format!("  {n}: {}", v.collect::<Vec<_>>().join(", ")));
            }
            let log = log.join("\n");
            assert!(
                ok,
                "{run}: the models took no new servers within 30 s of the relaunch:\n{log}\n{}",
                k.tail()
            );
            println!("{run}: relaunched, the models took the new servers after {at:.1} s:\n{log}");
            self.frames(run, &k);
            (k, at)
        }
    }

    /// RGBA pixels as BGRA, as a Syphon surface holds them.
    fn bgra(rgba: &[u8]) -> Vec<u8> {
        let px = rgba.as_chunks::<4>().0;
        px.iter().flat_map(|&[r, g, b, a]| [b, g, r, a]).collect()
    }

    /// Where BGRA rows `got` differ from `want` (`w` wide): how many pixels, the first, the largest difference.
    fn diff(got: &[u8], want: &[u8], w: u32) -> Option<String> {
        if got == want {
            return None;
        }
        if got.len() != want.len() {
            return Some(format!("{} bytes, not {}", got.len(), want.len()));
        }
        let (mut n, mut first, mut max) = (0, None, 0);
        let px = |v| <[u8]>::as_chunks::<4>(v).0;
        for (i, (p, q)) in px(got).iter().zip(px(want)).enumerate() {
            if p != q {
                n += 1;
                first = first.or(Some((i as u32 % w, i as u32 / w, p.to_vec(), q.to_vec())));
                max = (0..4).map(|c| p[c].abs_diff(q[c])).fold(max, u8::max);
            }
        }
        Some(format!(
            "{n} pixels differ (largest by {max}), first (x, y, BGRA, wanted) {first:?}"
        ))
    }

    /// A PNG the hook wrote (`png.rs`: RGBA8, one IDAT of stored deflate blocks, filter 0 on each row): width,
    /// height, RGBA; None while it isn't whole.
    fn png(p: &Path) -> Option<(u32, u32, Vec<u8>)> {
        let f = std::fs::read(p).ok()?;
        let be = |i: usize| Some(u32::from_be_bytes(f.get(i..i + 4)?.try_into().ok()?));
        let (w, h) = (be(16)?, be(20)?);
        let (mut i, mut z) = (8, vec![]);
        while i < f.len() {
            let n = be(i)? as usize;
            if f.get(i + 4..i + 8)? == b"IDAT" {
                z.extend_from_slice(f.get(i + 8..i + 8 + n)?);
            }
            i += 12 + n;
        }
        let (mut raw, mut j) = (vec![], 2);
        loop {
            let hd = *z.get(j)?;
            assert_eq!(hd >> 1, 0, "{}: not a stored block", p.display());
            let n = u16::from_le_bytes(z.get(j + 1..j + 3)?.try_into().ok()?) as usize;
            raw.extend_from_slice(z.get(j + 5..j + 5 + n)?);
            j += 5 + n;
            if hd & 1 == 1 {
                break;
            }
        }
        let row = w as usize * 4 + 1;
        if raw.len() != row * h as usize {
            return None;
        }
        let px = raw
            .chunks_exact(row)
            .flat_map(|r| &r[1..])
            .copied()
            .collect();
        Some((w, h, px))
    }
}
