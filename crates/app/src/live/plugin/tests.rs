use super::*;
use child::Only;
use std::process::Command;

/// A directory of the test's in the temp dir: dropping it removes it with what it holds, also when the test fails.
struct Rm(PathBuf);

impl Rm {
    fn new(name: &str) -> Rm {
        let d = std::env::temp_dir().join(format!("x5desk-plugin-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        Rm(d)
    }
}

impl Drop for Rm {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A plugin bundle at `b` of version `v` (an XML Info.plist as the script writes it), its binary holding `v` too.
fn bundle(b: &Path, v: &str) {
    built(b, v, v);
}

/// A plugin bundle at `b`: CFBundleShortVersionString `short`, CFBundleVersion `build`; its binary holds the build.
fn built(b: &Path, short: &str, build: &str) {
    std::fs::create_dir_all(b.join("Contents/MacOS")).unwrap();
    let p = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n\t\
         <key>CFBundleExecutable</key>\n\t<string>x5desk-obs</string>\n\t<key>CFBundleShortVersionString</key>\n\t\
         <string>{short}</string>\n\t<key>CFBundleVersion</key>\n\t<string>{build}</string>\n</dict>\n</plist>\n"
    );
    std::fs::write(plist(b), p).unwrap();
    std::fs::write(b.join("Contents/MacOS/x5desk-obs"), build).unwrap();
}

fn tool(cmd: &str, args: &[&str]) -> std::process::Output {
    let o = Command::new(cmd).stdio_only().args(args).output().unwrap();
    assert!(
        o.status.success(),
        "{cmd} {args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    o
}

/// The bundle X5Desk carries: X5Desk.app's Contents/PlugIns before its Contents/Resources, then
/// `$X5DESK_OBS_PLUGIN`, then the script's output; only one with an Info.plist counts.
#[test]
fn found() {
    let d = Rm::new("found");
    let c = d.0.join("X5Desk.app/Contents");
    let exe = c.join("MacOS/x5desk");
    let (env, dev) = (d.0.join("env").join(BUNDLE), d.0.join("dev").join(BUNDLE));
    assert_eq!(find(Some(&exe), Some(env.clone()), dev.clone()), None);
    bundle(&dev, "1");
    assert_eq!(
        find(Some(&exe), Some(env.clone()), dev.clone()),
        Some(dev.clone())
    );
    bundle(&env, "1");
    assert_eq!(
        find(Some(&exe), Some(env.clone()), dev.clone()),
        Some(env.clone())
    );
    // a bundle without its Info.plist is none
    std::fs::create_dir_all(c.join("PlugIns").join(BUNDLE).join("Contents")).unwrap();
    assert_eq!(
        find(Some(&exe), Some(env.clone()), dev.clone()),
        Some(env.clone())
    );
    bundle(&c.join("Resources").join(BUNDLE), "1");
    assert_eq!(
        find(Some(&exe), Some(env.clone()), dev.clone()),
        Some(c.join("Resources").join(BUNDLE))
    );
    bundle(&c.join("PlugIns").join(BUNDLE), "1");
    assert_eq!(
        find(Some(&exe), Some(env), dev.clone()),
        Some(c.join("PlugIns").join(BUNDLE))
    );
    assert_eq!(find(None, None, dev.clone()), Some(dev));
    // where the script builds it: this checkout's target/obs-plugin
    let ws = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap();
    assert_eq!(super::dev(), ws.join("target/obs-plugin/x5desk-obs.plugin"));
}

/// OBS's copy goes into the home this run has (the scratch HOME of the tests, `CFFIXED_USER_HOME` as OBS's Cocoa
/// takes it), never the user database's.
#[test]
fn dest() {
    let d = theirs().expect("no HOME");
    let home = PathBuf::from(std::env::var_os("HOME").unwrap());
    let fixed = std::env::var_os("CFFIXED_USER_HOME").map(PathBuf::from);
    println!("OBS's copy: {}", d.display());
    assert_eq!(
        d,
        fixed
            .unwrap_or(home.clone())
            .join("Library/Application Support/obs-studio/plugins/x5desk-obs.plugin")
    );
    if std::env::var_os("CFFIXED_USER_HOME").is_none_or(|f| f == home) {
        assert!(d.starts_with(&home), "{}", d.display());
    }
}

/// The card's state from OBS's copy against ours: none carried, not installed, current, outdated (both versions
/// named); by the build (CFBundleVersion), named after the short version; a binary Info.plist read through plutil; a
/// copy without one has "?".
#[test]
fn states() {
    let d = Rm::new("states");
    let (ours, theirs) = (d.0.join("app").join(BUNDLE), at(&d.0.join("home")));
    assert_eq!(state(None, &theirs), State::None);
    bundle(&ours, "0.3.0");
    assert_eq!(state(Some(&ours), &theirs), State::Missing("0.3.0".into()));
    bundle(&theirs, "0.3.0");
    assert_eq!(state(Some(&ours), &theirs), State::Current("0.3.0".into()));
    bundle(&theirs, "0.2.9");
    assert_eq!(
        state(Some(&ours), &theirs),
        State::Outdated("0.2.9".into(), "0.3.0".into())
    );
    tool(
        "/usr/bin/plutil",
        &["-convert", "binary1", plist(&theirs).to_str().unwrap()],
    );
    assert!(
        std::fs::read(plist(&theirs))
            .unwrap()
            .starts_with(b"bplist")
    );
    assert_eq!(version(&theirs), Some(("0.2.9".into(), "0.2.9".into())));
    // the same short version, another build: outdated, the builds named
    built(&ours, "0.1.0", "20261206.143240");
    built(&theirs, "0.1.0", "20261206.143035");
    let (n, o) = ("0.1.0 (20261206.143240)", "0.1.0 (20261206.143035)");
    assert_eq!(
        state(Some(&ours), &theirs),
        State::Outdated(o.into(), n.into())
    );
    tool(
        "/usr/bin/plutil",
        &["-convert", "binary1", plist(&theirs).to_str().unwrap()],
    );
    assert_eq!(version(&theirs), Some(("20261206.143035".into(), o.into())));
    built(&theirs, "0.1.0", "20261206.143240");
    assert_eq!(state(Some(&ours), &theirs), State::Current(n.into()));
    std::fs::remove_file(plist(&theirs)).unwrap();
    assert_eq!(
        state(Some(&ours), &theirs),
        State::Outdated("?".into(), n.into())
    );
    // neither has a version: not current
    std::fs::remove_file(plist(&ours)).unwrap();
    std::fs::write(plist(&ours), "").unwrap();
    assert_eq!(
        state(Some(&ours), &theirs),
        State::Outdated("?".into(), "?".into())
    );
    // the card's lines: how to build it, the button for each, both versions when outdated
    let (l, b) = line(&State::None);
    assert!(l.contains(SCRIPT) && b.is_none(), "{l}");
    assert_eq!(line(&State::Missing("1".into())).1, Some("Install in OBS"));
    assert_eq!(line(&State::Current("1".into())).1, Some("Reinstall"));
    let (l, b) = line(&State::Outdated("0.2.9".into(), "0.3.0".into()));
    assert!(
        l.contains("0.2.9") && l.contains("0.3.0") && b == Some("Update in OBS"),
        "{l}"
    );
}

/// Install into a home of the test's: the plugins folder made, the copy without the quarantine the source had (a
/// quarantined X5Desk.app); an update over it replaces the old bundle (a file only the old one had is gone), no
/// sibling left behind, nor what a killed install left (another running one's kept). A failed install leaves OBS's
/// copy as it was and no sibling: the old bundle can't be moved aside (immutable), the folder can't be written
/// (ditto's message named once), the source isn't there. An old bundle that can't be removed stays aside and stops no
/// later install.
#[test]
fn installs() {
    let d = Rm::new("install");
    let (ours, theirs) = (d.0.join("app").join(BUNDLE), at(&d.0.join("home")));
    let dir = theirs.parent().unwrap().to_owned();
    bundle(&ours, "1.0");
    let q = "0081;00000000;X5Desk;";
    for p in [ours.clone(), ours.join("Contents/MacOS/x5desk-obs")] {
        tool(
            "/usr/bin/xattr",
            &["-w", "com.apple.quarantine", q, p.to_str().unwrap()],
        );
    }
    let qs = |p: &Path| {
        let o = tool("/usr/bin/xattr", &["-rl", p.to_str().unwrap()]);
        String::from_utf8_lossy(&o.stdout)
            .matches("com.apple.quarantine")
            .count()
    };
    assert_eq!(qs(&ours), 2);
    let names = || {
        let mut v: Vec<String> = (std::fs::read_dir(&dir).unwrap())
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        v.sort();
        v
    };
    // what installs killed midway left (no pid is over 99999), and one of a running process (launchd's)
    for n in ["new-999999-0", "old-999999-3", "new-1-0"] {
        std::fs::create_dir_all(dir.join(format!(".{BUNDLE}.{n}/Contents"))).unwrap();
    }
    install(&ours, &theirs).unwrap();
    assert_eq!(state(Some(&ours), &theirs), State::Current("1.0".into()));
    assert_eq!(qs(&theirs), 0, "quarantine copied");
    assert_eq!(names(), [format!(".{BUNDLE}.new-1-0"), BUNDLE.into()]);
    std::fs::remove_dir_all(dir.join(format!(".{BUNDLE}.new-1-0"))).unwrap();
    let old = theirs.join("Contents/Resources/only-old");
    std::fs::create_dir_all(old.parent().unwrap()).unwrap();
    std::fs::write(&old, "x").unwrap();
    bundle(&ours, "2.0");
    assert_eq!(
        state(Some(&ours), &theirs),
        State::Outdated("1.0".into(), "2.0".into())
    );
    install(&ours, &theirs).unwrap();
    assert_eq!(state(Some(&ours), &theirs), State::Current("2.0".into()));
    assert!(!old.exists(), "merged into the old bundle");
    let bin = || std::fs::read_to_string(theirs.join("Contents/MacOS/x5desk-obs")).unwrap();
    assert_eq!(bin(), "2.0");
    assert_eq!(qs(&theirs), 0);
    assert_eq!(names(), [BUNDLE]);
    // OBS's copy immutable: it can't be renamed aside; the copy made goes
    bundle(&ours, "3.0");
    let t = theirs.to_str().unwrap();
    tool("/usr/bin/chflags", &["uchg", t]);
    let r = install(&ours, &theirs);
    tool("/usr/bin/chflags", &["nouchg", t]);
    assert!(r.as_ref().is_err_and(|e| e.contains(t)), "{r:?}");
    assert_eq!(names(), [BUNDLE], "a sibling left");
    assert_eq!(bin(), "2.0");
    // the folder read-only: ditto fails, its message named once
    let ds = dir.to_str().unwrap();
    tool("/bin/chmod", &["555", ds]);
    let r = install(&ours, &theirs);
    tool("/bin/chmod", &["755", ds]);
    let e = r.unwrap_err();
    assert!(
        e.starts_with("ditto: ") && !e.contains("ditto: ditto:"),
        "{e}"
    );
    assert_eq!(names(), [BUNDLE]);
    assert_eq!(bin(), "2.0");
    // a source that isn't there: an error, OBS's copy kept
    assert!(install(&d.0.join("none"), &theirs).is_err());
    assert_eq!(
        state(Some(&ours), &theirs),
        State::Outdated("2.0".into(), "3.0".into())
    );
    assert_eq!(names(), [BUNDLE]);
    install(&ours, &theirs).unwrap();
    assert_eq!(bin(), "3.0");
    // OBS's old copy holds a file that can't be removed: the install works and leaves that copy aside (not a .plugin,
    // which OBS loads); the next install in this process isn't stopped by it
    let stuck = theirs.join("Contents/Resources/stuck");
    std::fs::create_dir_all(stuck.parent().unwrap()).unwrap();
    std::fs::write(&stuck, "x").unwrap();
    tool("/usr/bin/chflags", &["uchg", stuck.to_str().unwrap()]);
    bundle(&ours, "4.0");
    let r4 = install(&ours, &theirs);
    let (n4, b4) = (names(), bin());
    bundle(&ours, "5.0");
    let r5 = install(&ours, &theirs);
    let (n5, b5) = (names(), bin());
    tool("/usr/bin/chflags", &["-R", "nouchg", dir.to_str().unwrap()]);
    assert_eq!((r4, b4), (Ok(()), "4.0".into()));
    let aside = n4
        .iter()
        .find(|n| n.contains(".old-"))
        .expect("no copy aside");
    assert_eq!(left(aside), Some(std::process::id() as i32));
    assert_eq!(n4, [aside.clone(), BUNDLE.into()]);
    assert_eq!((r5, b5), (Ok(()), "5.0".into()));
    assert_eq!(n5, n4);
}

/// What an install leaves beside OBS's copy, by pid; OBS's processes from lsappinfo's and pgrep's output.
#[test]
fn names() {
    assert_eq!(left(".x5desk-obs.plugin.new-123-0"), Some(123));
    assert_eq!(left(".x5desk-obs.plugin.old-7-12"), Some(7));
    for n in [
        "x5desk-obs.plugin",
        ".x5desk-obs.plugin.new-",
        ".x5desk-obs.plugin.new-1",
        ".x5desk-obs.plugin.new-1-",
        ".x5desk-obs.plugin.new-0-0",
        ".x5desk-obs.plugin.new-1x-0",
        ".x5desk-obs.plugin.new-1-0x",
        ".other.plugin.new-1-0",
        ".x5desk-obs.plugin.tmp-1-0",
    ] {
        assert_eq!(left(n), None, "{n}");
    }
    let ls = "[ NULL ]  [ NULL ]  \n    bundleID=[ NULL ] \n    pid = 734 !cgsConnection !signalled type=[ NULL ] \n";
    assert_eq!(pids(ls, ""), [734]);
    assert_eq!(pids(ls, "734\n9001\n"), [734, 9001]);
    assert_eq!(pids("", ""), Vec::<i32>::new());
    // as they answer here (the tests launch no OBS)
    println!("OBS's processes: {:?}", obs_pids());
}

/// The card's flow: not in OBS, a click on Install in OBS copies it on a thread (the click's frame doesn't wait for the
/// copy, the next shows Installing…), the card then says OBS has it (its button now Reinstall); an older copy in OBS
/// says both versions and offers Update in OBS, which replaces it; installed while OBS ran, the card says to restart
/// OBS until that OBS is gone; a dev run without a bundle names the script and offers nothing. The state is read on a
/// thread too: a frame never waits for it.
#[test]
fn card() {
    let d = Rm::new("card");
    let (ours, theirs) = (d.0.join("app").join(BUNDLE), at(&d.0.join("home")));
    bundle(&ours, "1.1");
    let ctx = egui::Context::default();
    ctx.enable_accesskit();
    let (o, t2) = (ours.clone(), theirs.clone());
    // each copy waits for the test's go (10 s at most); OBS's processes as the test says
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    let obs = Arc::new(Mutex::new(Vec::<i32>::new()));
    let o2 = obs.clone();
    let mut p = Plug::with(How {
        paths: Box::new(move || (Some(o.clone()), Some(t2.clone()))),
        copy: Box::new(move |a, b| {
            let _ = wait.lock().unwrap().recv_timeout(Duration::from_secs(10));
            install(a, b)
        }),
        pids: Box::new(move || o2.lock().unwrap().clone()),
    });
    let t = std::cell::Cell::new(0.0);
    // a frame of the line (with events): its texts, and the enabled buttons' centres by their labels
    let frame = |p: &mut Plug, ev: Vec<egui::Event>| {
        t.set(t.get() + 1.0 / 60.0);
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(400.0, 300.0),
            )),
            time: Some(t.get()),
            events: ev,
            ..Default::default()
        };
        let mut o = ctx.run_ui(raw, |ui| p.ui(ui));
        o.textures_delta.clear();
        let u = o.platform_output.accesskit_update.expect("AccessKit is on");
        let texts: Vec<String> = (u.nodes.iter())
            .flat_map(|(_, x)| [x.value(), x.label()])
            .flatten()
            .map(str::to_owned)
            .collect();
        let btns: Vec<(String, egui::Pos2)> = (u.nodes.iter())
            .filter(|(_, x)| x.role() == egui::Role::Button && !x.is_disabled())
            .filter_map(|(_, x)| {
                let b = x.bounds()?;
                let m = egui::pos2(((b.x0 + b.x1) / 2.0) as f32, ((b.y0 + b.y1) / 2.0) as f32);
                Some((x.label()?.to_owned(), m))
            })
            .collect();
        (texts, btns)
    };
    let click = |m| {
        let b = |pressed| egui::Event::PointerButton {
            pos: m,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        vec![egui::Event::PointerMoved(m), b(true), b(false)]
    };
    // frames until one has a text starting with `s` (or, `gone`, none has): its texts and the button it offers
    let until = |p: &mut Plug, s: &str, gone: bool, b: Option<&str>| {
        let t0 = Instant::now();
        loop {
            let (x, btns) = frame(p, vec![]);
            if x.iter().any(|v| v.starts_with(s)) != gone {
                let got: Vec<&str> = btns.iter().map(|b| b.0.as_str()).collect();
                assert_eq!(got, b.into_iter().collect::<Vec<_>>(), "{x:?}");
                return (x, btns.first().map(|b| b.1));
            }
            assert!(
                t0.elapsed() < Duration::from_secs(10),
                "{s:?} ({gone}) in {x:?}"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    let restart = "Installed while OBS ran: restart OBS to load it.";
    let (_, m) = until(
        &mut p,
        "OBS doesn't have the plugin yet: x5desk-obs.plugin 1.1",
        false,
        Some("Install in OBS"),
    );
    // the click's frame returns while the copy waits, and the next says it runs
    let t0 = Instant::now();
    frame(&mut p, click(m.unwrap()));
    assert!(
        t0.elapsed() < Duration::from_secs(2),
        "the click waited for the copy"
    );
    let (x, btns) = frame(&mut p, vec![]);
    assert!(
        x.iter().any(|v| v == "Installing…") && btns.is_empty(),
        "{x:?}"
    );
    assert!(!theirs.exists());
    go.send(()).unwrap();
    let (x, _) = until(
        &mut p,
        "OBS has the plugin: x5desk-obs.plugin 1.1",
        false,
        Some("Reinstall"),
    );
    assert_eq!(version(&theirs).map(|v| v.0).as_deref(), Some("1.1"));
    assert!(!x.iter().any(|v| v == restart), "OBS didn't run: {x:?}");
    // an older copy in OBS: both versions, then replaced while OBS runs
    bundle(&ours, "1.2");
    p.at = None;
    let (_, m) = until(
        &mut p,
        "OBS has x5desk-obs.plugin 1.1; this X5Desk carries 1.2",
        false,
        Some("Update in OBS"),
    );
    *obs.lock().unwrap() = vec![4242];
    go.send(()).unwrap();
    frame(&mut p, click(m.unwrap()));
    until(
        &mut p,
        "OBS has the plugin: x5desk-obs.plugin 1.2",
        false,
        Some("Reinstall"),
    );
    until(&mut p, restart, false, Some("Reinstall"));
    // the same OBS still runs: a read keeps the note; once it is gone (restarted) a read takes it away
    let read = |p: &mut Plug| {
        p.at = None;
        frame(p, vec![]);
        while p.sh.lock().unwrap().reading {
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    read(&mut p);
    until(&mut p, restart, false, Some("Reinstall"));
    *obs.lock().unwrap() = vec![4343];
    read(&mut p);
    until(&mut p, restart, true, Some("Reinstall"));
    // nothing to install; the state read off the UI thread: the first frame neither waits for it nor shows a line
    let (go, wait) = std::sync::mpsc::channel::<()>();
    let wait = Mutex::new(wait);
    let mut none = Plug::with(How {
        paths: Box::new(move || {
            let _ = wait.lock().unwrap().recv_timeout(Duration::from_secs(10));
            (None, Some(theirs.clone()))
        }),
        copy: Box::new(|_, _| unreachable!()),
        pids: Box::new(Vec::new),
    });
    let t0 = Instant::now();
    let (x, btns) = frame(&mut none, vec![]);
    assert!(
        t0.elapsed() < Duration::from_secs(2),
        "the frame waited for the read"
    );
    assert!(
        !x.iter().any(|v| v.contains("plugin")) && btns.is_empty(),
        "{x:?}"
    );
    go.send(()).unwrap();
    let none_line = "No OBS plugin here to install: packaging/macos/obs-plugin.sh builds it";
    until(&mut none, none_line, false, None);
}
