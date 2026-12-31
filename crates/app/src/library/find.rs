//! Library search on crate track's image-text model (TinyCLIP, `track::search`): each recording on this computer is
//! embedded from a few of its frames (`K` sync frames at the middles of equal parts, decoded and stitched level on the
//! shared device, their halves the pictures), each photo from its equirect (as the camera stitched it, scaled to the
//! frames' width; one the app can't stitch by its trailer's thumbnail), and each item of the camera's or a card's album
//! that is not on this computer from the thumbnail the camera worker fetched for the browser, by a worker thread, which
//! keeps them on disk per file or thumbnail (`<cache>/x5desk/search`, apart by kind). Text ranks them by how well the
//! mean of their pictures matches it; tags are fixed prompts scored the same way against a plain "a photo"; two are
//! near-duplicates when every frame of each finds a close one in the other.

use crate::{
    BURN, GATE,
    ai::MODELS,
    album::{Cache, Item},
    camera::Px,
};
use eframe::egui;
use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    time::UNIX_EPOCH,
};
use track::search::{DIM, PICS};
use video::Gpu;

/// Frames a clip is embedded from, and the equirect width they are stitched at (the crop averages 4 × 4 pixels into
/// each of a half's 256 × 256).
const K: usize = 8;
const W: u32 = 2048;
/// A change of model, pictures or frames makes new cache entries: a recording's, a photo's, an album item's
/// thumbnail's.
const KIND: &str = "tinyclip_39m halves 8";
const PHOTO: &str = "tinyclip_39m halves photo 2048";
const THUMB: &str = "tinyclip_39m halves thumb";
/// Tags: name, prompt, and how much better than `BASE` the clip's mean picture has to match the prompt. Prompts and
/// margins chosen on 46 clips labelled by eye (`models/README`): none of them tagged wrongly.
pub const TAGS: [(&str, &str, f32); 9] = [
    ("night", "a photo taken at night", -0.015),
    ("ride", "a photo taken while riding a scooter", 0.015),
    ("road", "asphalt", -0.025),
    ("city", "a photo of a city street", -0.033),
    ("forest", "a photo of a forest", 0.0),
    ("water", "a pond", -0.01),
    ("snow", "a photo of snow", 0.0),
    ("indoor", "an indoor scene", -0.034),
    ("people", "a crowd", -0.012),
];
const BASE: &str = "a photo";
/// Near-duplicates: every frame of either clip has one in the other this alike (mean of its pictures' dot products).
/// A clip standing still scores 0.95 to 0.98 against itself at other moments, one on the move 0.73 to 0.92, the next
/// minute of a ride 0.89 at most.
const DUP: f32 = 0.94;

/// What an entry is judged by: a file on this computer (a recording's frames, a photo's picture), or an album item's
/// thumbnail, by the item's key.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Id {
    File(PathBuf),
    Thumb(String),
}

enum Req {
    File(PathBuf),
    /// an album item's thumbnail: its key, its cache entry, the thumbnail cache's file of it, its pixels once they came
    Thumb(String, Option<PathBuf>, Option<PathBuf>, Option<Px>),
    Text(String),
}

enum Up {
    Pics(Id, Result<Vec<f32>, String>),
    Text(String, Result<Vec<f32>, String>),
    Tags(Vec<f32>),
}

pub struct Find {
    tx: mpsc::Sender<Req>,
    rx: mpsc::Receiver<Up>,
    /// the camera worker's thumbnails as they come (`Cam::sink`)
    pub tap: mpsc::Sender<(String, Px)>,
    taps: mpsc::Receiver<(String, Px)>,
    dir: Option<PathBuf>,
    /// per entry: its pictures' unit embeddings (frames × `PICS` × `DIM`), or why it has none; their mean, scaled to
    /// length 1
    pub emb: HashMap<Id, Result<Vec<f32>, String>>,
    mean: HashMap<Id, Vec<f32>>,
    /// entries asked for and not answered yet, and how often (a thumbnail again once its pixels came)
    pub wait: HashMap<Id, u32>,
    /// the album items asked for by their thumbnails: their cache entries
    asked: HashMap<String, Option<PathBuf>>,
    /// the query asked for, and the one embedded
    q: String,
    pub qe: Option<(String, Vec<f32>)>,
    /// the prompts of `TAGS` and `BASE`, embedded
    tags: Option<Vec<f32>>,
    /// per entry: its tags (bits of `TAGS`) and the entry it is a near-duplicate of
    pub tag: HashMap<Id, u32>,
    pub dup: HashMap<Id, Id>,
    /// counts what came in (the tiles are made again)
    pub rev: u64,
}

impl Find {
    /// The worker on the shared device; `dir`: the cache (None: none).
    pub fn new(g: &Arc<Gpu>, cx: &stitch::Ctx, ctx: &egui::Context, dir: Option<PathBuf>) -> Find {
        let (tx, rq) = mpsc::channel();
        let (ut, rx) = mpsc::channel();
        let (g, cx, c, d) = (g.clone(), cx.clone(), ctx.clone(), dir.clone());
        crate::gpu::spawn("search", move || {
            let send = |u| {
                let ok = ut.send(u).is_ok();
                c.request_repaint();
                ok
            };
            let mut p: Vec<&str> = TAGS.iter().map(|t| t.1).collect();
            p.push(BASE);
            match MODELS.with(&g, false, Some(&c), |ai| {
                let _b = BURN.lock();
                ai.text(&p)
            }) {
                Ok(t) => drop(send(Up::Tags(t))),
                Err(e) => eprintln!("search tags: {e}"),
            }
            let (mut todo, mut text) = (VecDeque::new(), None);
            loop {
                let mut rs: Vec<Req> = rq.try_iter().collect();
                if rs.is_empty() && todo.is_empty() && text.is_none() {
                    let Ok(r) = rq.recv() else { return };
                    rs.push(r);
                }
                for r in rs {
                    match r {
                        Req::Text(t) => text = Some(t),
                        r => todo.push_back(r),
                    }
                }
                let scoped =
                    |f: &dyn Fn() -> Result<Vec<f32>, String>| crate::export::scoped(&g.device, f);
                // the query first: typing waits for one entry at most
                let u = if let Some(t) = text.take() {
                    let e = MODELS.with(&g, false, Some(&c), |ai| {
                        let _b = BURN.lock();
                        ai.text(&[&t])
                    });
                    Up::Text(t, e)
                } else {
                    match todo.pop_front() {
                        Some(Req::File(p)) if crate::photo::is(&p) => {
                            let f = d.as_deref().and_then(|d| entry(d, PHOTO, &p));
                            let r = kept(f, || scoped(&|| photo(&g, &p)));
                            Up::Pics(Id::File(p), r)
                        }
                        Some(Req::File(p)) => {
                            // a recording by its main file, unless only the proxy was there
                            let m = super::pair(&p)
                                .main
                                .first()
                                .cloned()
                                .unwrap_or_else(|| p.clone());
                            let f = d.as_deref().and_then(|d| entry(d, KIND, &m));
                            Up::Pics(Id::File(p), kept(f, || scoped(&|| clip(&g, &cx, &m))))
                        }
                        Some(Req::Thumb(k, f, at, px)) => {
                            let r = kept(f, || {
                                let px = px.or_else(|| at.as_deref().and_then(Cache::get));
                                let (w, h, px) = px.ok_or("no thumbnail yet")?;
                                scoped(&|| pic(&g, (w, h, &px)))
                            });
                            Up::Pics(Id::Thumb(k), r)
                        }
                        _ => continue,
                    }
                };
                if !send(u) {
                    return;
                }
            }
        })
        .expect("search thread");
        Find::with(tx, rx, dir)
    }

    /// The UI's side of a worker: requests go out through `tx`, answers come in through `rx`.
    fn with(tx: mpsc::Sender<Req>, rx: mpsc::Receiver<Up>, dir: Option<PathBuf>) -> Find {
        let (tap, taps) = mpsc::channel();
        Find {
            tx,
            rx,
            tap,
            taps,
            dir,
            emb: HashMap::new(),
            mean: HashMap::new(),
            wait: HashMap::new(),
            asked: HashMap::new(),
            q: String::new(),
            qe: None,
            tags: None,
            tag: HashMap::new(),
            dup: HashMap::new(),
            rev: 0,
        }
    }

    /// A search with no worker: what it asks for goes nowhere, `emb` is the test's.
    #[cfg(test)]
    pub fn fake() -> Find {
        Find::with(mpsc::channel().0, mpsc::channel().1, None)
    }

    fn send(&mut self, id: Id, r: Req) {
        *self.wait.entry(id).or_default() += 1;
        let _ = self.tx.send(r);
    }

    /// Asks for file `p`'s embeddings once.
    pub fn ask(&mut self, p: &Path) {
        let id = Id::File(p.into());
        if !self.emb.contains_key(&id) && !self.wait.contains_key(&id) {
            self.send(id, Req::File(p.into()))
        }
    }

    /// Asks once for the embeddings of album item `it`'s thumbnail: from the cache, else from the thumbnail cache's
    /// file `at` (what the camera worker fetched before), else from its pixels once they come ([`Find::tick`]). `sn`:
    /// the camera's serial, or `card`.
    pub fn thumb(&mut self, it: &Item, sn: &str, at: Option<PathBuf>) {
        let id = Id::Thumb(it.key.clone());
        if !self.asked.contains_key(&it.key) {
            let f = self.dir.as_deref().map(|d| thumbed(d, sn, it));
            self.asked.insert(it.key.clone(), f.clone());
            self.send(id, Req::Thumb(it.key.clone(), f, at, None))
        }
    }

    /// An entry's embeddings are in.
    pub fn ok(&self, id: &Id) -> bool {
        matches!(self.emb.get(id), Some(Ok(_)))
    }

    /// The frames an entry was judged by (a photo and a thumbnail: one).
    pub fn frames(&self, id: &Id) -> usize {
        match self.emb.get(id) {
            Some(Ok(e)) => e.len() / (PICS.len() * DIM),
            _ => 0,
        }
    }

    /// Asks for the query's embedding when it changed.
    pub fn text(&mut self, q: &str) {
        let q = q.trim();
        if q != self.q {
            self.q = q.into();
            if !q.is_empty() {
                let _ = self.tx.send(Req::Text(q.into()));
            }
        }
    }

    /// Nothing pending: every entry asked for answered, the tags' and the query's embeddings in (test hook).
    pub fn done(&self) -> bool {
        self.wait.is_empty()
            && self.tags.is_some()
            && (self.q.is_empty() || self.qe.as_ref().is_some_and(|e| e.0 == self.q))
    }

    /// Takes what the worker finished, a new entry's tags and near-duplicates with it; hands the worker the thumbnails
    /// that came for album items asked for without an answer yet.
    pub fn tick(&mut self) {
        while let Ok((k, px)) = self.taps.try_recv() {
            let id = Id::Thumb(k.clone());
            if let Some(f) = self.asked.get(&k).filter(|_| !self.ok(&id)) {
                let r = Req::Thumb(k, f.clone(), None, Some(px));
                self.send(id, r)
            }
        }
        while let Ok(u) = self.rx.try_recv() {
            self.rev += 1;
            match u {
                Up::Pics(p, r) => {
                    if let Some(n) = self.wait.get_mut(&p) {
                        *n -= 1;
                        if *n == 0 {
                            self.wait.remove(&p);
                        }
                    }
                    match &r {
                        Ok(e) => {
                            let mut m = vec![0.0; DIM];
                            for x in e.chunks(DIM) {
                                m.iter_mut().zip(x).for_each(|(a, b)| *a += b);
                            }
                            let l = dot(&m, &m).sqrt().max(1e-12);
                            m.iter_mut().for_each(|x| *x /= l);
                            if let Some(t) = &self.tags {
                                self.tag.insert(p.clone(), tags(&m, t));
                            }
                            for (q, b) in &self.emb {
                                if let Ok(b) = b
                                    && *q != p
                                    && alike(e, b).min(alike(b, e)) > DUP
                                {
                                    self.dup.insert(p.clone(), q.clone());
                                    self.dup.insert(q.clone(), p.clone());
                                }
                            }
                            self.mean.insert(p.clone(), m);
                        }
                        Err(e) => match &p {
                            Id::File(f) => eprintln!("search {}: {e}", f.display()),
                            // none yet: they come with the camera worker's
                            Id::Thumb(_) => {}
                        },
                    }
                    self.emb.insert(p, r);
                }
                Up::Text(t, Ok(e)) => self.qe = Some((t, e)),
                Up::Text(t, Err(e)) => eprintln!("search \"{t}\": {e}"),
                Up::Tags(t) => {
                    self.tag = (self.mean.iter())
                        .map(|(p, m)| (p.clone(), tags(m, &t)))
                        .collect();
                    self.tags = Some(t);
                }
            }
        }
    }

    /// How well an entry's pictures match the query (None: no query embedded yet, or no pictures of it).
    pub fn score(&self, id: &Id) -> Option<f32> {
        let (_, q) = self.qe.as_ref().filter(|(t, _)| *t == self.q)?;
        Some(dot(self.mean.get(id)?, q))
    }
}

/// The tags (bits of `TAGS`) of a clip's mean picture `m`; `t`: the prompts of `TAGS` and `BASE`, embedded.
fn tags(m: &[f32], t: &[f32]) -> u32 {
    let base = dot(m, &t[TAGS.len() * DIM..]);
    (0..TAGS.len())
        .filter(|&i| dot(m, &t[i * DIM..][..DIM]) - base > TAGS[i].2)
        .fold(0, |b, i| b | 1 << i)
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

/// How well every frame of `a` finds itself in `b`: the least over `a`'s frames of the best frame of `b`, frames
/// compared picture by picture.
fn alike(a: &[f32], b: &[f32]) -> f32 {
    let f = PICS.len() * DIM;
    (a.chunks(f))
        .map(|x| {
            (b.chunks(f))
                .map(|y| dot(x, y) / PICS.len() as f32)
                .fold(f32::MIN, f32::max)
        })
        .fold(f32::MAX, f32::min)
}

/// `p`'s pictures: `K` sync frames at the middles of equal parts (fewer in a short clip), each stitched level (the
/// horizon lock without smoothing), `PICS` of each.
fn clip(g: &Arc<Gpu>, cx: &stitch::Ctx, p: &Path) -> Result<Vec<f32>, String> {
    let c = effects::Clip::open(p)?;
    let ks = c.keys();
    if ks.is_empty() {
        return Err(format!("{}: no frame decodes alone", p.display()));
    }
    let mut pick: Vec<usize> = (0..K)
        .map(|i| ks[(2 * i + 1) * ks.len() / (2 * K)])
        .collect();
    pick.dedup();
    let ps = c.poses(stab::Lock::Horizon, 0.0);
    let mut e = vec![];
    for k in pick {
        // a frame at a time: others' work on the models goes in between
        crate::export::wait_idle();
        e.extend(MODELS.with(g, false, None, |ai| {
            let (mut gate, mut v) = (Some(GATE.read()), vec![]);
            c.frames(
                g,
                cx,
                W,
                false,
                &[k],
                |k| c.pose(k, ps.as_deref()),
                |t, _| {
                    gate.take();
                    let _b = BURN.lock();
                    v = ai.pics(&ai.pano(&t.create_view(&Default::default())))?;
                    Ok(())
                },
            )?;
            Ok(v)
        })?);
    }
    Ok(e)
}

/// A photo's pictures: its equirect as the camera stitched it (or our 360 grab), scaled down by the whole factor that
/// leaves it at least `W` wide, as a recording's frames are stitched; a photo the app can't stitch (an `.insp` taken
/// with the camera's stitching off) by its trailer's thumbnail, as the album shows it.
fn photo(g: &Arc<Gpu>, p: &Path) -> Result<Vec<f32>, String> {
    let (px, w, h) = crate::photo::load(p)?;
    let (w, h, px) = match crate::photo::flat(p, w, h) {
        None => crate::photo::shrink(&px, w, h, (w / W).max(1)),
        Some(e) => crate::disk::thumb(p).ok_or(e)?,
    };
    pic(g, (w, h, &px))
}

/// An equirect picture's `PICS` (a photo, a thumbnail), cut and embedded as a recording's frames are.
fn pic(g: &Arc<Gpu>, (w, h, px): (u32, u32, &[u8])) -> Result<Vec<f32>, String> {
    MODELS.with(g, false, None, |ai| {
        let t = {
            let _g = GATE.read();
            crate::photo::upload(g, px, w, h)?
        };
        let _b = BURN.lock();
        ai.pics(&ai.pano(&t.create_view(&Default::default())))
    })
}

/// An entry's embeddings from the cache file `f`, else made and kept there.
fn kept(
    f: Option<PathBuf>,
    make: impl FnOnce() -> Result<Vec<f32>, String>,
) -> Result<Vec<f32>, String> {
    if let Some(v) = f.as_deref().and_then(load) {
        return Ok(v);
    }
    let r = make();
    if let (Ok(v), Some(f)) = (&r, &f) {
        save(f, v)
    }
    r
}

/// `<dir>/<FNV-1a of s>`.
fn named(dir: &Path, s: &str) -> PathBuf {
    let mut x = 0xcbf2_9ce4_8422_2325u64;
    for b in s.bytes() {
        x = (x ^ b as u64).wrapping_mul(0x100_0000_01b3);
    }
    dir.join(format!("{x:016x}"))
}

/// A file's entry, named by its kind (`KIND`, `PHOTO`), path, size and modification time: a file replaced under its
/// name gets a new entry.
fn entry(dir: &Path, kind: &str, p: &Path) -> Option<PathBuf> {
    let m = std::fs::metadata(p).ok()?;
    let t = m
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()?
        .as_nanos();
    Some(named(
        dir,
        &format!("{kind}\0{}\0{}\0{t}", p.display(), m.len()),
    ))
}

/// An album item's thumbnail's entry, named as the thumbnail cache names the picture (the camera's serial or `card`,
/// the item's first URI, size and date), after `THUMB`: never a file's.
fn thumbed(dir: &Path, sn: &str, it: &Item) -> PathBuf {
    named(
        dir,
        &format!("{THUMB}\0{sn}\0{}\0{}\0{}", it.uris[0], it.size, it.date),
    )
}

/// An entry's embeddings: f32 LE, whole frames of `PICS` (anything else is made again).
fn load(f: &Path) -> Option<Vec<f32>> {
    let b = std::fs::read(f).ok()?;
    let n = 4 * PICS.len() * DIM;
    (!b.is_empty() && b.len() % n == 0).then(|| {
        b.as_chunks::<4>()
            .0
            .iter()
            .map(|x| f32::from_le_bytes(*x))
            .collect()
    })
}

fn save(f: &Path, v: &[f32]) {
    let b: Vec<u8> = v.iter().flat_map(|x| x.to_le_bytes()).collect();
    // written whole, then renamed: a reader never sees half a file
    let t = f.with_extension("new");
    let r = (f.parent())
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|_| std::fs::write(&t, b))
        .and_then(|_| std::fs::rename(&t, f));
    if let Err(e) = r {
        eprintln!("{}: {e}", f.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::tests::{gpu, samples};
    use std::{thread, time::Instant};

    /// The sample clips through the worker as the Library asks it: words rank the clip they describe first (v606: the
    /// Brandenburg Gate's square on a sunny afternoon, people about; v627: the same square at night; v635: a zoo's
    /// hall, a pool under a glass roof among plants), the tags follow what the clips show, none is a near-duplicate
    /// of another but a copy of v635 is one of it; a photo of v635's hall and an album item by v627's thumbnail (once
    /// its pixels came) rank as they show. A second worker answers from the cache with the same embeddings.
    #[test]
    fn samples_ranked() {
        let Some(d) = samples() else { return };
        let (_l, g, cx) = gpu();
        let c = std::env::var_os("X5_FIXTURES")
            .map_or_else(std::env::temp_dir, PathBuf::from)
            .join(format!("x5desk-search-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&c);
        let ctx = egui::Context::default();
        let vs = ["v606", "v627", "v635"].map(|v| d.join(format!("{v}.insv")));
        let until = |f: &mut Find, done: &dyn Fn(&Find) -> bool| {
            let t = Instant::now();
            while !done(f) {
                assert!(t.elapsed().as_secs() < 600, "search worker");
                thread::sleep(std::time::Duration::from_millis(20));
                f.tick();
            }
            t.elapsed().as_secs_f64()
        };
        let mut f = Find::new(&g, &cx, &ctx, Some(c.clone()));
        vs.iter().for_each(|p| f.ask(p));
        let s = until(&mut f, &|f| f.wait.is_empty() && f.tags.is_some());
        println!("3 clips embedded in {s:.1} s (models loaded, kernels compiled)");
        let id = |p: &Path| Id::File(p.into());
        for (q, want) in [
            ("night", 1),
            ("a city square at night with lights", 1),
            ("a sunny day with blue sky", 0),
            ("people walking on a square in the afternoon sun", 0),
            ("a pool of water in a greenhouse", 2),
            ("plants indoors", 2),
            ("a zoo", 2),
        ] {
            f.text(q);
            let s = until(&mut f, &|f| f.qe.as_ref().is_some_and(|e| e.0 == q));
            let sc: Vec<f32> = vs.iter().map(|p| f.score(&id(p)).unwrap()).collect();
            println!("\"{q}\": {sc:.3?} ({:.0} ms)", s * 1e3);
            let top = (0..3).max_by(|&a, &b| sc[a].total_cmp(&sc[b])).unwrap();
            assert_eq!(top, want, "\"{q}\"");
        }
        let t = |p: &Path| -> Vec<&str> {
            let m = f.tag[&id(p)];
            (0..TAGS.len())
                .filter(|i| m >> i & 1 == 1)
                .map(|i| TAGS[i].0)
                .collect()
        };
        println!("tags {:?}", vs.iter().map(|p| t(p)).collect::<Vec<_>>());
        assert!(t(&vs[1]).contains(&"night") && !t(&vs[0]).contains(&"night"));
        assert!(t(&vs[2]).contains(&"indoor") && !t(&vs[1]).contains(&"indoor"));
        assert!(t(&vs[2]).contains(&"water") && !t(&vs[0]).contains(&"water"));
        assert!(f.dup.is_empty(), "{:?}", f.dup);
        let cp = c.join("copy").join("v635.insv");
        std::fs::create_dir_all(cp.parent().unwrap()).unwrap();
        std::fs::copy(&vs[2], &cp).unwrap();
        f.ask(&cp);
        until(&mut f, &|f| f.wait.is_empty());
        assert_eq!((f.dup.len(), f.dup.get(&id(&cp))), (2, Some(&id(&vs[2]))));
        // a photo (v635's trailer picture as a 2:1 JPEG with no trailer: an equirect, as our grabs) and an album item
        // by its thumbnail (v627's, handed over as the camera worker hands it), asked for before its pixels came
        let ph = c.join("IMG_20260117_141500_00_900.jpg");
        let (w, h, px) = crate::disk::thumb(&vs[2]).unwrap();
        std::fs::write(&ph, media::jpeg::encode(&px, w, h, 92, None).unwrap()).unwrap();
        let it = Item {
            key: "/DCIM/Camera01/VID_20260116_195241_627".into(),
            uris: vec!["/DCIM/Camera01/VID_20260116_195241_00_627.insv".into()],
            size: 1,
            date: 20260116195241,
            ..Default::default()
        };
        let th = Id::Thumb(it.key.clone());
        f.ask(&ph);
        f.thumb(&it, "SIM0001", None);
        until(&mut f, &|f| f.wait.is_empty());
        assert!(f.ok(&id(&ph)) && f.emb[&th].is_err());
        f.tap
            .send((it.key.clone(), crate::disk::thumb(&vs[1]).unwrap()))
            .unwrap();
        until(&mut f, &|f| f.ok(&th));
        assert_eq!((f.frames(&id(&ph)), f.frames(&th)), (1, 1));
        for (q, night) in [("night", true), ("a pool of water in a greenhouse", false)] {
            f.text(q);
            until(&mut f, &|f| f.qe.as_ref().is_some_and(|e| e.0 == q));
            let (a, b) = (f.score(&th).unwrap(), f.score(&id(&ph)).unwrap());
            println!("\"{q}\": thumbnail of v627 {a:.3}, photo of v635 {b:.3}");
            assert_eq!(a > b, night, "\"{q}\"");
        }
        // a second worker: everything from the cache, the thumbnail's without its pixels
        let mut f2 = Find::new(&g, &cx, &ctx, Some(c.clone()));
        vs.iter().chain([&ph]).for_each(|p| f2.ask(p));
        f2.thumb(&it, "SIM0001", None);
        let s = until(&mut f2, &|f| f.wait.is_empty());
        println!("again from the cache in {:.0} ms", s * 1e3);
        for p in vs.iter().chain([&ph]) {
            assert_eq!(f.emb[&id(p)], f2.emb[&id(p)]);
        }
        assert_eq!(f.emb[&th], f2.emb[&th]);
        std::fs::remove_dir_all(&c).unwrap();
    }

    /// The cache's names: a recording's as before photos and thumbnails came (its entries stay valid), a photo's of a
    /// kind of its own, an album item's thumbnail's by the camera's serial (or `card`), URI, size and date, after a
    /// kind no file's has.
    #[test]
    fn names() {
        let d = Path::new("/c");
        // FNV-1a (64 bits) of the text
        assert_eq!(
            named(d, "tinyclip_39m halves 8\0/x/v.insv\x001\x002"),
            d.join("b45439950414cf69")
        );
        let t = cam::sim::dir("names");
        let p = t.join("VID_20260116_152935_00_603.insv");
        std::fs::write(&p, b"abc").unwrap();
        let m = std::fs::metadata(&p).unwrap().modified().unwrap();
        let ns = m.duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let s = format!("tinyclip_39m halves 8\0{}\03\0{ns}", p.display());
        assert_eq!(entry(d, KIND, &p), Some(named(d, &s)));
        assert_ne!(entry(d, KIND, &p), entry(d, PHOTO, &p));
        let it = Item {
            uris: vec!["/DCIM/Camera01/VID_20260116_152935_00_603.insv".into()],
            size: 900,
            date: 20260116152935,
            ..Default::default()
        };
        let s = "tinyclip_39m halves thumb\0SIM0001\0/DCIM/Camera01/VID_20260116_152935_00_603.insv\0900\0\
                 20260116152935";
        assert_eq!(thumbed(d, "SIM0001", &it), named(d, s));
        assert_ne!(thumbed(d, "card", &it), thumbed(d, "SIM0001", &it));
        std::fs::remove_dir_all(&t).unwrap();
    }

    /// An album item asked for before its thumbnail came: answered without one, asked for again with its pixels once
    /// the camera worker hands them over; pixels of an item not asked for, or of one judged already, go nowhere.
    #[test]
    fn thumb_later() {
        let ((tx, rq), (ut, rx)) = (mpsc::channel(), mpsc::channel());
        let mut f = Find::with(tx, rx, Some("/c".into()));
        let it = Item {
            key: "k1".into(),
            uris: vec!["/DCIM/Camera01/VID_20260116_152935_00_603.insv".into()],
            ..Default::default()
        };
        let id = Id::Thumb("k1".into());
        f.thumb(&it, "SIM0001", Some("/t/1".into()));
        f.thumb(&it, "SIM0001", None);
        let Ok(Req::Thumb(k, Some(e), Some(at), None)) = rq.try_recv() else {
            panic!("the thumbnail's request")
        };
        assert!(rq.try_recv().is_err(), "asked once");
        let want = (
            thumbed(Path::new("/c"), "SIM0001", &it),
            PathBuf::from("/t/1"),
        );
        assert_eq!((k.as_str(), (e, at)), ("k1", want));
        ut.send(Up::Pics(id.clone(), Err("no thumbnail yet".into())))
            .unwrap();
        f.tick();
        assert!(f.wait.is_empty() && !f.ok(&id));
        f.tap.send(("k2".into(), (2, 1, vec![0; 8]))).unwrap();
        f.tap.send(("k1".into(), (2, 1, vec![9; 8]))).unwrap();
        f.tick();
        let Ok(Req::Thumb(k, Some(_), None, Some((2, 1, px)))) = rq.try_recv() else {
            panic!("the thumbnail's request with its pixels")
        };
        assert_eq!((k.as_str(), px[0], f.wait[&id]), ("k1", 9, 1));
        assert!(rq.try_recv().is_err(), "k2 was not asked for");
        ut.send(Up::Pics(id.clone(), Ok(vec![0.5; PICS.len() * DIM])))
            .unwrap();
        f.tick();
        assert!(f.wait.is_empty() && f.ok(&id) && f.frames(&id) == 1);
        f.tap.send(("k1".into(), (2, 1, vec![0; 8]))).unwrap();
        f.tick();
        assert!(rq.try_recv().is_err(), "judged already");
    }
}
