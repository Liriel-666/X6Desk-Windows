//! This computer's Wi-Fi: joins the camera's access point and goes back to the network before. Linux asks
//! NetworkManager, macOS CoreWLAN; elsewhere the user joins it ([`CAN`]).
//!
//! Internet traffic stays off the camera's network, which has none: NetworkManager's profile takes no default route;
//! on macOS a connection above Wi-Fi in the service order (Ethernet) keeps it.

use std::{
    fmt,
    net::{Ipv4Addr, SocketAddr, TcpStream},
    thread,
    time::{Duration, Instant},
};

/// Whether this system joins a network for us.
pub const CAN: bool = cfg!(any(target_os = "linux", target_os = "macos"));

/// The camera's address on its own network.
pub const CAMERA: Ipv4Addr = Ipv4Addr::new(192, 168, 42, 1);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// No Wi-Fi adapter, or Wi-Fi is off.
    Off,
    /// No scan saw the network.
    NotFound,
    /// Joined, but the camera isn't reachable: no address, or macOS's Local Network permission is missing.
    Unreachable,
    /// The system could not join it.
    Failed,
    /// macOS: no Location permission, without which the system keeps the networks' names from the app.
    Location,
    Unsupported,
    /// NetworkManager's or CoreWLAN's own words.
    Os(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Off => f.write_str("Wi-Fi is off or there is no adapter"),
            Error::NotFound => f.write_str("the camera's network isn't in range"),
            Error::Unreachable => f.write_str("the camera isn't reachable on its network"),
            Error::Failed => f.write_str("the system could not join the camera's network"),
            Error::Location => f.write_str("no permission to see the names of Wi-Fi networks"),
            Error::Unsupported => f.write_str("joining a network isn't supported on this system"),
            Error::Os(s) => f.write_str(s),
        }
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// Takes this computer to a network and back: the system ([`system`]), or a test's stand-in. Calls block.
pub trait Wlan: Send {
    /// Has the user allow what this system wants for a join, waiting up to `t` for the answer. At once where that is
    /// nothing, or answered before.
    fn allowed(&mut self, _t: Duration) -> Result<()> {
        Ok(())
    }
    /// Joins the camera's network within `t` and returns once the camera is reachable there. On an error this computer
    /// is back on (or on its way to) the network before.
    fn join(&mut self, ssid: &str, password: &str, t: Duration) -> Result<()>;
    /// Back to the network before the join; nothing without one.
    fn leave(&mut self) -> Result<()>;
}

/// This computer's Wi-Fi.
pub fn system() -> Box<dyn Wlan> {
    #[cfg(target_os = "linux")]
    return Box::new(nm::Nm::default());
    #[cfg(target_os = "macos")]
    return Box::new(mac::Mac::default());
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    none()
}

/// Joins nothing.
pub fn none() -> Box<dyn Wlan> {
    struct No;
    impl Wlan for No {
        fn join(&mut self, _: &str, _: &str, _: Duration) -> Result<()> {
            Err(Error::Unsupported)
        }
        fn leave(&mut self) -> Result<()> {
            Ok(())
        }
    }
    Box::new(No)
}

/// Waits until `a` (the camera's web server) takes a connection. macOS refuses every one while its question about the
/// local network is open, the first time.
#[cfg_attr(not(any(target_os = "linux", target_os = "macos")), allow(dead_code))]
fn reach(a: SocketAddr, end: Instant) -> Result<()> {
    loop {
        if TcpStream::connect_timeout(&a, Duration::from_secs(2)).is_ok() {
            return Ok(());
        }
        if Instant::now() >= end {
            return Err(Error::Unreachable);
        }
        thread::sleep(Duration::from_millis(300))
    }
}

#[cfg(target_os = "linux")]
mod nm {
    use super::*;
    use dbus::{
        Path,
        arg::{PropMap, RefArg, Variant},
        blocking::{Connection, Proxy, stdintf::org_freedesktop_dbus::Properties},
    };
    use std::collections::HashMap;

    const NM: &str = "org.freedesktop.NetworkManager";
    const DEV: &str = "org.freedesktop.NetworkManager.Device";
    const WIFI: &str = "org.freedesktop.NetworkManager.Device.Wireless";
    const AP: &str = "org.freedesktop.NetworkManager.AccessPoint";
    const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
    const T: Duration = Duration::from_secs(10);

    /// `c` stays open while joined: the activation is bound to it, so NetworkManager ends it, and goes back to a
    /// network of the user's, also when this process dies.
    struct On {
        c: Connection,
        dev: Path<'static>,
        active: Path<'static>,
        /// the profile the adapter was on
        was: Option<Path<'static>>,
    }

    #[derive(Default)]
    pub struct Nm(Option<On>);

    fn os(e: dbus::Error) -> Error {
        match e.name() {
            Some(
                "org.freedesktop.DBus.Error.ServiceUnknown"
                | "org.freedesktop.DBus.Error.NameHasNoOwner",
            ) => Error::Unsupported,
            _ => Error::Os(format!("NetworkManager: {}", e.message().unwrap_or("?"))),
        }
    }

    fn at<'a>(c: &'a Connection, p: &Path<'static>) -> Proxy<'a, &'a Connection> {
        c.with_proxy(NM, p.clone(), T)
    }

    fn root() -> Path<'static> {
        Path::from("/org/freedesktop/NetworkManager")
    }

    /// The profile an adapter is on.
    fn profile(c: &Connection, dev: &Path<'static>) -> Result<Option<Path<'static>>> {
        let a: Path = at(c, dev).get(DEV, "ActiveConnection").map_err(os)?;
        if &*a == "/" {
            return Ok(None);
        }
        at(c, &a).get(ACTIVE, "Connection").map(Some).map_err(os)
    }

    /// The Wi-Fi adapter to use: one that is on no network, else the first.
    pub(super) fn adapter(c: &Connection) -> Result<Path<'static>> {
        let nm = root();
        let on: bool = at(c, &nm).get(NM, "WirelessEnabled").map_err(os)?;
        let (all,): (Vec<Path<'static>>,) =
            at(c, &nm).method_call(NM, "GetDevices", ()).map_err(os)?;
        let mut v = vec![];
        for d in all {
            let p = at(c, &d);
            let kind: u32 = p.get(DEV, "DeviceType").map_err(os)?;
            let state: u32 = p.get(DEV, "State").map_err(os)?;
            // Wi-Fi; managed and available
            if kind == 2 && state >= 30 {
                v.push((state == 100, d))
            }
        }
        v.sort_by_key(|x| x.0);
        match v.into_iter().next() {
            Some((_, d)) if on => Ok(d),
            _ => Err(Error::Off),
        }
    }

    /// The access point named `ssid`, scanning until one shows up.
    pub(super) fn find(
        c: &Connection,
        dev: &Path<'static>,
        ssid: &str,
        end: Instant,
    ) -> Result<Path<'static>> {
        loop {
            let ask = vec![ssid.as_bytes().to_vec()];
            let o = PropMap::from([(
                "ssids".to_string(),
                Variant(Box::new(ask) as Box<dyn RefArg>),
            )]);
            // refused right after another scan: the next round asks again
            let _: std::result::Result<(), _> = at(c, dev).method_call(WIFI, "RequestScan", (o,));
            let round = Instant::now() + Duration::from_secs(4);
            while Instant::now() < round {
                let (v,): (Vec<Path<'static>>,) = at(c, dev)
                    .method_call(WIFI, "GetAllAccessPoints", ())
                    .map_err(os)?;
                for a in v {
                    // one gone meanwhile is no error
                    let s: std::result::Result<Vec<u8>, _> = at(c, &a).get(AP, "Ssid");
                    if s.is_ok_and(|s| s == ssid.as_bytes()) {
                        return Ok(a);
                    }
                }
                thread::sleep(Duration::from_millis(250))
            }
            if Instant::now() >= end {
                return Err(Error::NotFound);
            }
        }
    }

    /// The profile for the camera's network: this session's only (`AddAndActivateConnection2`'s `volatile`), never a
    /// default route or name server.
    pub(super) fn settings(ssid: &str, password: &str) -> HashMap<&'static str, PropMap> {
        fn m<const N: usize>(v: [(&str, Box<dyn RefArg>); N]) -> PropMap {
            v.into_iter()
                .map(|(k, x)| (k.to_string(), Variant(x)))
                .collect()
        }
        let s = |s: &str| Box::new(s.to_string()) as Box<dyn RefArg>;
        HashMap::from([
            (
                "connection",
                m([
                    ("id", s(ssid)),
                    ("type", s("802-11-wireless")),
                    ("autoconnect", Box::new(false)),
                ]),
            ),
            (
                "802-11-wireless",
                m([
                    ("ssid", Box::new(ssid.as_bytes().to_vec())),
                    ("mode", s("infrastructure")),
                ]),
            ),
            (
                "802-11-wireless-security",
                m([("key-mgmt", s("wpa-psk")), ("psk", s(password))]),
            ),
            (
                "ipv4",
                m([
                    ("method", s("auto")),
                    ("never-default", Box::new(true)),
                    ("ignore-auto-dns", Box::new(true)),
                ]),
            ),
            ("ipv6", m([("method", s("ignore"))])),
        ])
    }

    impl Nm {
        fn wait(&self, end: Instant) -> Result<()> {
            let Some(o) = &self.0 else {
                return Err(Error::Failed);
            };
            loop {
                // 2: activated; 4, or gone from the bus: it failed
                match at(&o.c, &o.active).get::<u32>(ACTIVE, "State") {
                    Ok(2) => return reach((CAMERA, 80).into(), end),
                    Ok(4) | Err(_) => return Err(Error::Failed),
                    Ok(_) if Instant::now() >= end => return Err(Error::Failed),
                    Ok(_) => thread::sleep(Duration::from_millis(200)),
                }
            }
        }
    }

    impl Wlan for Nm {
        fn join(&mut self, ssid: &str, password: &str, t: Duration) -> Result<()> {
            self.leave()?;
            let end = Instant::now() + t;
            let c = Connection::new_system().map_err(os)?;
            let dev = adapter(&c)?;
            let was = profile(&c, &dev)?;
            let ap = find(&c, &dev, ssid, end)?;
            let s = |s: &str| Variant(Box::new(s.to_string()) as Box<dyn RefArg>);
            let how = PropMap::from([
                ("persist".to_string(), s("volatile")),
                ("bind-activation".to_string(), s("dbus-client")),
            ]);
            let (_, active, _): (Path<'static>, Path<'static>, PropMap) = at(&c, &root())
                .method_call(
                    NM,
                    "AddAndActivateConnection2",
                    (settings(ssid, password), &dev, ap, how),
                )
                .map_err(os)?;
            self.0 = Some(On {
                c,
                dev,
                active,
                was,
            });
            self.wait(end).inspect_err(|_| drop(self.leave()))
        }

        fn leave(&mut self) -> Result<()> {
            let Some(o) = self.0.take() else {
                return Ok(());
            };
            // the camera's network may be gone already, and NetworkManager back on the user's
            if o.was.is_some() && profile(&o.c, &o.dev)? == o.was {
                return Ok(());
            }
            let nm = root();
            let p = at(&o.c, &nm);
            match o.was {
                Some(w) => {
                    let r: std::result::Result<(Path,), _> =
                        p.method_call(NM, "ActivateConnection", (w, &o.dev, Path::from("/")));
                    r.map(drop).map_err(os)
                }
                None => p
                    .method_call(NM, "DeactivateConnection", (&o.active,))
                    .map_err(os),
            }
        }
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use dispatch2::DispatchQueue;
    use objc2::{
        class, msg_send,
        rc::{Retained, autoreleasepool},
        runtime::AnyObject,
    };
    use objc2_foundation::{NSError, NSString};
    use std::{ffi::CStr, sync::mpsc};

    #[link(name = "CoreWLAN", kind = "framework")]
    unsafe extern "C" {}
    #[link(name = "CoreLocation", kind = "framework")]
    unsafe extern "C" {}

    thread_local! {
        /// The main thread's: macOS's question needs its run loop, and closes with the manager that asked.
        static LOCATION: Retained<AnyObject> =
            // SAFETY: CoreLocation's documented class
            unsafe { msg_send![class!(CLLocationManager), new] };
    }

    /// Whether the app may use the location (CLAuthorizationStatus); `ask`: asks the user, unless they answered before.
    /// `None`: the main thread is busy.
    fn location(ask: bool) -> Option<i32> {
        let (tx, rx) = mpsc::channel();
        DispatchQueue::main().exec_async(move || {
            // SAFETY: CoreLocation's documented selectors, with their types, on the thread the manager was made on
            let s: i32 = LOCATION.with(|m| unsafe {
                if ask {
                    let _: () = msg_send![&**m, requestWhenInUseAuthorization];
                }
                msg_send![&**m, authorizationStatus]
            });
            let _ = tx.send(s);
        });
        rx.recv_timeout(Duration::from_secs(2)).ok()
    }

    /// Joined: whether Wi-Fi was on before.
    #[derive(Default)]
    pub struct Mac(Option<bool>);

    fn os(e: Retained<NSError>) -> Error {
        Error::Os(format!(
            "Wi-Fi: {} ({})",
            e.localizedDescription(),
            e.code()
        ))
    }

    fn interface() -> Result<Retained<AnyObject>> {
        // SAFETY: CoreWLAN's documented classes and selectors, with their types
        let i: Option<Retained<AnyObject>> = unsafe {
            let c: Retained<AnyObject> = msg_send![class!(CWWiFiClient), sharedWiFiClient];
            msg_send![&*c, interface]
        };
        i.ok_or(Error::Off)
    }

    fn power(i: &AnyObject, on: bool) -> Result<()> {
        // SAFETY: as above
        let r: std::result::Result<(), Retained<NSError>> =
            unsafe { msg_send![i, setPower: on, error: _] };
        r.map_err(os)
    }

    /// The interface `name` has an address on the camera's network.
    fn addressed(name: &str) -> bool {
        let mut all = std::ptr::null_mut();
        // SAFETY: getifaddrs' list, read before freeifaddrs; an entry's address is read as IPv4 only if it says so
        unsafe {
            if libc::getifaddrs(&mut all) != 0 {
                return false;
            }
            let (mut p, mut hit) = (all, false);
            while let Some(a) = p.as_ref() {
                if !a.ifa_addr.is_null()
                    && (*a.ifa_addr).sa_family as i32 == libc::AF_INET
                    && CStr::from_ptr(a.ifa_name).to_str() == Ok(name)
                {
                    let s = &*(a.ifa_addr as *const libc::sockaddr_in);
                    let ip = Ipv4Addr::from(u32::from_be(s.sin_addr.s_addr));
                    hit |= ip.octets()[..3] == CAMERA.octets()[..3];
                }
                p = a.ifa_next
            }
            libc::freeifaddrs(all);
            hit
        }
    }

    impl Mac {
        fn enter(&mut self, ssid: &str, password: &str, end: Instant) -> Result<()> {
            let i = interface()?;
            let (ssid, password) = (NSString::from_str(ssid), NSString::from_str(password));
            // SAFETY: as above
            let was: bool = unsafe { msg_send![&*i, powerOn] };
            if !was {
                power(&i, true)?;
                self.0 = Some(was)
            }
            let net = loop {
                // a scan fails now and then (busy, the radio just on): the next one tells
                let r: std::result::Result<Retained<AnyObject>, Retained<NSError>> =
                    unsafe { msg_send![&*i, scanForNetworksWithName: &*ssid, error: _] };
                let hit = r.ok().and_then(|s| {
                    let n: Option<Retained<AnyObject>> = unsafe { msg_send![&*s, anyObject] };
                    n
                });
                match hit {
                    Some(n) => break n,
                    None if Instant::now() >= end => return Err(Error::NotFound),
                    None => thread::sleep(Duration::from_millis(500)),
                }
            };
            // without the Location permission macOS leaves the name out and then can't join the network
            // (-3900, "tmpErr")
            let named: Option<Retained<NSString>> = unsafe { msg_send![&*net, ssid] };
            if named.is_none() {
                return Err(Error::Location);
            }
            // from here on the network before is gone
            self.0 = Some(was);
            let r: std::result::Result<(), Retained<NSError>> = unsafe {
                msg_send![&*i, associateToNetwork: &*net, password: &*password, error: _]
            };
            r.map_err(os)?;
            let name: Option<Retained<NSString>> = unsafe { msg_send![&*i, interfaceName] };
            let name = name.map(|n| n.to_string()).unwrap_or_default();
            while !addressed(&name) {
                if Instant::now() >= end {
                    return Err(Error::Unreachable);
                }
                thread::sleep(Duration::from_millis(200))
            }
            reach((CAMERA, 80).into(), end)
        }
    }

    impl Wlan for Mac {
        fn allowed(&mut self, t: Duration) -> Result<()> {
            let (end, mut ask) = (Instant::now() + t, true);
            loop {
                match location(ask) {
                    Some(3 | 4) => return Ok(()),
                    // restricted or refused, or Location Services are off
                    Some(1 | 2) => return Err(Error::Location),
                    // the question is open
                    Some(_) => ask = false,
                    None => {}
                }
                if Instant::now() >= end {
                    return Err(Error::Location);
                }
                thread::sleep(Duration::from_millis(300))
            }
        }

        fn join(&mut self, ssid: &str, password: &str, t: Duration) -> Result<()> {
            self.leave()?;
            autoreleasepool(|_| self.enter(ssid, password, Instant::now() + t))
                .inspect_err(|_| drop(self.leave()))
        }

        /// macOS's own choice brings the network before back: Wi-Fi off and on joins a known one again.
        fn leave(&mut self) -> Result<()> {
            let Some(was) = self.0.take() else {
                return Ok(());
            };
            autoreleasepool(|_| {
                let i = interface()?;
                power(&i, false)?;
                match was {
                    true => power(&i, true),
                    false => Ok(()),
                }
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    /// Reachable once something listens, given up at the deadline.
    #[test]
    fn reachable() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let a = l.local_addr().unwrap();
        assert_eq!(reach(a, Instant::now()), Ok(()));
        drop(l);
        let t = Instant::now();
        let r = reach(a, t + Duration::from_millis(500));
        assert_eq!(r, Err(Error::Unreachable));
        assert!(t.elapsed() >= Duration::from_millis(500));
    }

    #[test]
    fn joins_nothing() {
        let mut n = none();
        let r = n.join("X5 SIM001.OSC", "88888888", Duration::from_secs(1));
        assert_eq!(r, Err(Error::Unsupported));
        assert_eq!(n.leave(), Ok(()));
    }

    /// The profile takes no route or name server from the camera's network and connects only when asked.
    #[test]
    #[cfg(target_os = "linux")]
    fn profile() {
        use dbus::arg::RefArg;
        let s = nm::settings("X5 SIM001.OSC", "88888888");
        let int = |a: &str, k: &str| s[a][k].0.as_i64();
        assert_eq!(int("ipv4", "never-default"), Some(1));
        assert_eq!(int("ipv4", "ignore-auto-dns"), Some(1));
        assert_eq!(int("connection", "autoconnect"), Some(0));
        assert_eq!(
            s["802-11-wireless-security"]["psk"].0.as_str(),
            Some("88888888")
        );
    }

    /// This machine's NetworkManager, asked and scanned with, nothing joined: `X5_SSID` names a network in range.
    #[test]
    #[ignore]
    #[cfg(target_os = "linux")]
    fn finds() {
        let c = dbus::blocking::Connection::new_system().unwrap();
        let d = nm::adapter(&c).unwrap();
        let ssid = std::env::var("X5_SSID").unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        println!("{d}: {}", nm::find(&c, &d, &ssid, end).unwrap());
        let no = nm::find(&c, &d, "no such network", Instant::now());
        assert_eq!(no, Err(Error::NotFound));
    }
}
