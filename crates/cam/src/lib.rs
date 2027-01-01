//! The app's camera code without its UI, so the app's screens and a headless host run the same session code: the
//! camera worker (`camera`: the session over USB or Wi-Fi, identity and options, the clock, the album and its
//! thumbnails, the download queue, the camera commands, mounted cards) and the capture worker (`capture`: mode,
//! settings and shutter on that session, from the camera's `/CONF`). Under them: the album's grouping and thumbnail
//! cache (`album`), the download queue (`dl`), mounted cards (`disk`), `/CONF` (`conf`), a recording's files
//! (`work`), the config, cache and video folders (`dirs`), App Nap and idle sleep (`awake`). The commands that change
//! the camera check what they may do in the workers (no delete while recording, `/CONF`'s allowed values, the 5 %
//! battery rule, an explicit start or stop), so every host gets the same guards. Linux and macOS; Windows type-checks
//! (no cards found, the camera clock left alone).

pub mod album;
pub mod awake;
pub mod camera;
pub mod capture;
pub mod conf;
pub mod dirs;
pub mod disk;
pub mod dl;
#[cfg(any(test, feature = "sim"))]
pub mod sim;
pub mod work;

/// The clock the live preview's pictures, the camera clock's offset and the live outputs (PipeWire, OBS) go by, in ns:
/// CLOCK_MONOTONIC on Linux (V4L2's and ALSA's timestamps, OBS's `os_gettime_ns`), CLOCK_UPTIME_RAW on macOS (OBS's
/// `os_gettime_ns`, std's `Instant`); it stops in system sleep there. Windows: below.
#[cfg(unix)]
pub fn mono() -> u64 {
    #[cfg(target_os = "macos")]
    const CLOCK: libc::clockid_t = libc::CLOCK_UPTIME_RAW;
    #[cfg(not(target_os = "macos"))]
    const CLOCK: libc::clockid_t = libc::CLOCK_MONOTONIC;
    let mut t: libc::timespec = unsafe { std::mem::zeroed() };
    // SAFETY: clock_gettime only writes the timespec it is given
    unsafe { libc::clock_gettime(CLOCK, &mut t) };
    t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
}

#[cfg(test)]
mod mono_clock {
    /// The reference clock read independently of `mono`: OBS's `os_gettime_ns` on macOS (CLOCK_UPTIME_RAW through
    /// `clock_gettime_nsec_np`, hand-declared: libc has only the constant), CLOCK_MONOTONIC on Linux; on Windows
    /// QueryPerformanceCounter × 10⁹ / its frequency in 128 bits, which libobs's `util_mul_div64` gives too (the same
    /// clock behind std's `Instant` has an origin std hides).
    fn reference() -> u64 {
        #[cfg(target_os = "macos")]
        {
            unsafe extern "C" {
                fn clock_gettime_nsec_np(clock: libc::clockid_t) -> u64;
            }
            unsafe { clock_gettime_nsec_np(libc::CLOCK_UPTIME_RAW) }
        }
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Performance::*;
            let (mut c, mut f) = (0, 0);
            unsafe {
                QueryPerformanceFrequency(&mut f);
                QueryPerformanceCounter(&mut c);
            }
            (c as u128 * 1_000_000_000 / f as u128) as u64
        }
        #[cfg(target_os = "linux")]
        {
            let mut t: libc::timespec = unsafe { std::mem::zeroed() };
            unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut t) };
            t.tv_sec as u64 * 1_000_000_000 + t.tv_nsec as u64
        }
    }

    #[test]
    fn mono_clock() {
        for _ in 0..1000 {
            let (a, m, b) = (reference(), super::mono(), reference());
            assert!(a <= m && m <= b, "{a} <= {m} <= {b}");
        }
    }

    /// The scaling to ns: exact at a frequency that doesn't divide 10⁹, after years, at a TSC's rate.
    #[cfg(windows)]
    #[test]
    fn scale() {
        for f in [10_000_000, 3_579_545, 24_000_000, 3_600_000_000] {
            for c in [
                0,
                1,
                f - 1,
                f,
                86_400 * f + 7,
                10 * 365 * 86_400 * f + f / 3,
            ] {
                let want = (c as u128 * 1_000_000_000 / f as u128) as u64;
                assert_eq!(super::ns(c, f), want, "{c} at {f} Hz");
            }
        }
    }
}

/// On Windows QueryPerformanceCounter in ns, the clock of OBS's `os_gettime_ns` and of std's `Instant`: it counts from
/// the system's start, so a time taken before this process's first call still subtracts.
#[cfg(windows)]
pub fn mono() -> u64 {
    use std::sync::OnceLock;
    use windows_sys::Win32::System::Performance::{
        QueryPerformanceCounter, QueryPerformanceFrequency,
    };
    static F: OnceLock<u64> = OnceLock::new();
    let f = *F.get_or_init(|| {
        let mut f = 0;
        // SAFETY: it only writes `f`; it never fails (Windows XP on), nor gives 0
        unsafe { QueryPerformanceFrequency(&mut f) };
        f.max(1) as u64
    });
    let mut c = 0;
    // SAFETY: it only writes `c`
    unsafe { QueryPerformanceCounter(&mut c) };
    ns(c as u64, f)
}

/// `c` ticks at `f` Hz in ns, rounded down. The whole seconds apart: their product with 10⁹ overflows only after 584
/// years, `c`'s own at 10 MHz after half an hour.
#[cfg(windows)]
fn ns(c: u64, f: u64) -> u64 {
    const S: u64 = 1_000_000_000;
    c / f * S + c % f * S / f
}
