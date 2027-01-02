//! The takeover's host side: x5desk's window asks a host to yield the endpoint (`x5desk/yield`, on one of the host's
//! own connections; a front answers its client's itself), or only looks what hosts (`x5desk/look`: its kind and
//! whether it holds the camera). A window's host refuses ("x5desk's window already hosts").
//! An idle host, or one asked with `force`, yields: every call refused from then on, the answer first, then a camera
//! write in flight waited for ([`ACT`]), with `force` its renders cancelled ([`TOOK`]) and its recording stopped, and
//! its serving ended (its front shuts it down and elects again, which makes it the window's proxy). A busy one (renders
//! unfinished, a recording it started, a timed start under way, a delete running) keeps a wait for the first asker
//! ([`Lease`], renewed by each ask of its token; another window is refused): new renders and recordings refused
//! meanwhile, and the camera lent once if the window wants it and the host neither records (nor starts a timed
//! recording) nor deletes: a camera write in flight waited for, its session closed (a running download stopped back
//! into its queue with its `.part`), camera calls refused. A wait counts from the host's answer; one no ask renews
//! lapses ([`crate::host::LEASE`]): the camera this host's again. Without `force` a yield never cancels work.

use super::*;
// what a window's host answers; what another window gets while one waits (or the host yields to it)
use crate::endpoint::{ANOTHER, WINDOW};
use crate::host::{ACT, Kind as HostKind, LEASE, LEASED, LENT, Lease, RETRY, TOOK};

/// `x5desk/yield`'s arguments (`endpoint::Ask`).
#[derive(Deserialize, Default)]
pub(super) struct YieldArgs {
    #[serde(default)]
    force: bool,
    #[serde(default)]
    want_camera: bool,
    #[serde(default)]
    token: String,
}

/// What a yield came to, decided under the host's locks.
enum Said {
    Refused(&'static str),
    /// it yields (`again`: it said so to this window before)
    Yield {
        again: bool,
    },
    /// its jobs first: the busy answer's renders, recording, delete and timed start; whether it lent the camera
    /// already, whether this window's wait just began
    Busy {
        renders: Vec<Value>,
        rec: Option<Value>,
        deleting: bool,
        timed: bool,
        lent: bool,
        first: bool,
    },
}

impl Conn {
    /// Answers x5desk's window's look (`x5desk/look`, [`crate::endpoint::LOOK`]) without yielding anything: whose host
    /// this is (`kind`: `window`, `headless`) and whether it holds the camera (`camera`: a session, or one opening).
    pub(super) fn look(&self) -> Value {
        let sh = &self.host.sh;
        let kind = match sh.kind {
            HostKind::Window => "window",
            HostKind::Headless => "headless",
        };
        let camera = sh.st.lock().unwrap().info.conn != Link::Off;
        json!({ "kind": kind, "camera": camera })
    }

    /// Answers x5desk's window's yield ([`YieldArgs`]): `refused`, `busy` or `yielding` (module doc).
    pub(super) async fn give(&self, a: YieldArgs) -> Value {
        let sh = &self.host.sh;
        // a wait that lapsed ends first (the timer's every 250 ms may not have come yet)
        sh.lapse();
        match self.decide(&a) {
            Said::Refused(why) => json!({ "state": "refused", "why": why }),
            Said::Yield { again } => {
                if !again {
                    self.yields(a.force)
                }
                let (downloads, camera) = {
                    let q = sh.q.lock().unwrap();
                    let n = (q.v.iter())
                        .filter(|d| matches!(d.st, dl::St::Running | dl::St::Queued))
                        .filter(|d| dl::local(&d.uri).is_none())
                        .count();
                    (n, sh.st.lock().unwrap().info.conn != Link::Off)
                };
                json!({ "state": "yielding", "stops": { "downloads": downloads, "camera": camera } })
            }
            Said::Busy {
                renders,
                rec,
                deleting,
                timed,
                lent,
                first,
            } => {
                if first {
                    let mut w = vec![];
                    if !renders.is_empty() {
                        w.push(format!("{} renders", renders.len()))
                    }
                    if rec.is_some() {
                        w.push("its recording".into())
                    }
                    if deleting {
                        w.push("a delete".into())
                    }
                    if timed {
                        w.push("a timed recording's start".into())
                    }
                    sh.log.line(&format!(
                        "x5desk's window waits to take over once this host's jobs end ({}): new renders and \
                         recordings refused meanwhile",
                        w.join(", ")
                    ))
                }
                if a.want_camera && !lent && rec.is_none() && !deleting && !timed {
                    self.lend(&a.token).await
                }
                // the wait counts from this answer: a lend waited for a camera write and the session's close
                if let Some(l) = sh.lease.lock().unwrap().as_mut()
                    && l.token == a.token
                {
                    l.until = Instant::now() + LEASE
                }
                let lent = sh.leased().is_some_and(|l| l.lent);
                json!({
                    "state": "busy",
                    "renders": renders,
                    "recording": rec,
                    "deleting": deleting,
                    "timed": timed,
                    "camera": if lent { "lent" } else { "kept" },
                    "retry_s": RETRY.as_secs_f64(),
                })
            }
        }
    }

    /// The yield decided under `jobs` (renders reserve under it), `st` (recordings, timed starts and deletes begin
    /// under it) and the lease: whatever begins after it said it yields sees `yielding` and is refused.
    fn decide(&self, a: &YieldArgs) -> Said {
        let sh = &self.host.sh;
        if sh.kind == HostKind::Window {
            return Said::Refused(WINDOW);
        }
        let now = Instant::now();
        let jobs = sh.jobs.lock().unwrap();
        let s = sh.st.lock().unwrap();
        let mut lease = sh.lease.lock().unwrap();
        let yielding = sh.yielding.load(Relaxed);
        let live = (lease.clone()).filter(|l| l.until > now || yielding);
        if live.as_ref().is_some_and(|l| l.token != a.token) {
            return Said::Refused(ANOTHER);
        }
        // this window's camera lent stays lent, also past the wait's end until it is ended
        let (lent, had) = (lease.as_ref())
            .filter(|l| l.token == a.token)
            .map_or((false, false), |l| (l.lent, l.had));
        // kept while it yields too: this window's ask again says yielding, another's is refused
        *lease = Some(Lease {
            token: a.token.clone(),
            until: now + LEASE,
            lent,
            had,
        });
        let renders: Vec<Value> = (0..jobs.r.v.len())
            .map(|i| (i, jobs.r.prog(i)))
            .filter(|(_, p)| !p.finished())
            .map(|(i, p)| {
                let x = match p.total {
                    0 => 0.0,
                    t => (p.done as f64 / t as f64).min(1.0),
                };
                json!({ "job": jobs.r.v[i].h, "kind": jobs.r.v[i].kind.name(), "progress": x })
            })
            .collect();
        let rec = s.rec.as_ref().map(|r| {
            json!({
                "since_s": r.at.elapsed().as_secs_f64(),
                "until_s": r.left().map(|d| d.as_secs_f64()),
            })
        });
        let (deleting, timed) = (s.deleting.is_some(), sh.timed.load(Relaxed));
        let busy = !renders.is_empty()
            || sh.rendering.load(Relaxed) > 0
            || rec.is_some()
            || deleting
            || timed;
        if yielding || !busy || a.force {
            sh.yielding.store(true, Relaxed);
            return Said::Yield { again: yielding };
        }
        Said::Busy {
            renders,
            rec,
            deleting,
            timed,
            lent,
            first: live.is_none(),
        }
    }

    /// The host yields (once): with `force` its renders cancelled now ([`TOOK`]); after the answer went out, a camera
    /// write in flight waited for ([`ACT`]; none begins any more), with `force` its recording stopped, then its serving
    /// ended: its front shuts it down and elects again.
    fn yields(&self, force: bool) {
        let h = self.host.clone();
        if force {
            let _ = h.sh.why.set(TOOK);
            h.sh.sweep();
        }
        h.sh.log.line(match force {
            true => "yields to x5desk's window, which took over: renders cancelled, its recording stopped",
            false => "yields to x5desk's window",
        });
        tokio::spawn(async move {
            // the answer first
            tokio::time::sleep(Duration::from_millis(50)).await;
            let g = tokio::time::timeout(ACT, h.sh.act.lock()).await;
            if force && h.sh.st.lock().unwrap().rec.is_some() {
                let h2 = h.clone();
                let _ = tokio::task::spawn_blocking(move || h2.stop_own()).await;
            }
            h.sh.ct.cancel();
            drop(g)
        });
    }

    /// Lends x5desk's window the camera, waiting up to [`ACT`] for a camera write in flight (none: lent at a later
    /// ask): still the window's wait (`token`), and still no recording, timed start or delete of this host's, the
    /// camera's session closed (up to 5 s; a running download stopped back into the queue, its `.part` kept) and camera
    /// calls refused ([`LENT`]) until the host yields or the wait lapses.
    async fn lend(&self, token: &str) {
        let sh = &self.host.sh;
        let Ok(g) = tokio::time::timeout(ACT, sh.act.lock()).await else {
            return;
        };
        let conn = {
            let s = sh.st.lock().unwrap();
            let free = s.rec.is_none() && s.deleting.is_none() && !sh.timed.load(Relaxed);
            free.then_some(s.info.conn)
        };
        let lent = {
            let mut l = sh.lease.lock().unwrap();
            match (l.as_mut(), conn) {
                // renewed: the session's close below must not see the wait lapse
                (Some(x), Some(c)) if x.token == token && !x.lent && !sh.yielding.load(Relaxed) => {
                    (x.lent, x.had, x.until) = (true, c != Link::Off, Instant::now() + LEASE);
                    true
                }
                _ => false,
            }
        };
        if lent {
            sh.log
                .line("lent the camera to x5desk's window until it takes over");
            // also when it reads Off: a connect a lapse just sent is cancelled so (Off and none: nothing happens)
            sh.cmd(Cmd::Disconnect);
            let off = sh.until(5.0, |s| (s.info.conn == Link::Off).then_some(()));
            if off.await.is_none() {
                sh.log
                    .line("the camera's session did not close within 5 s of lending it");
            }
            sh.bump()
        }
        drop(g)
    }

    /// Why tool `d` (arguments `a`) waits while x5desk's window waits to take over: new renders and recordings
    /// ([`LEASED`]), and every camera call once the camera was lent ([`LENT`]).
    pub(super) fn held(&self, d: &Def, a: &JsonObject) -> Option<String> {
        let l = self.sh().leased()?;
        let cam = d.tier == Tier::Camera || d.name == "camera_delete";
        let start =
            d.name == "capture_record" && a.get("action").and_then(Value::as_str) == Some("start");
        if l.lent && cam {
            return Some(format!("{}: {LENT}", d.name));
        }
        (matches!(d.name, "render_still" | "export") || start)
            .then(|| format!("{}: {LEASED}", d.name))
    }
}
