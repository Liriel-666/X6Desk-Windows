//! Windows' tests: libobs played by [`fake`] on a D3D11 device of its own, on the adapter of the app's Vulkan device.
use super::*;
use live::{d3d11, obs as lo};
use std::path::Path;

/// What of libobs the plugin calls, on a D3D11 device: textures opened by share handle, a "draw" that reads the
/// texture given to the effect, the graphics context checked, settings and properties as the test left them.
pub mod fake {
    use crate::ffi::{
        SourceInfo, gs_effect_t, gs_eparam_t, gs_texture_t, obs_data_t, obs_properties_t,
        obs_property_t,
    };
    use std::{
        ffi::{CStr, CString, c_char, c_int, c_void},
        ptr,
        sync::{
            Mutex, OnceLock,
            atomic::{AtomicBool, AtomicI32, AtomicPtr, AtomicU32, Ordering::Relaxed},
        },
        time::Instant,
    };
    use windows::{
        Win32::{
            Foundation::{HANDLE, HMODULE, LUID},
            Graphics::{
                Direct3D::D3D_DRIVER_TYPE_UNKNOWN,
                Direct3D11::*,
                Dxgi::{
                    Common::DXGI_FORMAT_B8G8R8A8_UNORM, CreateDXGIFactory1, IDXGIAdapter,
                    IDXGIFactory4,
                },
            },
        },
        core::Interface,
    };

    static DEV: OnceLock<(ID3D11Device, ID3D11DeviceContext)> = OnceLock::new();
    /// `gs_get_device_type`
    pub static TYPE: AtomicI32 = AtomicI32::new(2);
    /// depth of `obs_enter_graphics`
    static IN: AtomicI32 = AtomicI32::new(0);
    /// textures alive
    pub static LIVE: AtomicI32 = AtomicI32::new(0);
    /// textures opened
    pub static OPENED: AtomicU32 = AtomicU32::new(0);
    static SET: AtomicPtr<gs_texture_t> = AtomicPtr::new(ptr::null_mut());
    static LOOP: AtomicBool = AtomicBool::new(false);
    /// the last picture drawn, BGRA
    pub static DRAWN: Mutex<Vec<u8>> = Mutex::new(vec![]);
    /// the setting "socket"
    pub static SOCKET: Mutex<Option<CString>> = Mutex::new(None);
    /// the texts of the properties
    pub static TEXTS: Mutex<Vec<String>> = Mutex::new(vec![]);

    /// OBS's device, on the adapter `luid`.
    pub fn start(luid: u64) {
        let id = LUID {
            LowPart: luid as u32,
            HighPart: (luid >> 32) as i32,
        };
        let (mut d, mut c) = (None, None);
        unsafe {
            let f: IDXGIFactory4 = CreateDXGIFactory1().unwrap();
            let a: IDXGIAdapter = f.EnumAdapterByLuid(id).unwrap();
            D3D11CreateDevice(
                &a,
                D3D_DRIVER_TYPE_UNKNOWN,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                None,
                D3D11_SDK_VERSION,
                Some(&mut d),
                None,
                Some(&mut c),
            )
            .unwrap();
        }
        assert!(DEV.set((d.unwrap(), c.unwrap())).is_ok());
    }

    fn dev() -> &'static (ID3D11Device, ID3D11DeviceContext) {
        assert!(IN.load(Relaxed) > 0, "outside the graphics context");
        DEV.get().expect("start")
    }

    unsafe fn tex<'a>(t: *const gs_texture_t) -> &'a ID3D11Texture2D {
        unsafe { &*t.cast() }
    }

    fn desc(t: &ID3D11Texture2D) -> D3D11_TEXTURE2D_DESC {
        let mut d = D3D11_TEXTURE2D_DESC::default();
        unsafe { t.GetDesc(&mut d) };
        d
    }

    fn any<T>() -> *mut T {
        ptr::dangling_mut::<u64>().cast()
    }

    pub unsafe fn obs_register_source_s(_: *const SourceInfo, _: usize) {}

    pub unsafe fn os_gettime_ns() -> u64 {
        static T0: OnceLock<Instant> = OnceLock::new();
        T0.get_or_init(Instant::now).elapsed().as_nanos() as u64 + 1
    }

    pub unsafe fn obs_data_get_string(_: *mut obs_data_t, k: *const c_char) -> *const c_char {
        match unsafe { CStr::from_ptr(k) }.to_str() {
            Ok("socket") => (SOCKET.lock().unwrap().as_ref()).map_or(ptr::null(), |s| s.as_ptr()),
            _ => c"".as_ptr(),
        }
    }

    pub unsafe fn obs_data_set_default_string(
        _: *mut obs_data_t,
        _: *const c_char,
        _: *const c_char,
    ) {
    }

    pub unsafe fn obs_properties_create() -> *mut obs_properties_t {
        any()
    }

    pub unsafe fn obs_properties_add_list(
        _: *mut obs_properties_t,
        _: *const c_char,
        _: *const c_char,
        _: c_int,
        _: c_int,
    ) -> *mut obs_property_t {
        any()
    }

    pub unsafe fn obs_property_list_add_string(
        _: *mut obs_property_t,
        _: *const c_char,
        _: *const c_char,
    ) -> usize {
        0
    }

    pub unsafe fn obs_properties_add_text(
        _: *mut obs_properties_t,
        _: *const c_char,
        t: *const c_char,
        _: c_int,
    ) -> *mut obs_property_t {
        let t = unsafe { CStr::from_ptr(t) }.to_str().unwrap().into();
        TEXTS.lock().unwrap().push(t);
        any()
    }

    pub unsafe fn obs_properties_add_button2(
        _: *mut obs_properties_t,
        _: *const c_char,
        _: *const c_char,
        _: unsafe extern "C" fn(*mut obs_properties_t, *mut obs_property_t, *mut c_void) -> bool,
        _: *mut c_void,
    ) -> *mut obs_property_t {
        any()
    }

    pub unsafe fn obs_enter_graphics() {
        IN.fetch_add(1, Relaxed);
    }

    pub unsafe fn obs_leave_graphics() {
        assert!(IN.fetch_sub(1, Relaxed) > 0);
    }

    pub unsafe fn obs_get_base_effect(e: c_int) -> *mut gs_effect_t {
        assert_eq!(e, crate::OBS_EFFECT_DEFAULT);
        any()
    }

    pub unsafe fn gs_effect_get_param_by_name(
        _: *const gs_effect_t,
        n: *const c_char,
    ) -> *mut gs_eparam_t {
        assert_eq!(unsafe { CStr::from_ptr(n) }, c"image");
        any()
    }

    pub unsafe fn gs_effect_set_texture(_: *mut gs_eparam_t, t: *mut gs_texture_t) {
        SET.store(t, Relaxed);
    }

    /// One pass.
    pub unsafe fn gs_effect_loop(_: *mut gs_effect_t, _: *const c_char) -> bool {
        !LOOP.fetch_xor(true, Relaxed)
    }

    pub unsafe fn gs_draw_sprite(t: *mut gs_texture_t, _: u32, _: u32, _: u32) {
        assert_eq!(SET.load(Relaxed), t);
        let ((d, c), t) = (dev(), unsafe { tex(t) });
        let s = D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
            ..desc(t)
        };
        let mut st = None;
        let mut m = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            d.CreateTexture2D(&s, None, Some(&mut st)).unwrap();
            let st: ID3D11Texture2D = st.unwrap();
            c.CopyResource(&st, t);
            c.Map(&st, 0, D3D11_MAP_READ, 0, Some(&mut m)).unwrap();
            let row = |y: u32| {
                let p = m.pData.cast::<u8>().add((y * m.RowPitch) as usize);
                std::slice::from_raw_parts(p, s.Width as usize * 4)
            };
            *DRAWN.lock().unwrap() = (0..s.Height).flat_map(row).copied().collect();
            c.Unmap(&st, 0);
        }
    }

    pub unsafe fn gs_texture_destroy(t: *mut gs_texture_t) {
        dev();
        LIVE.fetch_sub(1, Relaxed);
        drop(unsafe { Box::from_raw(t.cast::<ID3D11Texture2D>()) });
    }

    pub unsafe fn gs_get_device_type() -> c_int {
        dev();
        TYPE.load(Relaxed)
    }

    pub unsafe fn gs_get_device_obj() -> *mut c_void {
        dev().0.as_raw()
    }

    pub unsafe fn gs_texture_open_shared(h: u32) -> *mut gs_texture_t {
        let mut t: Option<ID3D11Texture2D> = None;
        let r = unsafe { dev().0.OpenSharedResource(HANDLE(h as usize as _), &mut t) };
        let Some(t) = r.ok().and(t) else {
            return ptr::null_mut();
        };
        LIVE.fetch_add(1, Relaxed);
        OPENED.fetch_add(1, Relaxed);
        Box::into_raw(Box::new(t)).cast()
    }

    pub unsafe fn gs_texture_get_width(t: *const gs_texture_t) -> u32 {
        desc(unsafe { tex(t) }).Width
    }

    pub unsafe fn gs_texture_get_height(t: *const gs_texture_t) -> u32 {
        desc(unsafe { tex(t) }).Height
    }

    /// As libobs-d3d11 names what the app makes.
    pub unsafe fn gs_texture_get_color_format(t: *const gs_texture_t) -> c_int {
        match desc(unsafe { tex(t) }).Format {
            DXGI_FORMAT_B8G8R8A8_UNORM => crate::GS_BGRA_UNORM,
            _ => 0,
        }
    }
}

const W: u32 = 640;
const H: u32 = 322;

/// Frame `f`'s pixels, every alpha among them.
fn picture(f: u32) -> Vec<u8> {
    let px = |x: u32, y: u32| [x + f * 9, y * 3 + f, x ^ y, x + y].map(|v| v as u8);
    (0..H)
        .flat_map(|y| (0..W).flat_map(move |x| px(x, y)))
        .collect()
}

/// An OBS source on the fake libobs, destroyed at its end.
struct Obs(*mut c_void);

impl Obs {
    fn new() -> Obs {
        let s = unsafe { create(ptr::null_mut(), ptr::null_mut()) };
        unsafe { show(s) };
        Obs(s)
    }

    fn src(&self) -> &Src {
        unsafe { &*(self.0 as *const Src) }
    }

    /// One OBS tick: `video_tick`, then a render in the graphics context.
    fn tick(&self) {
        unsafe {
            video_tick(self.0, 0.03);
            obs_enter_graphics();
            video_render(self.0, ptr::null_mut());
            obs_leave_graphics();
        }
    }

    fn queued(&self) -> bool {
        !self.src().sh.st.lock().unwrap().q.is_empty()
    }

    /// The state its properties show.
    fn text(&self) -> String {
        fake::TEXTS.lock().unwrap().clear();
        unsafe { get_properties(self.0) };
        fake::TEXTS.lock().unwrap()[0].clone()
    }
}

impl Drop for Obs {
    fn drop(&mut self) {
        unsafe { destroy(self.0) }
    }
}

fn serve(p: &Path) -> lo::Server {
    let mut s = lo::Server::bind(p).unwrap();
    s.add(1, "view");
    let f = lo::Format {
        w: W,
        h: H,
        fourcc: AR24,
        fps: [30, 1],
        rate: 48000,
        ch: 2,
        ..Default::default()
    };
    s.format(1, f);
    s
}

/// The whole plugin from `create` to `destroy`, against live's pipe server and its ring of shared textures. What OBS
/// draws is what the app rendered, frame by frame; each texture is opened once; a replaced frame's `done` goes once
/// the query behind its draws was read as signalled, at a tick, never without one. Frames OBS can't open go back at
/// once: of another GPU (the reason in the properties and once in the log), of no texture, another size or format.
/// Audio passes with its timestamps. The app quits and comes back; OBS on OpenGL shows nothing and says why. No
/// texture is left.
#[test]
fn win_rx() {
    let g = video::Gpu::new().expect("GPU");
    let luid = d3d11::check(&g).unwrap();
    fake::start(luid);
    let p = format!(r"\\.\pipe\x5desk-test-rx-{}", std::process::id());
    *fake::SOCKET.lock().unwrap() = CString::new(&*p).ok();
    let p = PathBuf::from(p);
    let mut s = serve(&p);
    let o = Obs::new();
    let watched = |s: &lo::Server| s.watched(1);
    until(&mut s, "the plugin selects the source", watched);
    let mut ring = d3d11::Ring::new(&g, W, H, lo::HOLD + 1).unwrap();
    let mut frame = |s: &mut lo::Server, n: u32| {
        let i = ring.next(|i| s.busy(1, i as u32)).expect("a free slot");
        let img = &ring.imgs[i];
        img.acquire(&g);
        let l = wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(W * 4),
            rows_per_image: None,
        };
        let t = &img.tex;
        g.queue
            .write_texture(t.as_image_copy(), &picture(n), l, t.size());
        let d = img.release(&g, &thread::current()).unwrap();
        while !d.ready().unwrap() {
            thread::park_timeout(Duration::from_secs(1));
        }
        let f = lo::Frame {
            ts: n as u64,
            w: W,
            h: H,
            fourcc: AR24,
            buf: i as u32,
            ..img.layout()
        };
        assert_eq!(s.frame(1, &f, &[img.handle()], None), 1);
        (f, lo::Kmt::from_raw(img.handle_raw()))
    };
    let mut last = None;
    for n in 0..20 {
        let (f, _) = frame(&mut s, n);
        until(&mut s, "a frame queued", |_| o.queued());
        o.tick();
        assert!(*fake::DRAWN.lock().unwrap() == picture(n), "frame {n}");
        if let Some(b) = last.replace(f.buf) {
            // no tick, no fence read, no `done`
            thread::sleep(Duration::from_millis(10));
            s.poll();
            assert!(s.busy(1, b), "frame {n}: done before the fence was read");
            until(&mut s, "done once its fence signalled", |s| {
                o.tick();
                !s.busy(1, b)
            });
        }
        assert!(s.busy(1, f.buf), "the shown frame went back");
    }
    assert!(fake::OPENED.load(Relaxed) <= lo::HOLD as u32 + 1);
    assert_eq!(logged(LOG_WARNING, ""), 0);
    assert!(o.text().contains("Showing view: 640x322 AR24 at 30/1 fps;"));
    // each back at once, or (`import`) at the render that can't open it, the picture kept
    let (ok, h) = frame(&mut s, 20);
    until(&mut s, "a frame queued", |_| o.queued());
    o.tick();
    let bad = |f: lo::Frame| lo::Frame { buf: 40, ..f };
    let ab24 = proto::fourcc(*b"AB24");
    let off = |i: usize, v: u32| {
        let mut f = bad(ok);
        f.off[i] = v;
        f
    };
    let zero = lo::Kmt::from_raw(0);
    let odd = lo::Kmt::from_raw(0x7654_3202);
    for (what, f, h) in [
        ("other GPU's", off(0, !ok.off[0]), h),
        ("handleless", bad(ok), zero),
        ("AB24", bad(lo::Frame { fourcc: ab24, ..ok }), h),
        ("unknown", bad(ok), odd),
        ("short", bad(lo::Frame { h: H / 2, ..ok }), h),
    ] {
        assert_eq!(s.frame(1, &f, &[h.as_ref()], None), 1);
        until(&mut s, &format!("the {what} frame's done"), |s| {
            o.tick();
            !s.busy(1, 40)
        });
        let why = o.text();
        assert_eq!(why.contains("OBS runs on"), what == "other GPU's", "{why}");
    }
    for m in ["OBS runs on", "dropped a frame", "import failed"] {
        assert_eq!(logged(LOG_WARNING, m), 1, "{m}");
    }
    assert_eq!(logged(LOG_WARNING, ""), 3);
    let _ = frame(&mut s, 21);
    until(&mut s, "a frame queued", |_| o.queued());
    o.tick();
    assert!(*fake::DRAWN.lock().unwrap() == picture(21));
    assert_eq!(s.audio(1, 77, 48000, 2, &[0.5; 960]), 1);
    until(&mut s, "the audio", |_| !AUDIO.lock().unwrap().is_empty());
    assert_eq!(*AUDIO.lock().unwrap(), [(77, 480, 48000, 2)]);
    // Stop, then Go live again
    drop(s);
    let t = Instant::now();
    while o.src().sh.st.lock().unwrap().up {
        assert!(t.elapsed() < Duration::from_secs(5), "BYE(0) not handled");
        thread::sleep(Duration::from_millis(1));
    }
    let mut s = serve(&p);
    until(&mut s, "the plugin reconnects", watched);
    let _ = frame(&mut s, 22);
    until(&mut s, "a frame queued", |_| o.queued());
    o.tick();
    assert!(*fake::DRAWN.lock().unwrap() == picture(22));
    drop(o);
    assert_eq!(fake::LIVE.load(Relaxed), 0, "textures left");
    until(&mut s, "the destroyed source gone", |s| !s.watched(1));
    // OBS on OpenGL
    fake::TYPE.store(GS_DEVICE_OPENGL, Relaxed);
    let o = Obs::new();
    until(&mut s, "the plugin selects the source", watched);
    let (f, _) = frame(&mut s, 23);
    until(&mut s, "its done", |s| !s.busy(1, f.buf));
    o.tick();
    assert!(o.text().contains("Direct3D 11"), "{}", o.text());
    // the app dies without a word: destroy doesn't hang
    drop(s);
    drop(o);
    assert_eq!(fake::LIVE.load(Relaxed), 0, "textures left");
}

/// Without a query every replaced frame goes back by ticks.
#[test]
fn lag() {
    assert!(crate::win::Fences::load(GS_DEVICE_OPENGL).is_none());
    assert_eq!(lagged(5), 5 + LAG);
}
