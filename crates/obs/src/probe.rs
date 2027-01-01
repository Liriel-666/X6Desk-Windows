//! Debug builds on macOS: the release probe (OpenGL, `X5_OBS_PROBE=1` in OBS's environment; tests/e2e.rs sets it). A
//! replaced frame's `done` waits for OBS's GL fence behind its last draws ([`crate::Gfx::hold`]); this checks that from
//! outside the release path. At each supersede it puts a fence of its own just before the release fence, reads it at
//! every OBS tick without waiting, and compares the tick it first read signalled with the tick at which the receive
//! thread sent that frame's `done` (`St::sent`). Sent before that means OBS's GPU may still have sampled the surface
//! the app then rewrites. It also counts the fences not signalled at the tick after the supersede: frames a release one
//! tick later (no fence) would have handed back too early. Every 5 s it logs both. The release build has none of it.
use crate::{
    St,
    ffi::{GS_DEVICE_OPENGL, LOG_INFO, LOG_WARNING},
    log,
    mac::{GL_SYNC_GPU_COMMANDS_COMPLETE, GL_TIMEOUT_EXPIRED, GL_WAIT_FAILED, GLsync, Gl},
};
use std::{collections::VecDeque, ffi::c_int, mem, ptr};

/// A replaced frame: its buffer and epoch, the tick it was replaced at, its fence (null once read signalled) and the
/// tick that read was at.
struct Rep {
    buf: u32,
    ep: u64,
    tick: u64,
    f: GLsync,
    sig: Option<u64>,
}

pub struct Probe {
    gl: Gl,
    reps: VecDeque<Rep>,
    /// since `t0`: `done`s sent before their fence signalled, `done`s checked, fences that failed, fences not signalled
    /// at the tick after their supersede
    busy: u32,
    read: u32,
    failed: u32,
    late: u32,
    t0: u64,
}

// in `Gfx`: OBS's graphics thread, a screenshot's render (graphics context held) and destroy
unsafe impl Send for Probe {}

impl Probe {
    /// On OpenGL with its fences and `X5_OBS_PROBE=1`.
    pub fn new(dev: c_int, gl: Option<Gl>, now: u64) -> Option<Probe> {
        if std::env::var_os("X5_OBS_PROBE").is_none_or(|v| v != "1") {
            return None;
        }
        let Some(gl) = gl.filter(|_| dev == GS_DEVICE_OPENGL) else {
            log(
                LOG_INFO,
                &format!("release probe: off on device type {dev} (OpenGL with its fences only)"),
            );
            return None;
        };
        log(LOG_INFO, "release probe: on (debug build, X5_OBS_PROBE=1)");
        Some(Probe {
            gl,
            reps: VecDeque::new(),
            busy: 0,
            read: 0,
            failed: 0,
            late: 0,
            t0: now,
        })
    }

    /// At the supersede of `buf` of epoch `ep` at tick `tick`, OBS's graphics context current, before the release
    /// fence: a fence behind every command so far.
    pub unsafe fn fence(&mut self, buf: u32, ep: u64, tick: u64) {
        let f = unsafe { (self.gl.fence)(GL_SYNC_GPU_COMMANDS_COMPLETE, 0) };
        match f.is_null() {
            true => self.failed += 1,
            false => self.reps.push_back(Rep {
                buf,
                ep,
                tick,
                f,
                sig: None,
            }),
        }
    }

    pub fn pending(&self) -> bool {
        !self.reps.is_empty()
    }

    /// At OBS tick `tick`, its graphics context current and after the release fences were read: reads its own, checks
    /// the `done`s sent since the last call (`st.sent`), logs every 5 s.
    pub unsafe fn read(&mut self, tick: u64, st: &mut St, now: u64) {
        for r in self.reps.iter_mut().filter(|r| r.sig.is_none()) {
            match unsafe { (self.gl.wait)(r.f, 0, 0) } {
                GL_TIMEOUT_EXPIRED => continue,
                GL_WAIT_FAILED => self.failed += 1,
                _ => {}
            }
            unsafe { (self.gl.delete)(r.f) };
            (r.f, r.sig) = (ptr::null(), Some(tick));
        }
        // a buffer comes back only after its `done`: the oldest replacement of it is the one this `done` is for
        for (buf, ep, t) in st.sent.as_mut().map(mem::take).unwrap_or_default() {
            let Some(i) = self.reps.iter().position(|r| (r.buf, r.ep) == (buf, ep)) else {
                continue;
            };
            let r = self.reps.remove(i).unwrap();
            self.read += 1;
            self.busy += r.sig.is_none_or(|s| s > t) as u32;
            self.late += r.sig.is_none_or(|s| s > r.tick + 1) as u32;
            if !r.f.is_null() {
                unsafe { (self.gl.delete)(r.f) };
            }
        }
        // the frames of an older selection or connection get no `done`
        let gl = self.gl;
        self.reps.retain(|r| {
            let keep = r.ep == st.epoch;
            if !keep && !r.f.is_null() {
                unsafe { (gl.delete)(r.f) };
            }
            keep
        });
        if now.saturating_sub(self.t0) < 5_000_000_000 {
            return;
        }
        let bad = self.busy + self.failed > 0;
        log(
            if bad { LOG_WARNING } else { LOG_INFO },
            &format!(
                "release probe: {} of {} frames still in use at done time ({} fences failed), {} not done by the \
                 next tick",
                self.busy, self.read, self.failed, self.late
            ),
        );
        (self.busy, self.read, self.failed, self.late, self.t0) = (0, 0, 0, 0, now);
    }

    /// Deletes the fences left, with the graphics context current.
    pub unsafe fn clear(&mut self) {
        for r in self.reps.drain(..).filter(|r| !r.f.is_null()) {
            unsafe { (self.gl.delete)(r.f) };
        }
    }
}
