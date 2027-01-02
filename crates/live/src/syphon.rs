//! macOS: Syphon servers, which OBS's "Syphon Client" source (and any Syphon app) shows. Syphon.framework
//! (Syphon-Framework at a pinned commit, built by `packaging/macos/syphon.sh`) is opened at run time and called through
//! objc2, so nothing links it: builds, checks and the other tests never need it.
//! - A [`Server`] per source. [`Server::publish`] hands a wgpu texture to it on a command buffer of wgpu's own Metal
//!   queue, committed after the submits that drew it: the queue runs them in that order, as wgpu-hal's Metal textures
//!   are hazard-tracked. Syphon's render pass copies the texture into the server's one global 32BGRA IOSurface, bytes
//!   as they are (straight alpha), bottom row first: OpenGL's way up, which OBS's source draws the right way up (a top
//!   row first surface it shows upside down); its clients hear of the frame once the GPU is done.
//! - [`Server::clients`]: a client is connected (OBS: a Syphon Client source on it exists, shown or not).
//! - [`Server::clear`] publishes a cleared frame: OBS keeps drawing the surface after the last frame, and after a
//!   retire, which clears first ([`Server::retire`]). A stop waits for the last frame's command buffer, whose
//!   completion handler messages the server.
//! - Messaging with clients runs on Syphon's own queues, from any thread. Announce requests of clients that start later
//!   are answered on the main run loop; [`announce_request`] makes every server announce itself again and every
//!   directory drop the dead ones.
//! - [`Client`]: an in-process client, the tests' stand-in for OBS; [`Dir`]: this process's server directory, what
//!   OBS's source finds servers in and hears them announce and retire through.
//!
//! Every call runs in an autorelease pool: the app's threads have none.
use block2::RcBlock;
use objc2::{
    msg_send,
    rc::{Allocated, Retained, autoreleasepool},
    runtime::{AnyClass, AnyObject, ProtocolObject},
};
use objc2_core_foundation::{CFRunLoop, CGPoint, CGRect, CGSize, kCFRunLoopDefaultMode};
use objc2_foundation::{
    NSArray, NSBundle, NSDictionary, NSDistributedNotificationCenter, NSNotification,
    NSNotificationCenter, NSString, ns_string,
};
use objc2_metal::{
    MTLBlitCommandEncoder, MTLBuffer, MTLCommandBuffer, MTLCommandEncoder, MTLCommandQueue,
    MTLDevice, MTLOrigin, MTLResource, MTLResourceOptions, MTLSize, MTLTexture,
};
use std::{
    ffi::{CStr, CString},
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
    ptr::NonNull,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicUsize, Ordering::Relaxed},
        mpsc,
    },
};
use video::Gpu;
use wgpu_hal::api::Metal as Mtl;

/// The script that builds the framework, for the errors.
pub const SCRIPT: &str = "packaging/macos/syphon.sh";
/// How [`lib`]'s error starts when no framework was found.
pub const MISSING: &str = "Syphon.framework missing";

/// Where the script builds the framework: this checkout's target/syphon, fixed at build time (dev builds and tests,
/// wherever cargo's target dir is).
pub fn dev() -> PathBuf {
    let ws = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2);
    ws.unwrap_or(Path::new("/"))
        .join("target/syphon/Syphon.framework")
}

/// The opened framework: its classes, the server description's keys, the directory's notifications.
pub struct Lib {
    /// the .framework it was opened from
    pub path: PathBuf,
    server: &'static AnyClass,
    client: &'static AnyClass,
    dir: &'static AnyClass,
    uuid: &'static NSString,
    name: &'static NSString,
    app: &'static NSString,
    announced: &'static NSString,
    retired: &'static NSString,
}

// the keys and names are the framework's constant strings, never released (it is never closed)
unsafe impl Send for Lib {}
unsafe impl Sync for Lib {}

/// Syphon.framework, opened once and never closed. Looked for in x5desk.app's Contents/Frameworks, then at
/// `$X5DESK_SYPHON` (a .framework), then where the script builds it ([`dev`]). A hardened release build loads only a
/// framework signed by its own team, whichever is found. Not found, the error starts with [`MISSING`].
pub fn lib() -> Result<&'static Lib, &'static str> {
    static L: OnceLock<Result<Lib, String>> = OnceLock::new();
    L.get_or_init(|| autoreleasepool(|_| open()))
        .as_ref()
        .map_err(String::as_str)
}

fn open() -> Result<Lib, String> {
    let app = NSBundle::mainBundle()
        .privateFrameworksPath()
        .map(|p| Path::new(&p.to_string()).join("Syphon.framework"));
    let env = std::env::var_os("X5DESK_SYPHON").map(PathBuf::from);
    let path = (app.clone().into_iter())
        .chain(env.clone())
        .chain([dev()])
        .find(|f| f.join("Syphon").is_file());
    let Some(path) = path else {
        let shown = |p: Option<PathBuf>| p.map_or("none".into(), |p| p.display().to_string());
        return Err(format!(
            "{MISSING} (app frameworks: {}, $X5DESK_SYPHON: {}, {}): {SCRIPT} builds it",
            shown(app),
            shown(env),
            dev().display()
        ));
    };
    let bin =
        CString::new(path.join("Syphon").as_os_str().as_bytes()).map_err(|e| e.to_string())?;
    let h = unsafe { libc::dlopen(bin.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
    if h.is_null() {
        let e = unsafe { CStr::from_ptr(libc::dlerror()) }.to_string_lossy();
        return Err(format!("Syphon: {e}"));
    }
    let class = |c: &CStr| {
        AnyClass::get(c).ok_or_else(|| format!("Syphon: {} has no {c:?}", path.display()))
    };
    // `NSString * const` symbols: the address of the constant's pointer
    let key = |c: &CStr| {
        let p = unsafe { libc::dlsym(h, c.as_ptr()) } as *const *const NSString;
        unsafe { p.as_ref().and_then(|s| s.as_ref()) }
            .ok_or_else(|| format!("Syphon: {} has no {c:?}", path.display()))
    };
    Ok(Lib {
        server: class(c"SyphonMetalServer")?,
        client: class(c"SyphonMetalClient")?,
        dir: class(c"SyphonServerDirectory")?,
        uuid: key(c"SyphonServerDescriptionUUIDKey")?,
        name: key(c"SyphonServerDescriptionNameKey")?,
        app: key(c"SyphonServerDescriptionAppNameKey")?,
        announced: key(c"SyphonServerAnnounceNotification")?,
        retired: key(c"SyphonServerRetireNotification")?,
        path,
    })
}

type Cb = Retained<ProtocolObject<dyn MTLCommandBuffer>>;
/// A client's image: the server's surface as a texture of the client's device.
pub type Image = Retained<ProtocolObject<dyn MTLTexture>>;

/// A server's description: what a client is made from ([`Client::new`]), handed between threads.
#[derive(Clone)]
pub struct Desc(Retained<NSDictionary<NSString, AnyObject>>);

// an immutable dictionary of strings and arrays of them: immutable Foundation objects are thread-safe
unsafe impl Send for Desc {}
unsafe impl Sync for Desc {}

impl std::ops::Deref for Desc {
    type Target = NSDictionary<NSString, AnyObject>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl Desc {
    /// The server's UUID, new with every start.
    pub fn uuid(&self) -> String {
        lib()
            .ok()
            .and_then(|l| {
                autoreleasepool(|_| self.objectForKey(l.uuid)?.downcast::<NSString>().ok())
            })
            .map_or(String::new(), |s| s.to_string())
    }
}

/// A SyphonMetalServer, listed as `[<app>] <name>` (OBS finds a saved source again by app and name: the UUID changes
/// with every start). Started (announced) when made, stopped (retired) when dropped.
pub struct Server {
    obj: Retained<AnyObject>,
    /// the device it copies on: a texture of another one remakes it
    dev: Retained<ProtocolObject<dyn MTLDevice>>,
    name: String,
    /// the last frame's size; 0 before the first
    w: u32,
    h: u32,
    /// the last command buffer it committed: its completion handler (Syphon's) messages the server, so a stop waits
    last: Option<Cb>,
    /// a frame published since the last cleared one
    dirty: bool,
}

// "It is safe to access instances of this class across threads" (SyphonMetalServer.h)
unsafe impl Send for Server {}

fn make(name: &str, dev: &ProtocolObject<dyn MTLDevice>) -> Result<Retained<AnyObject>, String> {
    let lib = lib()?;
    autoreleasepool(|_| unsafe {
        let a: Allocated<AnyObject> = msg_send![lib.server, alloc];
        let n = NSString::from_str(name);
        let s: Option<Retained<AnyObject>> = msg_send![a, initWithName: &*n, device: dev,
            options: None::<&NSDictionary<NSString, AnyObject>>];
        // its render pass loads the shaders from the framework's default.metallib
        s.ok_or_else(|| {
            format!("Syphon: server {name:?}: nil (a framework without its default.metallib?)")
        })
    })
}

impl Server {
    /// Starts a server on `g`'s device.
    pub fn new(g: &Gpu, name: &str) -> Result<Server, String> {
        Ok(Server {
            obj: make(name, &g.mtl)?,
            dev: g.mtl.clone(),
            name: name.into(),
            w: 0,
            h: 0,
            last: None,
            dirty: false,
        })
    }

    /// A client is connected: from the first one's connection until the last one leaves or dies.
    pub fn clients(&self) -> bool {
        autoreleasepool(|_| unsafe { msg_send![&*self.obj, hasClients] })
    }

    /// Publishes `t` (`Rgba8Unorm` or `Bgra8Unorm`, TEXTURE_BINDING: Syphon's pass samples it) as the next frame. Call
    /// it on the thread that submitted the work that drew `t`, after those submits; `t` can be drawn again right away.
    pub fn publish(&mut self, g: &Gpu, t: &wgpu::Texture) -> Result<(), String> {
        self.send(g, t)?;
        self.dirty = true;
        Ok(())
    }

    /// [`Server::publish`]; the command buffer, committed (also kept in `last`).
    fn send(&mut self, g: &Gpu, t: &wgpu::Texture) -> Result<Cb, String> {
        if !t.usage().contains(wgpu::TextureUsages::TEXTURE_BINDING) {
            return Err("Syphon: the texture is not TEXTURE_BINDING".into());
        }
        let (w, h) = (t.width(), t.height());
        let r = CGRect::new(CGPoint::ZERO, CGSize::new(w as f64, h as f64));
        autoreleasepool(|_| {
            // no wgpu call while the guards are held
            let q = unsafe { g.queue.as_hal::<Mtl>() }.ok_or("Syphon: not a Metal queue")?;
            let ht = unsafe { t.as_hal::<Mtl>() }.ok_or("Syphon: not a Metal texture")?;
            let raw = ht.raw_handle();
            let dev = raw.device();
            if !std::ptr::eq(&*dev, &*self.dev) {
                let obj = make(&self.name, &dev)?;
                self.stop();
                (self.obj, self.dev, self.w, self.h, self.dirty) = (obj, dev, 0, 0, false);
            }
            // retains `t` until it has run
            let cb = q
                .as_raw()
                .commandBuffer()
                .ok_or("Syphon: no command buffer")?;
            unsafe {
                // bottom row first in the surface, as OpenGL servers leave theirs: OBS 33 shows it the right way up
                let _: () = msg_send![&*self.obj, publishFrameTexture: raw, onCommandBuffer: &*cb, imageRegion: r,
                    flipped: true];
            }
            cb.commit();
            (self.w, self.h, self.last) = (w, h, Some(cb.clone()));
            Ok(cb)
        })
    }

    /// Publishes a cleared frame, transparent (0, 0, 0, 0) of the last one's size, and waits for it (the GPU), unless
    /// none was published since the last cleared one: a client that keeps drawing the surface (OBS, after Stop or a
    /// retire), or connects later, shows nothing instead of a frozen picture.
    pub fn clear(&mut self, g: &Gpu) {
        if !self.dirty {
            return;
        }
        self.dirty = false;
        let t = g.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("Syphon clear"),
            size: wgpu::Extent3d {
                width: self.w,
                height: self.h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let v = t.create_view(&Default::default());
        let mut e = g.device.create_command_encoder(&Default::default());
        e.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("Syphon clear"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &v,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        g.queue.submit([e.finish()]);
        if let Ok(cb) = self.send(g, &t) {
            cb.waitUntilCompleted();
        }
    }

    /// Stops it, with a client connected after a cleared frame ([`Server::clear`]): OBS keeps drawing the surface.
    pub fn retire(mut self, g: &Gpu) {
        if self.clients() {
            self.clear(g);
        }
    }

    /// Stops it (retired), once its last command buffer ran: that one's completion handler publishes the frame to
    /// the connection manager, which -stop frees (a use after free on Metal's completion thread otherwise).
    fn stop(&mut self) {
        if let Some(cb) = self.last.take() {
            cb.waitUntilCompleted();
        }
        autoreleasepool(|_| unsafe {
            let _: () = msg_send![&*self.obj, stop];
        })
    }

    /// The server's UUID, new with every start.
    pub fn uuid(&self) -> String {
        self.description().uuid()
    }

    /// What a client is made from ([`Client::new`]).
    pub fn description(&self) -> Desc {
        Desc(autoreleasepool(|_| unsafe {
            msg_send![&*self.obj, serverDescription]
        }))
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop()
    }
}

/// `desc`'s name and app name (a server's description, one of a directory's).
pub fn names(desc: &NSDictionary<NSString, AnyObject>) -> Option<(String, String)> {
    let lib = lib().ok()?;
    let s = |k| {
        autoreleasepool(|_| {
            Some(
                desc.objectForKey(k)?
                    .downcast::<NSString>()
                    .ok()?
                    .to_string(),
            )
        })
    };
    Some((s(lib.name)?, s(lib.app)?))
}

/// Asks every Syphon server, ours too, to announce itself again, as a directory does when it starts. Each directory
/// pings the servers it knows for 6 s from such a request (one already pinging ignores it) and retires those that
/// didn't answer: the servers of a process that died (the framework requests at load). A directory posts no announce
/// for a server it knows: OBS's source on a dead server takes a new server of its app and name, not ours again.
pub fn announce_request() {
    autoreleasepool(|_| unsafe {
        NSDistributedNotificationCenter::defaultCenter()
            .postNotificationName_object_userInfo_deliverImmediately(
                ns_string!("info.v002.Syphon.ServerAnnounceRequest"),
                None,
                None,
                true,
            )
    })
}

/// An in-process SyphonMetalClient (the tests' stand-in for OBS): counts the frames it hears of; its image is the
/// server's surface, which it keeps as OBS does.
pub struct Client {
    obj: Retained<AnyObject>,
    n: Arc<AtomicUsize>,
}

unsafe impl Send for Client {}

impl Client {
    /// Connects to the server `desc` describes ([`Server::description`], a directory's).
    pub fn new(g: &Gpu, desc: &NSDictionary<NSString, AnyObject>) -> Result<Client, String> {
        let lib = lib()?;
        let n = Arc::new(AtomicUsize::new(0));
        let m = n.clone();
        // on a queue of Syphon's
        let on = RcBlock::new(move |_: *mut AnyObject| {
            m.fetch_add(1, Relaxed);
        });
        autoreleasepool(|_| unsafe {
            let a: Allocated<AnyObject> = msg_send![lib.client, alloc];
            let c: Option<Retained<AnyObject>> = msg_send![a, initWithServerDescription: desc, device: &*g.mtl,
                options: None::<&NSDictionary<NSString, AnyObject>>, newFrameHandler: &*on];
            let c = c.ok_or("Syphon: client: nil")?;
            let ok: bool = msg_send![&*c, isValid];
            match ok {
                true => Ok(Client { obj: c, n }),
                false => Err("Syphon: client: not connected".into()),
            }
        })
    }

    /// Connected to a live server: false once it retired.
    pub fn valid(&self) -> bool {
        autoreleasepool(|_| unsafe { msg_send![&*self.obj, isValid] })
    }

    /// New-frame calls so far.
    pub fn frames(&self) -> usize {
        self.n.load(Relaxed)
    }

    /// The surface as a texture of the client's device; None before the first frame.
    pub fn image(&self) -> Option<Image> {
        autoreleasepool(|_| unsafe { msg_send![&*self.obj, newFrameImage] })
    }

    /// Disconnects; also when dropped.
    pub fn stop(&self) {
        autoreleasepool(|_| unsafe {
            let _: () = msg_send![&*self.obj, stop];
        })
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.stop()
    }
}

/// What a [`Dir`] posted: a server it didn't know announced itself, or one it knew retired or answered no announce
/// request in time.
pub enum Heard {
    Announce(Desc),
    Retire(Desc),
}

/// This process's SyphonServerDirectory (the framework makes it at load), where OBS's Syphon source finds servers and
/// hears of them: the servers it knows, and what it posts from now on. It hears servers on the main run loop ([`pump`]
/// on the main thread). It posts an announce only for a server it didn't know (a server announcing itself again goes
/// unheard), and retires the servers that answer none of an announce request's pings within 6 s, which a server of a
/// process that died never does.
pub struct Dir {
    obj: Retained<AnyObject>,
    rx: mpsc::Receiver<Heard>,
    /// the notification centre's observers
    obs: [Retained<AnyObject>; 2],
}

impl Dir {
    pub fn new() -> Result<Dir, String> {
        let lib = lib()?;
        let (tx, rx) = mpsc::channel();
        autoreleasepool(|_| unsafe {
            let obj: Retained<AnyObject> = msg_send![lib.dir, sharedDirectory];
            let nc = NSNotificationCenter::defaultCenter();
            let obs = [(lib.announced, true), (lib.retired, false)].map(|(name, ann)| {
                let tx = tx.clone();
                // on the thread that posts: the main one, or the directory's queue for a retire after pings
                let b = RcBlock::new(move |n: NonNull<NSNotification>| {
                    let d: Option<Retained<NSDictionary<NSString, AnyObject>>> =
                        msg_send![n.as_ref(), userInfo];
                    if let Some(d) = d.map(Desc) {
                        let _ = tx.send(if ann { Heard::Announce(d) } else { Heard::Retire(d) });
                    }
                });
                let o: Retained<AnyObject> = msg_send![&*nc, addObserverForName: name, object: &*obj,
                    queue: None::<&AnyObject>, usingBlock: &*b];
                o
            });
            Ok(Dir { obj, rx, obs })
        })
    }

    /// The servers it knows.
    pub fn servers(&self) -> Vec<Desc> {
        autoreleasepool(|_| {
            let a: Retained<NSArray<NSDictionary<NSString, AnyObject>>> =
                unsafe { msg_send![&*self.obj, servers] };
            a.iter().map(Desc).collect()
        })
    }

    /// The servers it knows named `name` of app `app` (empty: any), in the order it heard of them: what OBS's source
    /// takes the first of.
    pub fn matching(&self, name: &str, app: &str) -> Vec<Desc> {
        autoreleasepool(|_| {
            let (n, a) = (NSString::from_str(name), NSString::from_str(app));
            let v: Retained<NSArray<NSDictionary<NSString, AnyObject>>> =
                unsafe { msg_send![&*self.obj, serversMatchingName: &*n, appName: &*a] };
            v.iter().map(Desc).collect()
        })
    }

    /// What it posted since the last call, in order.
    pub fn heard(&self) -> Vec<Heard> {
        self.rx.try_iter().collect()
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        autoreleasepool(|_| {
            let nc = NSNotificationCenter::defaultCenter();
            for o in &self.obs {
                unsafe { nc.removeObserver(o) };
            }
        })
    }
}

/// Runs this thread's run loop for `secs` (a [`Dir`] on the main thread hears servers through the main one).
pub fn pump(secs: f64) {
    CFRunLoop::run_in_mode(unsafe { kCFRunLoopDefaultMode }, secs, false);
}

/// The picture of `t`, a Syphon surface's texture, the right way up (4 bytes per pixel, rows packed, the top one first:
/// the surface holds the bottom one first), copied on wgpu's queue after what was committed to it and waited for, and
/// the pixel format of its IOSurface (0: none; 'BGRA' for a Syphon surface, which OBS's Metal renderer needs).
pub fn read(g: &Gpu, t: &ProtocolObject<dyn MTLTexture>) -> Result<(Vec<u8>, u32), String> {
    let (w, h) = (t.width(), t.height());
    let len = w * h * 4;
    autoreleasepool(|_| unsafe {
        let buf = g
            .mtl
            .newBufferWithLength_options(len, MTLResourceOptions::StorageModeShared)
            .ok_or("no buffer")?;
        let q = g.queue.as_hal::<Mtl>().ok_or("not a Metal queue")?;
        let cb = q.as_raw().commandBuffer().ok_or("no command buffer")?;
        let b = cb.blitCommandEncoder().ok_or("no blit encoder")?;
        b.copyFromTexture_sourceSlice_sourceLevel_sourceOrigin_sourceSize_toBuffer_destinationOffset_destinationBytesPerRow_destinationBytesPerImage(
            t,
            0,
            0,
            MTLOrigin { x: 0, y: 0, z: 0 },
            MTLSize {
                width: w,
                height: h,
                depth: 1,
            },
            &buf,
            0,
            w * 4,
            len,
        );
        b.endEncoding();
        cb.commit();
        cb.waitUntilCompleted();
        let px = std::slice::from_raw_parts(buf.contents().as_ptr() as *const u8, len);
        let px = px.chunks_exact(w * 4).rev().flatten().copied().collect();
        Ok((px, t.iosurface().map_or(0, |s| s.pixel_format())))
    })
}

#[cfg(test)]
mod tests;
