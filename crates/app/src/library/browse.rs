//! The Library's browser: the recordings and photos on this computer (the download folder, the export folder, the
//! recent list), on the connected camera and on a mounted card, as tiles grouped by day, filtered and sorted as the
//! album was, with the picked item's details and actions on the right. The camera's and the card's items are the
//! album's (`camera::Cam`: its listing, thumbnails, download queue, commands and confirmations, selected with click,
//! Ctrl+click and Shift+click). The local folders are looked at off the UI thread with the lists' files
//! ([`Library::tick`]), each file's trailer read once (date, length, picture, AEB group, highlight marks) and the files
//! grouped as the album groups them; their thumbnails are the trailers' pictures (a photo without one decoded), kept in
//! the thumbnail cache. A downloaded camera item is one tile: the folder's item, its camera twin's favourite flag and
//! commands with it. The search field and the tags start the picture search (`find`) over everything the sources
//! show: its matches in place of the tiles, with their counts per source, the details of a match.

use super::{
    Library, Spec,
    find::{self, Id},
    photo,
};
use crate::{
    album::{self, Cache, Item, Kind, Sort, View},
    camera::{self, Cam, Conn, Shelf},
    l10n::{self, Dates, LOCALES, fill, t},
    theme::*,
};
use cam::work::{ext, key};
use eframe::egui::{self, Align2, FontId, Rect, Sense, Ui, pos2, vec2};
use link::pb;
use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    thread,
    time::{SystemTime, UNIX_EPOCH},
};

/// The browser's sources: the download folder, the export folder and the recent list on this computer; the camera's
/// album, all of it or what is not downloaded; a card's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Src {
    #[default]
    Folder,
    Exports,
    Recent,
    Album,
    New,
    Card,
}

const SRCS: [(Src, &str, &str); 6] = [
    (Src::Folder, "folder", "x5desk folder"),
    (Src::Exports, "exports", "Exports"),
    (Src::Recent, "recent", "Recent"),
    (Src::Album, "album", "Album"),
    (Src::New, "new", "Not downloaded"),
    (Src::Card, "card", "Card"),
];

impl Src {
    pub fn parse(s: &str) -> Option<Src> {
        SRCS.iter().find(|x| x.1 == s).map(|x| x.0)
    }

    fn name(self) -> &'static str {
        SRCS.iter().find(|x| x.0 == self).map_or("", |x| x.2)
    }

    /// A local source's index into [`Browse::items`].
    fn local(self) -> Option<usize> {
        [Src::Folder, Src::Exports, Src::Recent]
            .iter()
            .position(|&s| s == self)
    }

    /// The source's bit among the search's scopes and an entry's sources.
    fn bit(self) -> u8 {
        1 << self as u8
    }
}

/// The search's scopes as bits of [`Src::bit`]: every source, this computer's, the camera's or a card's.
const ALL: u8 = 0b11_1111;
const HERE: u8 = 0b111;
const AWAY: u8 = 0b11_1000;

/// What a local file's trailer says that the browser shows.
#[derive(Clone, Debug, Default)]
pub struct Tr {
    created: u64,
    ms: u32,
    dim: [u32; 2],
    fps: f64,
    frames: u32,
    /// #131: 3 or 4 both lenses in one file
    stream: u32,
    /// kind, index, identify (an AEB shot's brackets)
    group: (u32, u32, String),
    /// a video's highlight marks, s
    marks: Option<Vec<f64>>,
    /// #132 1 H.264, 2 H.265, 3 MJPEG
    codec: u32,
    /// a video recorded with the 360° audio setting (#61)
    foa: bool,
}

/// A local file: its size and modification time (a change reads it again), its trailer if it has one.
#[derive(Clone, Debug)]
pub struct Fact {
    pub len: u64,
    at: SystemTime,
    tr: Option<Tr>,
}

fn trailer(p: &Path) -> Option<Tr> {
    let t = media::insv::Trailer::open(p).ok()?;
    let m = &t.meta;
    let video = matches!(ext(p).as_str(), "insv" | "lrv" | "mp4");
    Some(Tr {
        created: m.created,
        ms: m.duration_ms,
        dim: m.dimension,
        fps: m.fps,
        frames: m.frames,
        stream: m.stream,
        group: (m.group.kind, m.group.index, m.group.identify.clone()),
        marks: video.then(|| t.marks().ok()).flatten(),
        codec: m.codec,
        foa: video && m.audio_mode == media::foa::MODE,
    })
}

/// The album's metadata of a local file; one without a trailer dated by its modification time (`off`: this computer's
/// offset from UTC, s).
fn meta(f: &Fact, off: i64) -> pb::Metadata {
    let t = f.tr.clone().unwrap_or_default();
    let s =
        f.at.duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
    pb::Metadata {
        created: if t.created > 0 {
            t.created
        } else {
            stamp(s + off)
        },
        size: f.len,
        ms: t.ms,
        dims: (t.dim[0] > 0).then(|| pb::metadata::Pair {
            x: t.dim[0] as i32,
            y: t.dim[1] as i32,
        }),
        group: Some(pb::metadata::Group {
            kind: t.group.0,
            index: t.group.1,
            identify: t.group.2,
        }),
        ..Default::default()
    }
}

/// The files a local source lists.
const MEDIA: [&str; 7] = ["insv", "lrv", "mp4", "jpg", "jpeg", "insp", "dng"];

/// The items of directory `d` (its media files by path, grouped as the album groups them), the facts read into
/// `facts`, `old`'s for files that did not change.
fn dir(
    d: &Path,
    old: &HashMap<PathBuf, Fact>,
    facts: &mut HashMap<PathBuf, Fact>,
    off: i64,
) -> Vec<Item> {
    let (mut uris, mut infos) = (vec![], vec![]);
    for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
        let p = e.path();
        let n = e.file_name();
        if n.to_string_lossy().starts_with('.') || !MEDIA.contains(&ext(&p).as_str()) {
            continue;
        }
        // through a link, as the player opens it
        let Ok(m) = std::fs::metadata(&p) else {
            continue;
        };
        if !m.is_file() || m.len() == 0 {
            continue;
        }
        let at = m.modified().unwrap_or(UNIX_EPOCH);
        let f = match old.get(&p) {
            Some(o) if o.len == m.len() && o.at == at => o.clone(),
            _ => Fact {
                len: m.len(),
                at,
                tr: trailer(&p),
            },
        };
        let u = p.to_string_lossy().into_owned();
        infos.push((u.clone(), Some(meta(&f, off))));
        uris.push(u);
        facts.insert(p, f);
    }
    uris.sort();
    album::group(&uris, &infos, &Default::default())
}

/// What a look found: the lists' files that are not there; per local source its items (download folder, export
/// folder, recent list); the facts read.
#[derive(Default)]
pub struct Found {
    pub gone: HashSet<PathBuf>,
    pub items: [Vec<Item>; 3],
    pub facts: HashMap<PathBuf, Fact>,
}

/// Looks at the download and export folders (`dirs`) and the lists' files (`recent`, `down`, the editor's `media`):
/// which of these are not there, and each local source's items, `old`'s facts kept for files that did not change. The
/// download folder holds its own items and those of downloads finished elsewhere; an entry of the recent list not there
/// is an item of that file alone (greyed out).
pub fn look(
    recent: &[PathBuf],
    down: &[PathBuf],
    media: &[PathBuf],
    dirs: &[PathBuf; 2],
    old: &HashMap<PathBuf, Fact>,
    off: i64,
) -> Found {
    let mut f = Found {
        // the media are mostly the recents: those not asked for again
        gone: (recent.iter().chain(down))
            .chain(media.iter().filter(|p| !recent.contains(p)))
            .filter(|p| !p.exists())
            .cloned()
            .collect(),
        ..Default::default()
    };
    let mut by: HashMap<PathBuf, Vec<Item>> = HashMap::new();
    for (i, d) in dirs.iter().enumerate() {
        f.items[i] = (by.entry(d.clone()))
            .or_insert_with(|| dir(d, old, &mut f.facts, off))
            .clone();
    }
    // the item holding file `p`, from its directory's
    let mut of = |p: &Path, f: &mut Found| {
        let d = p.parent().unwrap_or(Path::new(".")).to_path_buf();
        let v = by
            .entry(d.clone())
            .or_insert_with(|| dir(&d, old, &mut f.facts, off));
        let s = p.to_string_lossy();
        v.iter().find(|it| it.uris.iter().any(|u| *u == s)).cloned()
    };
    for p in down.iter().filter(|p| p.parent() != Some(&dirs[0])) {
        if let Some(it) = of(p, &mut f)
            && !f.items[0].iter().any(|x| x.key == it.key)
        {
            f.items[0].push(it)
        }
    }
    for p in recent {
        let it = match f.gone.contains(p) {
            true => None,
            false => of(p, &mut f),
        };
        let it = it.unwrap_or_else(|| {
            let mut v = album::group(
                &[p.to_string_lossy().into_owned()],
                &[],
                &Default::default(),
            );
            v.remove(0)
        });
        if !f.items[2].iter().any(|x| x.key == it.key) {
            f.items[2].push(it)
        }
    }
    f
}

/// Seconds since 1970 in local time as YYYYMMDDhhmmss.
pub(crate) fn stamp(s: i64) -> u64 {
    let (d, t) = (s.div_euclid(86400), s.rem_euclid(86400) as u64);
    let (y, m, dd) = civil(d);
    ((y as u64 * 100 + m as u64) * 100 + dd as u64) * 1_000_000
        + t / 3600 * 10000
        + t / 60 % 60 * 100
        + t % 60
}

/// Days since 1970-01-01 as year, month, day (proleptic Gregorian; H. Hinnant's `civil_from_days`).
fn civil(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + (m <= 2) as i64, m, d)
}

/// The day number since 1970-01-01 of year, month, day (`days_from_civil`).
fn days(y: i64, m: u32, d: u32) -> i64 {
    let y = y - (m <= 2) as i64;
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m as i64 + 9) % 12) + 2) / 5 + d as i64 - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

const WEEK: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];
/// The weekdays' and months' short names (a locale may shorten them otherwise).
const WK: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const MON: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

/// A date YYYYMMDDhhmmss's weekday, day, month and year (the weekday and month as indexes of [`WEEK`] and [`MONTHS`]),
/// time; None when it is none.
fn when(d: u64) -> Option<(usize, u64, usize, u64, u64, u64, u64)> {
    let (y, m, dd) = (
        d / 10_000_000_000,
        (d / 100_000_000 % 100) as u32,
        d / 1_000_000 % 100,
    );
    let w = (days(y as i64, m, dd as u32) + 3).rem_euclid(7) as usize;
    (1..=12).contains(&m).then(|| {
        let t = d % 1_000_000;
        (w, dd, m as usize - 1, y, t / 10000, t / 100 % 100, t % 100)
    })
}

/// Date `d` (YYYYMMDDhhmmss) in form `f` of locale `i`'s [`Dates`], the names from that locale's catalog; None when it
/// is none.
fn form(i: usize, d: u64, f: fn(&Dates) -> &'static str) -> Option<String> {
    let n = |s| l10n::get(i, s);
    when(d).map(|(w, dd, m, y, h, mi, s)| {
        fill(
            f(&LOCALES[i].3),
            &[
                ("weekday", &n(WEEK[w])),
                ("wd", &n(WK[w])),
                ("day", &dd),
                ("month", &n(MONTHS[m])),
                ("mon", &n(MON[m])),
                ("year", &y),
                ("time", &clock(i, |l| l.time, h, mi, s)),
                ("secs", &clock(i, |l| l.secs, h, mi, s)),
            ],
        )
    })
}

/// `h`:`mi`:`s` in time form `f` of locale `i`'s [`Dates`].
fn clock(i: usize, f: fn(&Dates) -> &'static str, h: u64, mi: u64, s: u64) -> String {
    let ap = l10n::get(i, if h < 12 { "AM" } else { "PM" });
    fill(
        f(&LOCALES[i].3),
        &[
            ("hh", &format_args!("{h:02}")),
            ("h12", &((h + 11) % 12 + 1)),
            ("mm", &format_args!("{mi:02}")),
            ("ss", &format_args!("{s:02}")),
            ("ap", &ap),
        ],
    )
}

/// `Friday, January 16, 2026`.
fn day(d: u64) -> String {
    form(l10n::on(), d, |l| l.day).unwrap_or_else(|| t("Date unknown").into())
}

/// `Sat, Jan 17, 4:34 PM`.
fn short(d: u64) -> String {
    form(l10n::on(), d, |l| l.short).unwrap_or_default()
}

/// `Fri, Jan 16, 2026, 7:52 PM`.
pub(crate) fn dated(d: u64) -> String {
    form(l10n::on(), d, |l| l.dated).unwrap_or_default()
}

/// `Saturday, January 17, 2026 at 4:34:12 PM`.
pub(crate) fn long(d: u64) -> String {
    form(l10n::on(), d, |l| l.long).unwrap_or_default()
}

/// `3:29 PM`.
fn hm(d: u64) -> String {
    form(l10n::on(), d, |_| "{time}").unwrap_or_default()
}

/// `3:29 PM` of hour `h` and minute `mi`.
pub(crate) fn hm2(h: u64, mi: u64) -> String {
    clock(l10n::on(), |l| l.time, h, mi, 0)
}

/// `3:29:35 PM`.
pub(crate) fn secs(d: u64) -> String {
    form(l10n::on(), d, |_| "{secs}").unwrap_or_default()
}

/// `VID_20260116_152935_00_603.insv` → `VID …603`; another name: its stem.
fn nick(n: &str) -> String {
    let stem = n.rsplit_once('.').map_or(n, |s| s.0);
    let p: Vec<&str> = stem.split('_').collect();
    match p[..] {
        [pre, d, _, .., k]
            if p.len() >= 4 && d.len() == 8 && d.bytes().all(|b| b.is_ascii_digit()) =>
        {
            format!("{pre} …{k}")
        }
        _ => stem.into(),
    }
}

/// `IMG_20260117_163412_00_640.insp` → `…163412_00_640.insp`; another name as it is.
fn tail(n: &str) -> String {
    match n.splitn(3, '_').collect::<Vec<_>>()[..] {
        [_, d, rest] if d.len() == 8 && d.bytes().all(|b| b.is_ascii_digit()) => format!("…{rest}"),
        _ => n.into(),
    }
}

/// `29.97`, `30`.
fn rate(f: f64) -> String {
    let s = format!("{f:.2}");
    s.trim_end_matches('0').trim_end_matches('.').into()
}

/// `1st`, `2nd`, `3rd`, `4th`, `11th`, `21st`.
fn nth(n: usize) -> String {
    match (n % 10, n % 100) {
        (_, 11..=13) | (0 | 4.., _) => tr!("{n}th", n),
        (1, _) => tr!("{n}st", n),
        (2, _) => tr!("{n}nd", n),
        _ => tr!("{n}rd", n),
    }
}

/// `0:21.86`, `1:02:03.40`.
fn cs(ms: u64) -> String {
    let (s, c) = (ms / 1000, ms % 1000 / 10);
    match s {
        0..3600 => format!("{}:{:02}.{c:02}", s / 60, s % 60),
        _ => format!("{}:{:02}:{:02}.{c:02}", s / 3600, s / 60 % 60, s % 60),
    }
}

/// The picture's size from the camera's (`dim`): a video's is a lens's, square (`RESOLUTION_2880_2880_30` is 5.7K),
/// and its equirect twice as wide.
fn size(it: &Item, dim: [u32; 2]) -> [u32; 2] {
    match dim {
        [w, h] if it.kind == Kind::Video && w == h && w > 0 => [2 * w, w],
        d => d,
    }
}

/// A video's picture `w` × `h`: `8K 360`, `1080p`.
fn res(w: u32, h: u32) -> String {
    let k = match w {
        7680.. => "8K".into(),
        5760.. => "5.7K".into(),
        3840.. => "4K".into(),
        _ => format!("{h}p"),
    };
    if w == 2 * h { format!("{k} 360") } else { k }
}

/// The tile's second line: the name's short form, what it is, its rate.
fn line(it: &Item, tr: Option<&Tr>) -> String {
    let [w, h] = size(it, it.dim);
    let pano = w > 0 && w == 2 * h;
    let mut v = vec![nick(album::name(&it.uris[0]))];
    match it.kind {
        Kind::Video => {
            if w > 0 {
                v.push(res(w, h));
            }
            if let Some(f) = tr.map(|t| t.fps).filter(|f| *f > 0.0) {
                v.push(tr!("{n} fps", n = rate(f)))
            }
        }
        _ => {
            v.push(t(if pano { "360 photo" } else { "photo" }).into());
            if w > 0 {
                v.push(format!("{w} × {h}"))
            }
        }
    }
    v.join(" · ")
}

/// A tile: a local item (in [`Browse::cur`]) and its camera twin (in the album), either or both.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Ent {
    pub loc: Option<usize>,
    pub cam: Option<usize>,
}

/// An item's recording key by name: the camera's item and its download agree.
fn nk(it: &Item) -> String {
    key(album::name(&it.uris[0]))
}

/// What source `s` shows in view `v`: its tiles; for the download folder also the album's items not downloaded (nor
/// partly downloaded), for a section of their own. `loc`: the source's local items (the download folder's for the album's sources); `cam`: the
/// album, `have` its items whose files are all in the download folder. A local item and its camera twin (by name) are
/// one tile, the twin's favourite flag the item's.
pub fn ents(
    s: Src,
    loc: &[Item],
    cam: &[Item],
    have: &dyn Fn(&str) -> bool,
    v: &View,
) -> (Vec<Ent>, Vec<Ent>) {
    let mut o = vec![];
    if s.local().is_some() {
        let tw: HashMap<String, usize> = (cam.iter().enumerate())
            .map(|(i, it)| (nk(it), i))
            .collect();
        let t = |it: &Item| tw.get(&nk(it)).copied();
        let l: Vec<Item> = (loc.iter())
            .map(|it| Item {
                fav: t(it).is_some_and(|j| cam[j].fav),
                ..it.clone()
            })
            .collect();
        v.apply(&l, &mut o);
        let main = (o.iter())
            .map(|&i| Ent {
                loc: Some(i),
                cam: t(&loc[i]),
            })
            .collect();
        let mut x = vec![];
        if s == Src::Folder {
            // a twin is the folder's tile, also when some of its files are not downloaded
            let at: HashSet<String> = loc.iter().map(nk).collect();
            v.apply(cam, &mut o);
            x = (o.iter())
                .filter(|&&j| !have(&cam[j].key) && !at.contains(&nk(&cam[j])))
                .map(|&j| Ent {
                    loc: None,
                    cam: Some(j),
                })
                .collect();
        }
        return (main, x);
    }
    let at: HashMap<String, usize> = (loc.iter().enumerate())
        .map(|(i, it)| (nk(it), i))
        .collect();
    v.apply(cam, &mut o);
    let main = (o.into_iter())
        .filter(|&j| s != Src::New || !have(&cam[j].key))
        .map(|j| Ent {
            loc: (have(&cam[j].key))
                .then(|| at.get(&nk(&cam[j])).copied())
                .flatten(),
            cam: Some(j),
        })
        .collect();
    (main, vec![])
}

/// The search's entries: each local item once, whichever of `loc`'s sources list it, with its camera twin (by name),
/// then the album's items with no twin here; per entry the sources it is in (bits of [`Src::bit`]), a twin's camera
/// sources too (Not downloaded while some of its files are not here). `card`: the album is a card's. Returns the local
/// items the entries' `loc` index.
pub fn hits(
    loc: &[Vec<Item>; 3],
    cam: &[Item],
    have: &dyn Fn(&str) -> bool,
    card: bool,
) -> (Vec<Item>, Vec<(Ent, u8)>) {
    let away = |it: &Item| match card {
        true => Src::Card.bit(),
        false if have(&it.key) => Src::Album.bit(),
        false => Src::Album.bit() | Src::New.bit(),
    };
    let (mut cur, mut v, mut at) = (vec![], vec![], HashMap::new());
    for (s, l) in loc.iter().enumerate() {
        for it in l {
            let i = *at.entry(&it.key).or_insert_with(|| {
                cur.push(it.clone());
                v.push((
                    Ent {
                        loc: Some(cur.len() - 1),
                        cam: None,
                    },
                    0,
                ));
                v.len() - 1
            });
            v[i].1 |= 1 << s;
        }
    }
    let tw: HashMap<String, usize> = (cur.iter().enumerate())
        .map(|(i, it)| (nk(it), i))
        .collect();
    for (j, it) in cam.iter().enumerate() {
        match tw.get(&nk(it)) {
            Some(&i) => (v[i].0.cam, v[i].1) = (Some(j), v[i].1 | away(it)),
            None => v.push((
                Ent {
                    loc: None,
                    cam: Some(j),
                },
                away(it),
            )),
        }
    }
    (cur, v)
}

/// A search entry: asks for the pictures of its file (`p`: one of this computer's that is there) and, while it has no
/// file here or its file has none, for its album item's thumbnail's (`it`: the item, the camera's serial or `card`,
/// the thumbnail cache's file of it). What it is judged by: its file's pictures once they are in, else its thumbnail's;
/// `Some(None)` while neither is in, None when neither can be.
fn judge(
    f: &mut find::Find,
    p: Option<PathBuf>,
    it: Option<(&Item, &str, Option<PathBuf>)>,
) -> Option<Option<Id>> {
    let dead = |f: &find::Find, id: &Option<Id>| {
        id.as_ref()
            .is_none_or(|id| matches!(f.emb.get(id), Some(Err(_))))
    };
    let a = p.map(Id::File);
    if let Some(Id::File(p)) = &a {
        f.ask(p)
    }
    let b = it.as_ref().map(|x| Id::Thumb(x.0.key.clone()));
    if let Some((it, sn, at)) = it.filter(|_| dead(f, &a)) {
        f.thumb(it, sn, at)
    }
    let by = [&a, &b].into_iter().flatten().find(|id| f.ok(id)).cloned();
    (by.is_some() || !dead(f, &a) || !dead(f, &b)).then_some(by)
}

/// The matches per source (`bits`: each match's, of [`Src::bit`]), then all, this computer's, the camera's or card's.
fn counts(bits: impl Iterator<Item = u8>) -> [usize; 9] {
    let mut n = [0; 9];
    for b in bits {
        (0..6).filter(|s| b >> s & 1 == 1).for_each(|s| n[s] += 1);
        n[6] += 1;
        n[7] += (b & HERE != 0) as usize;
        n[8] += (b & AWAY != 0) as usize;
    }
    n
}

/// Where each day starts among `dates` (in order): the index and the day (YYYYMMDD); one run when `by` is false.
fn runs(dates: &[u64], by: bool) -> Vec<(usize, u64)> {
    let mut r: Vec<(usize, u64)> = vec![];
    for (i, &d) in dates.iter().enumerate() {
        let k = if by { d / 1_000_000 } else { 0 };
        if r.last().is_none_or(|x| x.1 != k) {
            r.push((i, k))
        }
    }
    r
}

/// A photo decoded and scaled down (box filter) by the whole factor that fits the album's thumbnail box.
fn small(p: &Path) -> Option<(u32, u32, Vec<u8>)> {
    let (px, w, h) = photo::load(p).ok()?;
    let k = (w / album::TW).max(h / (album::TW / 2)).max(1);
    Some(photo::shrink(&px, w, h, k))
}

/// An item asked for (its key, its files, its cache entry), and the answer (its key, its thumbnail).
type Ask = (String, Vec<PathBuf>, Option<PathBuf>);
type Pic = (String, Option<(u32, u32, Vec<u8>)>);

/// Local thumbnails: a thread answers each item asked for, in the order asked: from the thumbnail cache, else from the
/// first of its files with a trailer picture (the album's way for a card: lens file, then proxy), else from its photo
/// decoded; the textures on a shelf as the album keeps its own.
pub struct Pics {
    tx: mpsc::Sender<Ask>,
    rx: mpsc::Receiver<Pic>,
    shelf: Shelf,
    asked: HashSet<String>,
    cache: Cache,
}

impl Pics {
    pub fn new(ctx: &egui::Context, cache: Cache) -> Pics {
        let (tx, rq) = mpsc::channel::<Ask>();
        let (rt, rx) = mpsc::channel();
        let c = ctx.clone();
        thread::Builder::new()
            .name("pics".into())
            .spawn(move || {
                for (k, ps, cp) in rq {
                    let t = cp.as_deref().and_then(Cache::get).or_else(|| {
                        let t = (ps.iter().find_map(|p| crate::disk::thumb(p)))
                            .or_else(|| ps.iter().find(|p| photo::is(p)).and_then(|p| small(p)));
                        if let (Some((w, h, px)), Some(c)) = (&t, &cp) {
                            Cache::put(c, *w, *h, px)
                        }
                        t
                    });
                    if rt.send((k, t)).is_err() {
                        break;
                    }
                    c.request_repaint();
                }
            })
            .expect("pics thread");
        Pics {
            tx,
            rx,
            shelf: Shelf::default(),
            asked: HashSet::new(),
            cache,
        }
    }

    fn ask(&mut self, it: &Item) {
        if !self.shelf.has(&it.key) && self.asked.insert(it.key.clone()) {
            let ps = it.uris.iter().map(PathBuf::from).collect();
            let _ = self
                .tx
                .send((it.key.clone(), ps, self.cache.path("local", it)));
        }
    }

    pub fn tick(&mut self, ctx: &egui::Context) {
        while let Ok((k, t)) = self.rx.try_recv() {
            self.asked.remove(&k);
            self.shelf
                .put(ctx, k, t.map(|(w, h, px)| (w, h, Arc::new(px))), true);
        }
    }

    /// Thumbnails asked for and not answered yet.
    pub fn busy(&self) -> bool {
        !self.asked.is_empty()
    }
}

/// The inputs the tiles were made from; the search's: its words, tag, what came in, scope, order.
type Sig = (
    Src,
    Sort,
    bool,
    Option<Kind>,
    bool,
    u64,
    u64,
    Option<PathBuf>,
    (String, Option<usize>, u64, u8, bool),
);

/// The header controls' width ([`Browse::cw`]) in en-US, so that the first frame has them in place already (in another
/// locale the second).
const CW: f32 = 953.125;

/// The browser's state.
pub struct Browse {
    pub src: Src,
    /// filter and sort as the album's; its name filter is the search field's while the album's items show
    view: View,
    sel: HashSet<String>,
    anchor: Option<usize>,
    /// per local source its items, and its files' facts, as the last look found them
    pub items: [Vec<Item>; 3],
    pub facts: Arc<HashMap<PathBuf, Fact>>,
    /// looks that came in
    pub rev: u64,
    /// the local items the tiles show, the tiles, and the album's not downloaded after them (the download folder's)
    cur: Vec<Item>,
    ents: Vec<Ent>,
    extra: Vec<Ent>,
    sig: Option<Sig>,
    pub pics: Pics,
    /// the tiles' keys in the order drawn (Shift+click's ranges)
    order: Vec<String>,
    /// test hook: the tile to select, by part of a file name; once picked kept in view (the window can change size
    /// after) until the user does something, and whether it was out of view in the last frame
    pub pick: Option<String>,
    reveal: bool,
    hid: bool,
    /// the browser was drawn in the last frame
    pub shown: bool,
    /// the header controls' width (they right-align by it)
    cw: f32,
    /// the note on a card an agent opened (`card_open`), as drawn in the last frame
    pub note: Option<String>,
    /// the menus' Find…: the pass that gives the search field the focus as it draws (`Library::find`; that pass's
    /// alone: one that leaves the browser undrawn, another place shown after it, drops it)
    pub focus: Option<u64>,
    /// the search's scope (bits of [`Src::bit`]); best match first, else the view's order; its matches per source,
    /// then all, this computer's and the camera's (or card's)
    scope: u8,
    best: bool,
    n: [usize; 9],
}

impl Browse {
    pub fn new(ctx: &egui::Context, cache: Cache, src: Src) -> Browse {
        Browse {
            src,
            view: View::default(),
            sel: HashSet::new(),
            anchor: None,
            items: Default::default(),
            facts: Arc::default(),
            rev: 0,
            cur: vec![],
            ents: vec![],
            extra: vec![],
            sig: None,
            pics: Pics::new(ctx, cache),
            order: vec![],
            pick: None,
            reveal: false,
            hid: false,
            shown: false,
            cw: CW,
            note: None,
            focus: None,
            scope: ALL,
            best: true,
            n: [0; 9],
        }
    }

    /// A tile's key: its camera item's, else its local item's.
    fn key<'a>(&'a self, e: Ent, cam: &'a [Item]) -> &'a str {
        match (e.cam, e.loc) {
            (Some(j), _) => &cam[j].key,
            (_, Some(i)) => &self.cur[i].key,
            _ => "",
        }
    }

    /// The tile's item: its local one, else its camera one.
    fn item<'a>(&'a self, e: Ent, cam: &'a [Item]) -> &'a Item {
        match (e.loc, e.cam) {
            (Some(i), _) => &self.cur[i],
            (_, Some(j)) => &cam[j],
            _ => unreachable!("a tile has an item"),
        }
    }

    /// A hook's tile not picked or not in view yet, thumbnails coming (test hook).
    pub fn busy(&self) -> bool {
        self.pick.is_some() || self.reveal && self.hid || self.pics.busy()
    }

    /// The file's trailer facts, if read.
    fn tr(&self, it: &Item) -> Option<&Tr> {
        self.facts.get(Path::new(&it.uris[0]))?.tr.as_ref()
    }
}

/// The file a local item opens from: its first video or photo (a recording's lens file before its proxy).
fn file(it: &Item) -> Option<PathBuf> {
    (it.uris.iter().map(PathBuf::from))
        .find(|p| matches!(ext(p).as_str(), "insv" | "lrv" | "mp4") || photo::is(p))
}

/// A label over footage: `s` on the scrim with its corner `a` at `at`, an icon (`d`) before it; where it went.
fn badge(
    p: &egui::Painter,
    at: egui::Pos2,
    a: Align2,
    s: &str,
    f: FontId,
    d: Option<&str>,
) -> Rect {
    let g = p.layout_no_wrap(t(s).into(), f, TEXT);
    let iw = if d.is_some() { 16.0 } else { 0.0 };
    let r = a.anchor_size(at, vec2(g.size().x + iw + 12.0, g.size().y + 4.0));
    p.rect_filled(r, 5.0, SCRIM);
    if let Some(d) = d {
        let i = Rect::from_center_size(pos2(r.left() + 6.0 + 6.0, r.center().y), vec2(12.0, 12.0));
        icon(p, i, d, 2.0, TEXT);
    }
    p.galley(pos2(r.left() + 6.0 + iw, r.top() + 2.0), g, TEXT);
    r
}

/// Text cut to `w` with an ellipsis.
fn fit(ui: &Ui, s: &str, f: FontId, c: egui::Color32, w: f32) -> Arc<egui::Galley> {
    let mut j = egui::text::LayoutJob::simple_singleline(s.into(), f, c);
    j.wrap = egui::text::TextWrapping::truncate_at_width(w.max(1.0));
    ui.fonts_mut(|x| x.layout_job(j))
}

/// The design's icons (24 × 24 grid).
const PHONE: &str = "M8 3h8a2 2 0 0 1 2 2v14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2z M12 7.5a2.5 2.5 0 1 0 0 5a2.5 2.5 0 1 0 0-5z";
const STACK: &str = "M8 4h12v12 M4 8h12v12H4z";
const SEARCH: &str = "M11 4.5a6.5 6.5 0 1 0 0 13a6.5 6.5 0 1 0 0-13z M16 16l4 4";
const FOLDER: &str = "M4 7a2 2 0 0 1 2-2h4l2 2h6a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2z";
const DOWN: &str = "M12 4v10 M7.5 9.5L12 14l4.5-4.5 M4 19h16";
const STAR: &str = "M12 3.5l2.6 5.3 5.9.9-4.2 4.1 1 5.8-5.3-2.8-5.3 2.8 1-5.8-4.2-4.1 5.9-.9z";
const TICK: &str = "M5 12.5l4.5 4.5L19 7.5";
const AGAIN: &str = "M19 12a7 7 0 1 1-2.05-4.95 M19 4.5v3.5h-3.5";
const BACK: &str = "M15 5l-7 7 7 7";
const CLEAR: &str = "M6 6l12 12 M18 6L6 18";

/// A source's row: its name and count; true when clicked.
fn row(ui: &mut Ui, w: f32, on: bool, name: &str, n: Option<usize>) -> bool {
    let name = t(name);
    let (r, res) = ui.allocate_exact_size(vec2(w, 32.0), Sense::click());
    res.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, name));
    let hot = res.hovered() || res.has_focus();
    let p = ui.painter();
    if on || hot {
        p.rect_filled(r, 7.0, if on { RAISED } else { SURFACE });
    }
    let (f, c) = match on {
        true => (medium(13.0), TEXT),
        false => (FontId::proportional(13.0), if hot { TEXT } else { SECOND }),
    };
    let g = fit(ui, name, f, c, w - 48.0);
    p.galley(pos2(r.left() + 8.0, r.center().y - g.size().y / 2.0), g, c);
    if let Some(n) = n {
        let c = if on { SECOND } else { QUIET };
        p.text(
            pos2(r.right() - 8.0, r.center().y),
            Align2::RIGHT_CENTER,
            n.to_string(),
            FontId::proportional(12.0),
            c,
        );
    }
    res.on_hover_cursor(egui::CursorIcon::PointingHand)
        .clicked()
}

/// Text in the quiet colour, wrapped, indented as the sources' rows.
fn quiet(ui: &mut Ui, s: &str) {
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        ui.add(egui::Label::new(egui::RichText::new(t(s)).color(QUIET)).wrap());
    });
}

/// A group's heading in the sources, indented as their rows.
fn group(ui: &mut Ui, s: &str) {
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        caps(ui, s);
    });
    ui.add_space(4.0);
}

/// A link in the accent colour.
fn link(ui: &mut Ui, s: &str, c: egui::Color32) -> bool {
    let r = ui
        .add(egui::Label::new(egui::RichText::new(t(s)).size(12.0).color(c)).sense(Sense::click()));
    r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

impl Library {
    /// The browser: the header, the sources, the details, the tiles.
    pub(super) fn browse(&mut self, ui: &mut Ui, cam: &mut Cam) {
        self.br.shown = true;
        self.br.pics.tick(ui.ctx());
        // the album's source follows the worker: a card shows once picked or mounted, the camera's album once it goes
        let b = &mut self.br;
        match (b.src, cam.card().is_some()) {
            (Src::Album | Src::New, true) => b.src = Src::Card,
            (Src::Card, false) => b.src = Src::Album,
            _ => {}
        }
        // the tiles index the album, which the camera's tick can have changed since they were made (also while the
        // Library was not drawn): made again before the details read them; the grid's call follows what the head and
        // the sources changed this frame
        self.tiles(cam);
        self.head(ui, cam);
        let wide = ui.available_width() >= 1100.0;
        egui::Panel::left("lib src")
            .resizable(false)
            .exact_size(if wide { 220.0 } else { 180.0 })
            .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(12, 16)))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| self.sources(ui, cam))
            });
        egui::Panel::right("lib info")
            .resizable(false)
            .exact_size(if wide { 320.0 } else { 270.0 })
            .frame(
                egui::Frame::new()
                    .fill(PANEL)
                    .inner_margin(egui::Margin::symmetric(16, 18)),
            )
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink(false)
                    .show(ui, |ui| self.details(ui, cam))
            });
        egui::CentralPanel::no_frame().show(ui, |ui| self.grid(ui, cam));
    }

    /// The header: the title and what shows, then the search, the tag filter, the kinds, the sort and Open file…, on
    /// the title's row when they fit.
    fn head(&mut self, ui: &mut Ui, cam: &Cam) {
        let (mut used, mut back) = (false, false);
        // a card an agent opened (`card_open` through this window's host, as it says) while the album shows it: said,
        // with the way back to the camera
        let agent = (cam.agent_card.as_deref())
            .filter(|c| Some(*c) == cam.card() && self.br.src == Src::Card)
            .map(|c| {
                let v = cam.info.disk.iter().find(|v| v.root == c);
                tr!(
                    "An agent opened card {card}",
                    card = v.map_or_else(|| c.display().to_string(), |v| v.name())
                )
            });
        self.br.note = (agent.as_ref()).map(|s| format!("{s} · {}", t("Back to the camera")));
        egui::Panel::top("lib head")
            .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(20, 14)))
            .show(ui, |ui| {
                if ui.available_width() >= 1180.0 {
                    ui.horizontal(|ui| {
                        // right-aligned by the controls' width in the last frame, which no state of theirs changes;
                        // the title has the rest, cut there
                        let w = ui.available_width() - self.br.cw - ui.spacing().item_spacing.x;
                        ui.vertical(|ui| {
                            ui.set_width(w.max(0.0));
                            self.title(ui, cam)
                        });
                        let r = ui.horizontal(|ui| used = self.controls(ui)).response.rect;
                        self.br.cw = r.width() + 1.0;
                    });
                } else {
                    self.title(ui, cam);
                    ui.add_space(6.0);
                    ui.horizontal_wrapped(|ui| used = self.controls(ui));
                }
                if let Some(e) = &self.err {
                    ui.colored_label(DANGER, e);
                }
                if let Some(s) = &agent {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(egui::RichText::new(s).size(12.0).color(AMBER));
                        ui.label(egui::RichText::new("·").size(12.0).color(QUIET));
                        back = link(ui, "Back to the camera", AMBER) || crate::press::hit("back");
                    });
                }
            });
        if back {
            self.pick_src(Src::Album, None, cam)
        }
        if used && self.find.is_none() {
            self.find = Some(find::Find::new(
                &self.g,
                &self.cx,
                &self.ctx,
                self.fdir.clone(),
            ));
        }
    }

    fn title(&self, ui: &mut Ui, cam: &Cam) {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(
                egui::RichText::new(t("Library"))
                    .font(semibold(20.0))
                    .color(TEXT),
            );
            let s = match self.br.src {
                Src::Card => (cam.info.disk.iter())
                    .find(|v| Some(v.root.as_path()) == cam.card())
                    .map_or(t("Card").into(), |v| v.name()),
                s => t(s.name()).into(),
            };
            let v = &self.br.view;
            let o = SORTS.iter().find(|x| (x.0, x.1) == (v.sort, v.desc));
            let l = match (self.search(), cam.card(), cam.items().is_empty()) {
                (false, ..) => format!("{s} · {}", t(o.map_or("", |x| x.2)).to_lowercase()),
                (_, Some(_), _) => t("Picture search · this computer and the card").into(),
                (_, _, false) => t("Picture search · this computer and the camera").into(),
                _ => t("Picture search · this computer").into(),
            };
            ui.add(egui::Label::new(egui::RichText::new(l).size(12.0).color(QUIET)).truncate());
        });
    }

    /// The header's controls; true when the search or the tag filter was used (the search starts then). While the
    /// search shows, its order is among the sorts and the kinds are gone, their place kept: each control keeps its
    /// width in every state, so none moves, the search field above all while it is typed in.
    pub(super) fn controls(&mut self, ui: &mut Ui) -> bool {
        // as this frame finds them: a letter typed in it shows its clear button, and the search, in the next
        let (search, clear) = (self.search(), !self.query.is_empty());
        let mut used = false;
        ui.spacing_mut().item_spacing.x = 12.0;
        egui::Frame::new()
            .fill(SURFACE)
            .stroke((1.0, LINE))
            .corner_radius(8)
            .inner_margin(egui::Margin::symmetric(10, 2))
            .show(ui, |ui| {
                ui.set_height(28.0);
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let (r, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
                    icon(ui.painter(), r, SEARCH, 2.0, QUIET);
                    // the clear button takes its 16 and the gap from the field
                    let w = if clear { 210.0 } else { 234.0 };
                    let te = egui::TextEdit::singleline(&mut self.query)
                        .frame(egui::Frame::NONE)
                        // without the frame's margin the line is shorter than the theme's 30 px floor: centre it
                        .align(egui::Align2::LEFT_CENTER)
                        .hint_text(t("Search pictures"))
                        .desired_width(w);
                    let tip = "Ranks the recordings and photos on this computer, the camera and a card by how well \
                               their pictures match the words (an AI image-text model; the camera's by their \
                               thumbnails; the first search looks at each once); file names holding the words come \
                               first";
                    let r = ui.add(te).on_hover_text(t(tip));
                    // the menus' Find… focuses it in its pass, no use (the first word typed starts the search); the
                    // test hook's `press=search` as a click does, a use
                    let find = self.br.focus.take() == Some(ui.ctx().cumulative_pass_nr());
                    let hit = crate::press::hit("search");
                    if find || hit {
                        r.request_focus()
                    }
                    used = r.changed() || r.gained_focus() && (hit || !find);
                    if clear {
                        let (r, res) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::click());
                        let c = if res.hovered() { TEXT } else { SECOND };
                        icon(ui.painter(), r.shrink(1.0), CLEAR, 2.0, c);
                        res.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::Button, true, t("Clear the search"))
                        });
                        if res.on_hover_text(t("Clear the search")).clicked() {
                            self.query.clear()
                        }
                    }
                });
            });
        egui::ComboBox::from_id_salt("tag")
            .selected_text(t(self.tag.map_or("Any tag", |i| find::TAGS[i].0)))
            .show_ui(ui, |ui| {
                used |= ui
                    .selectable_value(&mut self.tag, None, t("Any tag"))
                    .clicked();
                for (i, g) in find::TAGS.iter().enumerate() {
                    used |= ui
                        .selectable_value(&mut self.tag, Some(i), t(g.0))
                        .clicked();
                }
            });
        let b = &mut self.br;
        let v = &mut b.view;
        let (fill, line) = match search {
            false => (SURFACE, LINE),
            true => (egui::Color32::TRANSPARENT, egui::Color32::TRANSPARENT),
        };
        egui::Frame::new()
            .fill(fill)
            .stroke((1.0, line))
            .corner_radius(9)
            .inner_margin(3)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    if search {
                        ui.set_invisible()
                    }
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for (k, f, s) in [
                        (None, false, "All"),
                        (Some(Kind::Video), false, "Videos"),
                        (Some(Kind::Photo), false, "Photos"),
                        (None, true, "Favorites"),
                    ] {
                        if ui
                            .selectable_label((v.kind, v.fav) == (k, f), t(s))
                            .clicked()
                        {
                            (v.kind, v.fav) = (k, f)
                        }
                    }
                })
            });
        let best = search && b.best;
        let o = SORTS.iter().find(|x| (x.0, x.1) == (v.sort, v.desc));
        let n = if best {
            "Best match first"
        } else {
            o.map_or("", |x| x.2)
        };
        // as wide as its longest, Best match first
        egui::ComboBox::from_id_salt("sort")
            .width(140.0)
            .selected_text(t(n))
            .show_ui(ui, |ui| {
                if search && ui.selectable_label(best, t("Best match first")).clicked() {
                    b.best = true
                }
                for (s, d, n) in SORTS {
                    let on = !best && (v.sort, v.desc) == (s, d);
                    if ui.selectable_label(on, t(n)).clicked() {
                        (v.sort, v.desc) = (s, d);
                        b.best &= !search
                    }
                }
            });
        if btn(ui, Some(FOLDER), "Open file…", false, false, None, true).clicked() {
            self.dialog()
        }
        used
    }

    /// The sources: this computer's, the camera's (its state while it is not connected), the cards'. While the search
    /// shows: its matches first, each source's matches (a click shows those), the tags.
    fn sources(&mut self, ui: &mut Ui, cam: &mut Cam) {
        ui.spacing_mut().item_spacing.y = 2.0;
        let (w, src, search) = (ui.available_width(), self.br.src, self.search());
        let (n, scope) = (self.br.n, self.br.scope);
        let at = |s: Src| match search {
            true => scope == s.bit(),
            false => src == s,
        };
        let mut go: Option<(Src, Option<PathBuf>)> = None;
        if search {
            group(ui, "Search");
            if row(ui, w, scope == ALL, "Matches", Some(n[6])) {
                self.br.scope = ALL
            }
            ui.add_space(18.0);
        }
        group(ui, "This computer");
        for (s, i) in [(Src::Folder, 0), (Src::Exports, 1), (Src::Recent, 2)] {
            let k = if search { n[i] } else { self.br.items[i].len() };
            if row(ui, w, at(s), s.name(), Some(k)) {
                go = Some((s, None))
            }
        }
        ui.add_space(18.0);
        let i = &cam.info;
        let on = matches!(i.conn, Conn::On | Conn::Connecting);
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            caps(ui, "Insta360 X5");
            let dot = match i.conn {
                Conn::On => Some(GREEN),
                Conn::Connecting => Some(QUIET),
                Conn::Off => None,
            };
            if let Some(c) = dot {
                let (r, _) = ui.allocate_exact_size(vec2(6.0, 6.0), Sense::hover());
                ui.painter().circle_filled(r.center(), 3.0, c);
            }
            if on || cam.card().is_some() {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_space(6.0);
                    let (r, res) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::click());
                    let c = if res.hovered() { TEXT } else { QUIET };
                    icon(ui.painter(), r, AGAIN, 2.0, c);
                    if res.on_hover_text(t("List the files again")).clicked() {
                        cam.refresh()
                    }
                });
            }
        });
        ui.add_space(4.0);
        if on {
            let mine = cam.card().is_none();
            let k = |s: Src| {
                mine.then(|| match search {
                    true => n[s as usize],
                    false => (cam.items().iter())
                        .filter(|it| s == Src::Album || !cam.have(&it.key))
                        .count(),
                })
            };
            for (s, name) in [(Src::Album, "Album"), (Src::New, "Not downloaded")] {
                if row(ui, w, at(s), name, k(s)) {
                    go = Some((s, None))
                }
            }
            if let Some(s) = &i.storage {
                ui.add_space(10.0);
                let (r, _) = ui.allocate_exact_size(vec2(w, 4.0), Sense::hover());
                let r = r.shrink2(vec2(8.0, 0.0));
                let used = 1.0 - s.free as f32 / s.total.max(1) as f32;
                ui.painter().rect_filled(r, 2.0, LINE);
                let mut u = r;
                u.set_width(r.width() * used.clamp(0.0, 1.0));
                ui.painter().rect_filled(u, 2.0, SECOND);
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    let t = egui::RichText::new(camera::storage(s))
                        .size(12.0)
                        .color(QUIET);
                    ui.add(egui::Label::new(t).wrap());
                });
            }
        } else {
            let s = match i.plug {
                None if i.disk.is_empty() => "Not connected".into(),
                _ => camera::status(i),
            };
            quiet(ui, &s);
        }
        ui.add_space(18.0);
        group(ui, "Card reader");
        for v in &cam.info.disk {
            let mine = cam.card() == Some(v.root.as_path());
            let k = if search { n[5] } else { cam.items().len() };
            if row(ui, w, at(Src::Card) && mine, &v.name(), mine.then_some(k)) {
                go = Some((Src::Card, Some(v.root.clone())))
            }
        }
        if cam.info.disk.is_empty() {
            ui.add_space(6.0);
            quiet(ui, "No card inserted");
        }
        if search {
            ui.add_space(18.0);
            group(ui, "Tags");
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                ui.add_space(8.0);
                for (i, g) in find::TAGS.iter().enumerate() {
                    let on = self.tag == Some(i);
                    let (c, f, l) = if on {
                        (TEXT, RAISED, LINE)
                    } else {
                        (SECOND, SURFACE, DIVIDER)
                    };
                    let b =
                        egui::Button::new(egui::RichText::new(t(g.0)).font(medium(11.0)).color(c))
                            .fill(f)
                            .stroke((1.0, l))
                            .corner_radius(5)
                            .min_size(vec2(0.0, 24.0));
                    if ui.add(b).clicked() {
                        self.tag = (!on).then_some(i)
                    }
                }
            });
        }
        if let Some((s, c)) = go {
            self.pick_src(s, c, cam);
            if search {
                self.br.scope = s.bit()
            }
        }
    }

    /// Shows source `s` (a card: the one at `card`).
    fn pick_src(&mut self, s: Src, card: Option<PathBuf>, cam: &Cam) {
        match s {
            Src::Album | Src::New => cam.source(None),
            Src::Card => cam.source(card),
            _ => {}
        }
        if s != self.br.src {
            (self.br.src, self.br.anchor) = (s, None);
            self.br.sel.clear();
        }
    }

    /// The camera's album in the browser (the Wireless pane's connect).
    pub fn album(&mut self) {
        (self.viewing, self.br.src) = (false, Src::Album);
    }

    /// The search shows: words or a tag.
    fn search(&self) -> bool {
        !self.query.trim().is_empty() || self.tag.is_some()
    }

    /// Makes the tiles again when what they come from changed: the source, the view, the album, a look, the search.
    fn tiles(&mut self, cam: &Cam) {
        let search = self.search();
        let b = &self.br;
        let sig: Sig = (
            b.src,
            b.view.sort,
            b.view.desc,
            b.view.kind,
            b.view.fav,
            cam.rev,
            b.rev,
            cam.card().map(Path::to_path_buf),
            match (search, &self.find) {
                (true, Some(f)) => (self.query.clone(), self.tag, f.rev, b.scope, b.best),
                _ => Default::default(),
            },
        );
        if b.sig.as_ref() == Some(&sig) {
            return;
        }
        if search {
            self.found(cam)
        } else {
            let b = &mut self.br;
            b.cur = b.items[b.src.local().unwrap_or(0)].clone();
            (b.ents, b.extra) = ents(b.src, &b.cur, cam.items(), &|k| cam.have(k), &b.view);
        }
        let b = &mut self.br;
        let keys: HashSet<String> = (b.ents.iter().chain(&b.extra))
            .map(|&e| b.key(e, cam.items()).to_owned())
            .collect();
        b.sel.retain(|k| keys.contains(k));
        b.sig = Some(sig);
    }

    /// The search's tiles: its entries ([`hits`]) asked for, a local file by its pictures, an album item with none
    /// here (or whose file has none) by its thumbnail; those judged, or still to be, with the tag, in the scope, best
    /// match first (names holding the words before the rest) or in the view's order; the matches per source.
    fn found(&mut self, cam: &Cam) {
        let (items, card) = (cam.items(), cam.card().is_some());
        let (cur, hs) = hits(&self.br.items, items, &|k| cam.have(k), card);
        let sn = match (card, &cam.info.id) {
            (true, _) => "card",
            (_, Some(i)) => &i.serial[..],
            _ => "",
        };
        let (q, t) = (
            self.query.trim().to_lowercase(),
            self.tag.map_or(0, |t| 1 << t),
        );
        let (b, gone) = (&mut self.br, &self.gone);
        let Some(f) = &mut self.find else {
            (b.cur, b.ents, b.extra) = Default::default();
            return;
        };
        let mut m: Vec<(Ent, u8, Option<f32>, bool)> = vec![];
        for (e, bits) in hs {
            let here = e
                .loc
                .filter(|&i| cur[i].uris.iter().any(|u| !gone.contains(Path::new(u))));
            let it = e
                .cam
                .map(|j| (&items[j], sn, b.pics.cache.path(sn, &items[j])));
            let Some(by) = judge(f, here.and_then(|i| file(&cur[i])), it) else {
                continue;
            };
            if by
                .as_ref()
                .map_or(0, |id| f.tag.get(id).copied().unwrap_or(0))
                & t
                != t
            {
                continue;
            }
            let it = match e.loc {
                Some(i) => &cur[i],
                None => &items[e.cam.unwrap_or_default()],
            };
            let named = !q.is_empty()
                && (it.uris.iter()).any(|u| album::name(u).to_lowercase().contains(&q));
            m.push((e, bits, by.and_then(|id| f.score(&id)), named));
        }
        let n = counts(m.iter().map(|x| x.1));
        m.retain(|x| x.1 & b.scope != 0);
        if b.best && !q.is_empty() {
            let s = |x: &(Ent, u8, Option<f32>, bool)| x.2.unwrap_or(f32::MIN);
            m.sort_by(|x, y| y.3.cmp(&x.3).then(s(y).total_cmp(&s(x))));
        } else {
            let its: Vec<Item> = (m.iter())
                .map(|x| match x.0.loc {
                    Some(i) => cur[i].clone(),
                    None => items[x.0.cam.unwrap_or_default()].clone(),
                })
                .collect();
            let v = View {
                kind: None,
                fav: false,
                find: String::new(),
                ..b.view.clone()
            };
            let mut o = vec![];
            v.apply(&its, &mut o);
            m = o.into_iter().map(|i| m[i]).collect();
        }
        (b.cur, b.ents, b.extra, b.n) = (cur, m.into_iter().map(|x| x.0).collect(), vec![], n);
    }

    /// What a match is judged by: its file's pictures once they are in, else its thumbnail's (None: neither yet).
    fn by(&self, e: Ent, cam: &[Item]) -> Option<Id> {
        let f = self.find.as_ref()?;
        let a = e.loc.and_then(|i| file(&self.br.cur[i])).map(Id::File);
        let b = e.cam.map(|j| Id::Thumb(cam[j].key.clone()));
        [a, b].into_iter().flatten().find(|id| f.ok(id))
    }

    /// The name of what a match looks like (a near-duplicate's file or album item, without its extension), never
    /// its own twin.
    fn like(&self, e: Ent, cam: &[Item]) -> Option<String> {
        let d = self.find.as_ref()?.dup.get(&self.by(e, cam)?)?;
        let n = match d {
            Id::File(p) if e.loc.and_then(|i| file(&self.br.cur[i])).as_ref() != Some(p) => {
                p.file_name()?.to_str()?
            }
            Id::Thumb(k) if e.cam.is_none_or(|j| cam[j].key != *k) => album::name(
                cam.iter()
                    .find(|it| it.key == *k)
                    .map_or(k, |it| &it.uris[0]),
            ),
            _ => return None,
        };
        Some(n.rsplit_once('.').map_or(n, |s| s.0).into())
    }

    /// The tiles, grouped by day when sorted by date; the album's not downloaded after the download folder's.
    fn grid(&mut self, ui: &mut Ui, cam: &mut Cam) {
        self.tiles(cam);
        let search = self.search();
        // after the tiles asked for the album's new items: their thumbnails that came this frame go to the worker
        if let Some(f) = &mut self.find {
            f.tick();
            f.text(&self.query);
        }
        // test hook: the tile to select; among the search's matches once it settled (until then a match can go); the
        // details drew before it, so this frame counts as one it was out of view in
        let mut picked = false;
        if let Some(n) = (self.br.pick.clone())
            .filter(|_| !search || self.find.as_ref().is_none_or(|f| f.done()))
        {
            let b = &mut self.br;
            let at = (b.ents.iter().chain(&b.extra))
                .find(|&&e| b.item(e, cam.items()).uris.iter().any(|u| u.contains(&n)))
                .copied();
            if let Some(e) = at {
                let k = b.key(e, cam.items()).to_owned();
                (b.sel, b.pick, b.reveal, picked) = (HashSet::from([k]), None, true, true);
            }
        }
        let (ents, extra) = (self.br.ents.clone(), self.br.extra.clone());
        let mods = ui.input(|i| i.modifiers);
        let (mut click, mut open, mut exp, mut add) = (None, None, None, None);
        let (mut want, mut order, mut show_new, mut scope) = (vec![], vec![], false, None);
        let acted =
            ui.input(|i| i.pointer.any_pressed() || i.smooth_scroll_delta != egui::Vec2::ZERO);
        let (reveal, mut hid) = (self.br.reveal && !acted, picked);
        let whole = search || self.br.view.sort != Sort::Date;
        let (gap, row_gap) = (14.0, 18.0);
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| {
                egui::Frame::new()
                    .inner_margin(egui::Margin {
                        left: 20,
                        right: 20,
                        top: 18,
                        bottom: 24,
                    })
                    .show(ui, |ui| {
                        let w = ui.available_width();
                        let cols = ((w + gap) / (200.0 + gap)).floor().max(1.0) as usize;
                        let tw = (w - gap * (cols - 1) as f32) / cols as f32;
                        let f = self.find.as_ref().filter(|_| search);
                        let th = tw / 2.0 + 6.0 + 20.0 + 18.0 + if search { 24.0 } else { 0.0 };
                        if search {
                            scope = self.found_head(ui, cam);
                        }
                        if let Some(f) = f.filter(|f| !f.wait.is_empty()) {
                            ui.weak(trn!(
                                f.wait.len(),
                                "Looking at the pictures of {n} item…",
                                "Looking at the pictures of {n} items…",
                                n = f.wait.len()
                            ));
                            ui.add_space(8.0);
                        }
                        let (b, items) = (&self.br, cam.items());
                        if ents.is_empty() && extra.is_empty() {
                            let s = self.empty(cam, search);
                            ui.add_space(40.0);
                            ui.vertical_centered(|ui| {
                                ui.set_max_width(420.0);
                                ui.add(
                                    egui::Label::new(egui::RichText::new(s).color(SECOND)).wrap(),
                                );
                            });
                            return;
                        }
                        // a section: its heading (and its summary, or a link), its tiles in rows; `away`: the album's
                        // items not downloaded, after the download folder's
                        let mut section = |ui: &mut Ui,
                                           h: &str,
                                           sum: &str,
                                           more: Option<String>,
                                           es: &[Ent],
                                           away: bool| {
                            // the search's heading is its own
                            if !h.is_empty() {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new(t(h)).font(semibold(14.0)).color(TEXT),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| match &more {
                                            Some(l) => show_new |= link(ui, l, AMBER),
                                            None => drop(ui.label(
                                                egui::RichText::new(sum).size(12.0).color(QUIET),
                                            )),
                                        },
                                    );
                                });
                                ui.add_space(8.0);
                            }
                            for line in es.chunks(cols) {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = gap;
                                    for &e in line {
                                        let it = b.item(e, items);
                                        let k = b.key(e, items).to_owned();
                                        let gone = e.cam.is_none()
                                            && it
                                                .uris
                                                .iter()
                                                .all(|u| self.gone.contains(Path::new(u)));
                                        let sense =
                                            if gone { Sense::hover() } else { Sense::click() };
                                        let (r, res) = ui.allocate_exact_size(vec2(tw, th), sense);
                                        let n = album::name(&it.uris[0]);
                                        res.widget_info(|| {
                                            egui::WidgetInfo::labeled(egui::Role::Button, !gone, n)
                                        });
                                        let idx = order.len();
                                        order.push(k.clone());
                                        if reveal
                                            && b.sel.contains(&k)
                                            && !ui.clip_rect().contains_rect(r)
                                        {
                                            ui.scroll_to_rect(r, Some(egui::Align::Center));
                                            hid = true
                                        }
                                        if ui.is_rect_visible(r) {
                                            // the album's picture first: the worker has it already
                                            let c = e.cam.and_then(|j| cam.thumb(&items[j].key));
                                            let t = match (c, e.loc) {
                                                (Some(Some(t)), _) => Some(Some(t)),
                                                (_, Some(i)) => {
                                                    let l = &b.cur[i];
                                                    let t = b.pics.shelf.get(&l.key);
                                                    if t.is_none() {
                                                        want.push((None, Some(l.clone())))
                                                    }
                                                    t
                                                }
                                                (c, None) => {
                                                    if c.is_none() {
                                                        want.push((Some(k.clone()), None))
                                                    }
                                                    c
                                                }
                                            };
                                            let s = b.sel.contains(&k);
                                            // the search's matches from the camera as its items not downloaded
                                            let away = away || search && e.loc.is_none();
                                            self.tile(
                                                ui,
                                                r,
                                                e,
                                                it,
                                                t,
                                                s,
                                                (away, whole || away),
                                                !gone,
                                                f,
                                                cam,
                                            );
                                        }
                                        let tip = it
                                            .uris
                                            .iter()
                                            .map(|u| album::name(u))
                                            .collect::<Vec<_>>();
                                        let res = match gone {
                                            true => res.on_hover_text(tr!(
                                                "{file}: not there (on a card that is not mounted?)",
                                                file = it.uris[0]
                                            )),
                                            false => res.on_hover_text(tip.join("\n")),
                                        };
                                        if res.double_clicked() {
                                            open = Some(e)
                                        } else if res.clicked() {
                                            click = Some(idx)
                                        }
                                        // the lists' menu
                                        if let Some(i) = e.loc {
                                            let (p, v) = (
                                                PathBuf::from(&b.cur[i].uris[0]),
                                                b.cur[i].kind == Kind::Video,
                                            );
                                            res.context_menu(|ui| {
                                                if ui.button(t("Export…")).clicked() {
                                                    exp = Some(p.clone());
                                                }
                                                if v && ui.button(t("Add to editor")).clicked() {
                                                    add = Some(p.clone());
                                                }
                                            });
                                        }
                                    }
                                });
                                ui.add_space(row_gap - ui.spacing().item_spacing.y);
                            }
                        };
                        let by = b.view.sort == Sort::Date && !search;
                        let dates: Vec<u64> = ents.iter().map(|&e| b.item(e, items).date).collect();
                        let rs = runs(&dates, by);
                        for (k, &(a, d)) in rs.iter().enumerate() {
                            let es = &ents[a..rs.get(k + 1).map_or(ents.len(), |x| x.0)];
                            let h = match (search, by) {
                                (true, _) => String::new(),
                                (_, true) => day(d * 1_000_000),
                                _ => tr!("{n} items", n = es.len()),
                            };
                            let nv = es
                                .iter()
                                .filter(|&&e| b.item(e, items).kind == Kind::Video)
                                .count();
                            let mut s = vec![];
                            if nv > 0 {
                                s.push(trn!(nv, "{n} video", "{n} videos", n = nv))
                            }
                            let np = es.len() - nv;
                            if np > 0 {
                                s.push(trn!(np, "{n} photo", "{n} photos", n = np))
                            }
                            let bytes: u64 = es.iter().map(|&e| self.bytes(e, items)).sum();
                            let sum = format!("{} · {}", s.join(", "), camera::mb(bytes));
                            section(ui, &h, &sum, None, es, false);
                        }
                        if !extra.is_empty() {
                            ui.add_space(10.0);
                            let h = match cam.card() {
                                Some(_) => "On the card, not imported",
                                None => "On the camera, not downloaded",
                            };
                            let more =
                                (extra.len() > cols).then(|| tr!("Show all {n}", n = extra.len()));
                            section(ui, h, "", more, &extra[..extra.len().min(cols)], true);
                        }
                    });
            });
        if let Some(s) = scope {
            self.br.scope = s
        }
        if show_new {
            let s = if cam.card().is_some() {
                Src::Card
            } else {
                Src::New
            };
            self.pick_src(s, cam.card().map(Path::to_path_buf), cam);
        }
        // the thumbnails missing on screen: the album's from its worker, the local ones from ours
        let mut cw = vec![];
        for w in want {
            match w {
                (Some(k), _) => cw.push(k),
                (_, Some(it)) => self.br.pics.ask(&it),
                _ => {}
            }
        }
        cam.drawn(cw);
        self.br.pics.shelf.end();
        let b = &mut self.br;
        (b.order, b.reveal, b.hid) = (order, reveal, hid);
        if let Some(k) = click {
            // the album's selection: a click picks one, Ctrl+click adds or takes out, Shift+click adds the range from
            // the last click
            let key = b.order[k].clone();
            match (mods.command, mods.shift, b.anchor) {
                (true, ..) => {
                    if !b.sel.remove(&key) {
                        b.sel.insert(key);
                    }
                }
                (_, true, Some(a)) => {
                    let (a, z) = (a.min(k), a.max(k).min(b.order.len() - 1));
                    b.sel.extend(b.order[a..=z].iter().cloned());
                }
                _ => b.sel = HashSet::from([key]),
            }
            if !mods.shift {
                b.anchor = Some(k);
            }
        }
        if let Some(e) = open {
            self.open_ent(e, cam)
        }
        if add.is_some() {
            self.add = add;
        }
        if let Some(p) = exp {
            self.export(&p)
        }
    }

    /// The search's heading: what it looks for, its scopes with their matches (all, this computer's, the camera's or
    /// the card's), how it orders and judges them; a scope picked.
    fn found_head(&self, ui: &mut Ui, cam: &Cam) -> Option<u8> {
        let (b, q) = (&self.br, self.query.trim());
        let h = match (q, self.tag) {
            ("", Some(i)) => tr!("Tagged “{tag}”", tag = t(find::TAGS[i].0)),
            (q, _) => tr!("Matches for “{words}”", words = q),
        };
        let away = if cam.card().is_some() {
            "Card"
        } else {
            "Camera"
        };
        let mut pick = None;
        let mut segs = |ui: &mut Ui| {
            egui::Frame::new()
                .fill(SURFACE)
                .stroke((1.0, LINE))
                .corner_radius(9)
                .inner_margin(3)
                .show(ui, |ui| {
                    // wrapped rather than wider than the column
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        let mut v = [
                            (ALL, "All", b.n[6]),
                            (HERE, "This computer", b.n[7]),
                            (AWAY, away, b.n[8]),
                        ];
                        // right-aligned beside the heading: laid out from the right
                        if ui.layout().prefer_right_to_left() {
                            v.reverse()
                        }
                        for (s, name, n) in v {
                            let on = b.scope == s;
                            let mut j = egui::text::LayoutJob::default();
                            let c = if on { TEXT } else { SECOND };
                            j.append(t(name), 0.0, egui::TextFormat::simple(medium(12.0), c));
                            let f = egui::TextFormat::simple(FontId::proportional(12.0), QUIET);
                            j.append(&n.to_string(), 6.0, f);
                            if ui.selectable_label(on, j).clicked() {
                                pick = Some(s)
                            }
                        }
                    })
                });
        };
        let hl = |ui: &mut Ui| {
            let r = egui::RichText::new(&h).font(semibold(14.0)).color(TEXT);
            ui.add(egui::Label::new(r).truncate())
        };
        // beside the heading when there is room
        if ui.available_width() >= 600.0 {
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    segs(ui);
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), hl);
                });
            });
        } else {
            hl(ui);
            ui.add_space(4.0);
            ui.horizontal(segs);
        }
        let o = SORTS
            .iter()
            .find(|x| (x.0, x.1) == (b.view.sort, b.view.desc));
        let o = match b.best && !q.is_empty() {
            true => t("Best match first; file names holding the words before the rest.").into(),
            false => tr!("{order}.", order = t(o.map_or("", |x| x.2))),
        };
        let s = tr!(
            "{order} On this computer each recording and photo is judged by a few of its pictures; on the camera \
             or a card by its thumbnail, until it is downloaded. An AEB shot counts once. The number is how well the \
             pictures match the words; ≈ marks one that looks like another.",
            order = o
        );
        ui.add_space(6.0);
        ui.add(egui::Label::new(egui::RichText::new(s).size(12.0).color(QUIET)).wrap());
        ui.add_space(14.0);
        pick
    }

    /// What the grid says when it has no tiles.
    fn empty(&self, cam: &Cam, search: bool) -> String {
        let (i, v) = (&cam.info, &self.br.view);
        let filtered = v.kind.is_some() || v.fav || !v.find.is_empty();
        let any = self.br.items.iter().any(|v| !v.is_empty()) || !cam.items().is_empty();
        t(match self.br.src {
            _ if search => match &self.find {
                Some(f) if !f.wait.is_empty() => "Looking at the pictures…",
                _ => "Nothing matches.",
            },
            _ if filtered && any => "Nothing here matches the filter.",
            Src::Folder => {
                "Nothing in the x5desk folder yet: download from the camera, import a card, or open a file with \
                 Open file…"
            }
            Src::Exports => "No exports in the export folder yet.",
            Src::Recent => "Nothing opened yet.",
            Src::New if !cam.items().is_empty() => "Everything on the camera is downloaded.",
            Src::Card => "No camera files on this card.",
            _ => match i.conn {
                Conn::On if i.busy => "The camera is capturing.",
                Conn::On => "No files on the camera.",
                Conn::Connecting => "Connecting…",
                Conn::Off => {
                    "Connect the camera to see its files: by USB in app mode, by USB as a disk (mass storage), or \
                     over Wi-Fi (Camera › Wireless)."
                }
            },
        })
        .into()
    }

    /// A tile's bytes: its local files', else its camera item's first file's.
    fn bytes(&self, e: Ent, cam: &[Item]) -> u64 {
        match e.loc {
            Some(i) => (self.br.cur[i].uris.iter())
                .filter_map(|u| self.br.facts.get(Path::new(u)).map(|f| f.len))
                .sum(),
            None => e.cam.map_or(0, |j| cam[j].size),
        }
    }

    /// A tile: the thumbnail (`t`: none while it comes, `Some(None)` when there is none) with its labels, time (with
    /// the day when `away.1`: no day's heading above) and size, a line of what it is; a search's match (`f`) with its
    /// score, where it is and what it was judged by, its tags and near-duplicate. `away.0`: the album's item not
    /// downloaded, after the folder's (or among the matches); `on`: there.
    #[allow(clippy::too_many_arguments)]
    fn tile(
        &self,
        ui: &Ui,
        r: Rect,
        e: Ent,
        it: &Item,
        th: Option<Option<&egui::TextureHandle>>,
        sel: bool,
        (away, whole): (bool, bool),
        on: bool,
        f: Option<&find::Find>,
        cam: &Cam,
    ) {
        let p = ui.painter_at(r.expand(4.0));
        let img = Rect::from_min_size(r.min, vec2(r.width(), r.width() / 2.0));
        p.rect_filled(img, 8.0, RAISED);
        let dim = |c: egui::Color32| if on { c } else { c.gamma_multiply(0.4) };
        match th {
            Some(Some(t)) => {
                let s = t.size_vec2();
                // flat photos (4096 × 4096, 5056 × 2144) keep their aspect inside the 2:1 box
                let fitted = Rect::from_center_size(
                    img.center(),
                    s * (img.width() / s.x).min(img.height() / s.y),
                );
                let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                let tint = dim(egui::Color32::WHITE.gamma_multiply(if away { 0.85 } else { 1.0 }));
                p.image(t.id(), fitted, uv, tint);
            }
            t => {
                let s = if t.is_some() { "no thumbnail" } else { "…" };
                p.text(
                    img.center(),
                    Align2::CENTER_CENTER,
                    crate::l10n::t(s),
                    FontId::proportional(12.0),
                    QUIET,
                );
            }
        }
        let pad = vec2(6.0, 6.0);
        if it.brackets > 0 {
            let s = tr!("AEB · {n} brackets", n = it.brackets);
            badge(
                &p,
                img.right_bottom() - pad,
                Align2::RIGHT_BOTTOM,
                &s,
                medium(11.0),
                Some(STACK),
            );
        } else if it.kind == Kind::Video && it.ms > 0 {
            let mono = FontId::new(11.0, egui::FontFamily::Name("mono-medium".into()));
            badge(
                &p,
                img.right_bottom() - pad,
                Align2::RIGHT_BOTTOM,
                &camera::dur(it.ms),
                mono,
                None,
            );
        }
        let k = e.cam.map(|j| &cam.items()[j]);
        if away {
            let s = if cam.card().is_some() {
                "On the card"
            } else {
                "On camera"
            };
            badge(
                &p,
                img.left_top() + pad,
                Align2::LEFT_TOP,
                s,
                medium(11.0),
                Some(PHONE),
            );
        } else if f.is_none() && k.is_some() && e.loc.is_some() && self.br.src.local().is_none() {
            badge(
                &p,
                img.left_top() + pad,
                Align2::LEFT_TOP,
                "Downloaded",
                medium(11.0),
                Some(TICK),
            );
        }
        // a match's score, the favourite's star before it
        let by = f.and_then(|_| self.by(e, cam.items()));
        let mut corner = img.right_top() + vec2(-pad.x, pad.y);
        if let Some(x) = f.zip(by.as_ref()).and_then(|(f, id)| f.score(id)) {
            let mono = FontId::new(11.0, egui::FontFamily::Name("mono-medium".into()));
            let b = badge(
                &p,
                corner,
                Align2::RIGHT_TOP,
                &format!("{x:.2}"),
                mono,
                None,
            );
            corner.x = b.left() - 4.0;
        }
        if it.fav || k.is_some_and(|k| k.fav) {
            badge(
                &p,
                corner,
                Align2::RIGHT_TOP,
                "★",
                FontId::proportional(11.0),
                None,
            );
        }
        if sel {
            p.rect_stroke(
                img.expand(2.0),
                10.0,
                (2.0, AMBER),
                egui::StrokeKind::Outside,
            );
        }
        // the time (with its day where no day's heading is above), the size
        let mut y = img.bottom() + 6.0;
        let at = if whole { short(it.date) } else { hm(it.date) };
        let sz = match (self.bytes(e, cam.items()), e.loc) {
            (0, _) => String::new(),
            (_, None) if it.uris.len() > 1 && it.kind != Kind::Video => {
                tr!("{n} files", n = it.uris.len())
            }
            (b, _) => camera::mb(b),
        };
        // a match: what it is first
        let sz = match (f, it.kind) {
            (None, _) => sz,
            (_, Kind::Video) => [t("video"), &sz].join(" · "),
            _ => [t("photo"), &sz].join(" · "),
        };
        let g = p.layout_no_wrap(sz, FontId::proportional(12.0), dim(QUIET));
        let sw = g.size().x;
        p.galley(pos2(r.right() - sw, y + 1.0), g, QUIET);
        p.galley(
            pos2(r.left(), y),
            fit(ui, &at, semibold(13.0), dim(TEXT), r.width() - sw - 8.0),
            TEXT,
        );
        y += 20.0;
        // a match: where it is and, if not by its file's pictures, by its thumbnail
        let l = match (f, e.loc, &by) {
            (None, ..) => line(it, self.br.tr(it)),
            (_, Some(_), Some(Id::File(_)) | None) => {
                [t("This computer"), &nick(album::name(&it.uris[0]))].join(" · ")
            }
            (_, Some(_), _) => [t("This computer"), t("by its thumbnail")].join(" · "),
            _ if cam.card().is_some() => [t("On the card"), t("by its thumbnail")].join(" · "),
            _ => [t("On camera"), t("by its thumbnail")].join(" · "),
        };
        p.galley(
            pos2(r.left(), y),
            fit(ui, &l, FontId::proportional(12.0), dim(QUIET), r.width()),
            QUIET,
        );
        y += 22.0;
        // a match's tags and near-duplicate, once known
        let (Some(f), Some(id)) = (f, &by) else {
            return;
        };
        let m = f.tag.get(id).copied().unwrap_or(0);
        let mut chips: Vec<(String, bool)> = (0..find::TAGS.len())
            .filter(|i| m >> i & 1 == 1)
            .map(|i| (t(find::TAGS[i].0).into(), false))
            .collect();
        if let Some(n) = self.like(e, cam.items()) {
            chips.push((
                format!("≈ {}", nick(&n).rsplit(' ').next().unwrap_or("")),
                true,
            ));
        }
        let mut x = r.left();
        for (s, dup) in chips {
            let g = p.layout_no_wrap(
                s,
                FontId::proportional(11.0),
                if dup { TEXT } else { SECOND },
            );
            let c = Rect::from_min_size(pos2(x, y), g.size() + vec2(12.0, 4.0));
            if c.right() > r.right() {
                break;
            }
            match dup {
                true => p.rect_stroke(c, 4.0, (1.0, LINE), egui::StrokeKind::Inside),
                false => p.rect(c, 4.0, SURFACE, (1.0, DIVIDER), egui::StrokeKind::Inside),
            };
            p.galley(c.min + vec2(6.0, 2.0), g, TEXT);
            x = c.right() + 4.0;
        }
    }

    /// Opens a tile's item: its local file, else the album's (downloaded, or straight from the card).
    fn open_ent(&mut self, e: Ent, cam: &Cam) {
        let p = match (e.loc, e.cam) {
            (Some(i), _) => file(&self.br.cur[i]),
            (_, Some(j)) => cam.file(&cam.items()[j]),
            _ => None,
        };
        if let Some(p) = p {
            self.open(&p)
        }
    }

    /// The Export sheet for file `p`.
    fn export(&mut self, p: &Path) {
        match Spec::of(p) {
            Ok(s) => self.ask = Some((s, None)),
            Err(e) => self.err = Some(e),
        }
    }

    /// The picked item's picture, facts, files and actions; for several, their count, size and the actions for all.
    fn details(&mut self, ui: &mut Ui, cam: &mut Cam) {
        let b = &self.br;
        let items = cam.items();
        let es: Vec<Ent> = (b.ents.iter().chain(&b.extra))
            .filter(|&&e| b.sel.contains(b.key(e, items)))
            .copied()
            .collect();
        let w = ui.available_width();
        ui.spacing_mut().item_spacing.y = 8.0;
        if es.is_empty() {
            ui.add_space(8.0);
            let s = t("Pick an item to see its details; a double-click opens it.");
            ui.add(egui::Label::new(egui::RichText::new(s).color(QUIET)).wrap());
            let n = b.ents.len();
            if b.src.local().is_none() && n > 0 && link(ui, &tr!("Select all {n}", n), AMBER) {
                let k = b.ents.iter().map(|&e| b.key(e, items).to_owned()).collect();
                self.br.sel = k;
            }
            return;
        }
        // the camera's items of the pick, and those not downloaded
        let cams: Vec<Item> = es
            .iter()
            .filter_map(|e| e.cam.map(|j| items[j].clone()))
            .collect();
        let away: Vec<Item> = cams
            .iter()
            .filter(|it| !cam.have(&it.key))
            .cloned()
            .collect();
        let bytes: u64 = es.iter().map(|&e| self.bytes(e, items)).sum();
        let (cams, away): (Vec<&Item>, Vec<&Item>) = (cams.iter().collect(), away.iter().collect());
        if es.len() > 1 {
            ui.label(
                egui::RichText::new(tr!("{n} items", n = es.len()))
                    .font(semibold(15.0))
                    .color(TEXT),
            );
            ui.label(
                egui::RichText::new(camera::mb(bytes))
                    .size(12.0)
                    .color(SECOND),
            );
            ui.add_space(8.0);
            self.acts(ui, cam, None, &cams, &away, w);
            ui.add_space(4.0);
            if link(ui, "Select none", QUIET) {
                self.br.sel.clear()
            }
            return;
        }
        let e = es[0];
        let it = b.item(e, items).clone();
        let tr = b.tr(&it).cloned();
        let k = e.cam.map(|j| items[j].clone());
        // the picture and what it is
        let (r, _) = ui.allocate_exact_size(vec2(w, w / 2.0), Sense::hover());
        let p = ui.painter();
        p.rect_filled(r, 10.0, RAISED);
        let th = (k.as_ref().and_then(|k| cam.thumb(&k.key)).flatten()).or_else(|| {
            e.loc
                .and_then(|_| self.br.pics.shelf.get(&it.key))
                .flatten()
        });
        if let Some(t) = th {
            let s = t.size_vec2();
            let fitted =
                Rect::from_center_size(r.center(), s * (r.width() / s.x).min(r.height() / s.y));
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            p.image(t.id(), fitted, uv, egui::Color32::WHITE);
        }
        let [dw, dh] = size(
            &it,
            tr.as_ref()
                .filter(|t| t.dim[0] > 0)
                .map_or(it.dim, |t| t.dim),
        );
        let pano = dw > 0 && dw == 2 * dh;
        let what = match (it.kind, pano) {
            (Kind::Video, true) => "360 video",
            (Kind::Video, false) => "Video",
            (_, true) => "360 photo",
            _ => "Photo",
        };
        let pad = vec2(8.0, 8.0);
        badge(
            p,
            r.left_top() + pad,
            Align2::LEFT_TOP,
            what,
            semibold(11.0),
            None,
        );
        if it.brackets > 0 {
            let s = tr!("AEB · {n} brackets", n = it.brackets);
            badge(
                p,
                r.right_bottom() - pad,
                Align2::RIGHT_BOTTOM,
                &s,
                medium(11.0),
                None,
            );
        } else if it.kind == Kind::Video && it.ms > 0 {
            let mono = FontId::new(11.0, egui::FontFamily::Name("mono-medium".into()));
            badge(
                p,
                r.right_bottom() - pad,
                Align2::RIGHT_BOTTOM,
                &camera::dur(it.ms),
                mono,
                None,
            );
        }
        // name and date
        let n = album::name(&it.uris[0]);
        ui.add_space(4.0);
        ui.spacing_mut().item_spacing.y = 3.0;
        let stem = n.rsplit_once('.').map_or(n, |s| s.0);
        ui.add(egui::Label::new(egui::RichText::new(stem).font(semibold(15.0)).color(TEXT)).wrap());
        ui.label(egui::RichText::new(long(it.date)).size(12.0).color(SECOND));
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.add_space(8.0);
        let have = k.as_ref().is_some_and(|k| cam.have(&k.key));
        let card = cam.card().is_some();
        let search = self.search();
        let mut rows = match search {
            true => self.facts(e, &it, tr.as_ref(), items, bytes),
            false => {
                let mut rows: Vec<(&str, String)> = vec![(
                    "Shot",
                    match (it.brackets, it.kind) {
                        (n @ 1.., _) => tr!("AEB: {n} brackets, kept as one photo", n),
                        (_, Kind::Video) => (tr.as_ref().filter(|t| t.fps > 0.0))
                            .map_or(t("Video").into(), |x| {
                                tr!("Video at {n} fps", n = rate(x.fps))
                            }),
                        _ => t("Photo").into(),
                    },
                )];
                if dw > 0 {
                    rows.push((
                        "Picture",
                        format!("{dw} × {dh}{}", if pano { ", 360" } else { "" }),
                    ));
                }
                if it.brackets > 0 {
                    rows.push(("Shown", t("Bracket 1, the EV 0 one").into()));
                }
                if it.kind == Kind::Video {
                    if it.ms > 0 {
                        rows.push(("Length", camera::dur(it.ms)));
                    }
                    if let Some(t) = tr.as_ref().filter(|t| t.frames > 0) {
                        rows.push(("Frames", t.frames.to_string()));
                    }
                    if e.loc.is_some() {
                        let main = (it.uris.iter())
                            .filter(|u| matches!(ext(Path::new(u)).as_str(), "insv" | "mp4"))
                            .count();
                        let lens = match (main, tr.as_ref().map(|t| t.stream)) {
                            (0, _) => "The proxy only",
                            (1, Some(3 | 4)) => "Both, in one file",
                            (1, _) => "One file",
                            _ => "Both, a file each",
                        };
                        rows.push(("Lenses", t(lens).into()));
                    }
                    if tr.as_ref().is_some_and(|t| t.foa) {
                        rows.push(("Audio", t("360° audio").into()));
                    }
                    if let Some(m) = tr.as_ref().and_then(|t| t.marks.as_ref()).map(Vec::len) {
                        rows.push((
                            "Highlights",
                            if m == 0 {
                                t("None marked").into()
                            } else {
                                tr!("{m} marked", m)
                            },
                        ));
                    }
                }
                rows
            }
        };
        rows.push((
            "Stored",
            t(match (e.loc.is_some() || have, k.is_some(), card) {
                (true, true, false) => "On this computer and the camera",
                (true, true, true) => "On this computer and the card",
                (false, true, false) => "On the camera only",
                (false, true, true) => "On the card only",
                _ => "On this computer",
            })
            .into(),
        ));
        egui::Grid::new("lib facts")
            .num_columns(2)
            .spacing([16.0, 8.0])
            .show(ui, |ui| {
                for (a, v) in rows {
                    ui.label(egui::RichText::new(t(a)).size(12.0).color(QUIET));
                    ui.add(egui::Label::new(egui::RichText::new(v).size(12.0).color(TEXT)).wrap());
                    ui.end_row();
                }
            });
        ui.add_space(8.0);
        if search {
            ui.add_space(4.0);
            return self.acts(ui, cam, Some((e, &it)), &cams, &away, w);
        }
        // the files, an AEB shot's numbered by bracket
        let sizes: Vec<Option<u64>> = (it.uris.iter().enumerate())
            .map(|(i, u)| match e.loc {
                Some(_) => self.br.facts.get(Path::new(u)).map(|f| f.len),
                None => (i == 0 && it.size > 0).then_some(it.size),
            })
            .collect();
        let total: u64 = sizes.iter().flatten().sum();
        ui.horizontal(|ui| {
            caps(ui, "Files");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let s = match total {
                    0 => it.uris.len().to_string(),
                    t => format!("{} · {}", it.uris.len(), camera::mb(t)),
                };
                ui.label(egui::RichText::new(s).size(11.0).color(QUIET));
            });
        });
        ui.spacing_mut().item_spacing.y = 2.0;
        let mut bracket = 0;
        for (u, s) in it.uris.iter().zip(&sizes) {
            let (r, res) = ui.allocate_exact_size(vec2(w, 24.0), Sense::hover());
            let p = ui.painter();
            p.rect_filled(r, 6.0, SURFACE);
            if it.brackets > 0 && photo::is(Path::new(u)) {
                bracket += 1;
                let at = pos2(r.left() + 8.0, r.center().y);
                p.text(
                    at,
                    Align2::LEFT_CENTER,
                    bracket.to_string(),
                    medium(11.0),
                    QUIET,
                );
            }
            let sg = p.layout_no_wrap(
                s.map_or(String::new(), camera::mb),
                FontId::monospace(12.0),
                QUIET,
            );
            let x0 = r.left() + if it.brackets > 0 { 26.0 } else { 8.0 };
            let nw = r.right() - 16.0 - sg.size().x - x0;
            let ng = fit(ui, &tail(album::name(u)), FontId::monospace(12.0), TEXT, nw);
            p.galley(pos2(x0, r.center().y - ng.size().y / 2.0), ng, TEXT);
            p.galley(
                pos2(
                    r.right() - 8.0 - sg.size().x,
                    r.center().y - sg.size().y / 2.0,
                ),
                sg,
                QUIET,
            );
            res.on_hover_text(u);
        }
        ui.spacing_mut().item_spacing.y = 8.0;
        ui.add_space(12.0);
        self.acts(ui, cam, Some((e, &it)), &cams, &away, w);
    }

    /// A match's facts in the details: how it matches (its score, its rank among the matches, what it was judged by),
    /// its tags, what it looks like, the AEB shot, its highlights, length, frames, 360° audio, size, video or picture.
    fn facts(
        &self,
        e: Ent,
        it: &Item,
        tr: Option<&Tr>,
        cam: &[Item],
        bytes: u64,
    ) -> Vec<(&'static str, String)> {
        let Some(f) = &self.find else { return vec![] };
        let by = self.by(e, cam);
        let how = match &by {
            Some(Id::Thumb(_)) => t("by its thumbnail").into(),
            Some(Id::File(p)) if photo::is(p) => t("by its picture").into(),
            Some(id) => {
                let n = f.frames(id);
                trn!(n, "by its one picture", "by {n} of its pictures", n)
            }
            None => t("not looked at yet").into(),
        };
        let sc = |e: Ent| self.by(e, cam).and_then(|id| f.score(&id));
        let m = match sc(e) {
            Some(x) => {
                let n = self.br.ents.len();
                let k = 1
                    + (self.br.ents.iter())
                        .filter(|&&o| sc(o).is_some_and(|y| y > x))
                        .count();
                tr!(
                    "{score}, {rank} of {n}, {how}",
                    score = format_args!("{x:.2}"),
                    rank = nth(k),
                    n,
                    how
                )
            }
            None => how,
        };
        let g = by
            .as_ref()
            .and_then(|id| f.tag.get(id))
            .copied()
            .unwrap_or(0);
        let g: Vec<&str> = (0..find::TAGS.len())
            .filter(|i| g >> i & 1 == 1)
            .map(|i| t(find::TAGS[i].0))
            .collect();
        let g = if g.is_empty() {
            t("None").into()
        } else {
            g.join(", ")
        };
        let mut v = vec![("Match", m), ("Tags", g)];
        if let Some(l) = self.like(e, cam) {
            v.push(("Looks like", format!("≈ {l}")));
        }
        if it.brackets > 0 {
            v.push((
                "Shot",
                tr!("AEB: {n} brackets, kept as one photo", n = it.brackets),
            ));
        }
        let video = it.kind == Kind::Video;
        if video {
            if let Some(m) = tr.and_then(|t| t.marks.as_ref()) {
                let at: Vec<String> = m.iter().map(|&s| cs((s.max(0.0) * 1e3) as u64)).collect();
                let s = match m.len() {
                    0 => t("None marked").into(),
                    n => trn!(
                        n,
                        "{n} mark: {at}",
                        "{n} marks: {at}",
                        n,
                        at = at.join(", ")
                    ),
                };
                v.push(("Highlights", s));
            }
            if it.ms > 0 {
                v.push(("Duration", cs(it.ms)));
            }
            if let Some(x) = tr.filter(|t| t.frames > 0) {
                let s = tr!("{n} at {fps} fps", n = x.frames, fps = rate(x.fps));
                v.push(("Frames", s));
            }
            if tr.is_some_and(|t| t.foa) {
                v.push(("Audio", t("360° audio").into()));
            }
        }
        if bytes > 0 {
            v.push(("Size", camera::mb(bytes)));
        }
        let [w, h] = tr.filter(|t| t.dim[0] > 0).map_or(it.dim, |t| t.dim);
        if video {
            let mut s = vec![];
            if e.loc.is_some() {
                let main = (it.uris.iter())
                    .filter(|u| matches!(ext(Path::new(u)).as_str(), "insv" | "mp4"))
                    .count();
                s.push(match (main, tr.map(|t| t.stream)) {
                    (0, _) => t("the proxy only").into(),
                    (1, Some(3 | 4)) | (2.., _) => trn!(2, "{n} lens", "{n} lenses", n = 2),
                    _ => trn!(1, "{n} lens", "{n} lenses", n = 1),
                });
            }
            if w > 0 {
                let c = match tr.map_or(0, |t| t.codec) {
                    1 => " H.264",
                    2 => " HEVC",
                    3 => " MJPEG",
                    _ => "",
                };
                s.push(format!("{w} × {h}{c}"));
            }
            if !s.is_empty() {
                v.push(("Video", s.join(", ")));
            }
        } else if w > 0 {
            let p = if w == 2 * h { ", 360" } else { "" };
            v.push(("Picture", format!("{w} × {h}{p}")));
        }
        v
    }

    /// The actions of one item (`one`) or of several: `cams` their camera items, `away` those not downloaded. One
    /// amber button: Open what is here, else Download (Import) what is not.
    fn acts(
        &mut self,
        ui: &mut Ui,
        cam: &mut Cam,
        one: Option<(Ent, &Item)>,
        cams: &[&Item],
        away: &[&Item],
        w: f32,
    ) {
        let card = cam.card().is_some();
        let open = one.and_then(|(e, it)| match e.loc {
            Some(_) => file(it),
            None => (e.cam)
                .filter(|_| away.is_empty())
                .and_then(|j| cam.file(&cam.items()[j])),
        });
        if let Some(p) = &open {
            if btn(ui, None, "Open", true, false, Some(w), true).clicked() {
                self.open(p)
            }
        } else if !away.is_empty() {
            let n: usize = away.iter().map(|it| it.uris.len()).sum();
            let s = match (card, one.is_some()) {
                (true, true) => tr!("Import {n} files", n),
                (false, true) => tr!("Download {n} files", n),
                (true, false) => tr!("Import {n} items", n = away.len()),
                (false, false) => tr!("Download {n} items", n = away.len()),
            };
            let q = away.iter().any(|it| cam.queued(it));
            if btn(ui, Some(DOWN), &s, true, false, Some(w), !q)
                .on_hover_text(t("Copy into the x5desk folder"))
                .clicked()
            {
                cam.download(away)
            }
            if q {
                let s = t("In the download queue (Activity)");
                ui.label(egui::RichText::new(s).size(12.0).color(QUIET));
            }
        }
        if let Some((e, it)) = one {
            // straight from the card, as the album's double-click
            if open.is_none()
                && card
                && let Some(p) = e.cam.and_then(|j| cam.file(&cam.items()[j]))
                && btn(ui, None, "Open from the card", false, false, Some(w), true).clicked()
            {
                self.open(&p)
            }
            if e.loc.is_some() {
                let p = PathBuf::from(&it.uris[0]);
                ui.horizontal(|ui| {
                    let v = it.kind == Kind::Video;
                    let half = if v { (w - 8.0) / 2.0 } else { w };
                    let a = v
                        && btn(ui, None, "Add to edit", false, false, Some(half), true)
                            .on_hover_text(t("Append it to the editor's timeline"))
                            .clicked();
                    if a {
                        self.add = Some(p.clone())
                    }
                    let x = btn(ui, None, "Export…", false, false, Some(half), true)
                        .on_hover_text(t("Export settings for this file"));
                    if x.clicked() {
                        self.export(&p)
                    }
                });
            }
        }
        if cams.is_empty() || card {
            return;
        }
        // the camera's commands, after a confirmation
        let on = cam.on();
        let all = cams.iter().all(|it| it.fav);
        ui.horizontal(|ui| {
            let d = btn(
                ui,
                None,
                "Delete from the camera…",
                false,
                true,
                Some(w - 44.0),
                on,
            );
            if d.on_disabled_hover_text(t("Connect the camera")).clicked() {
                cam.delete(cams)
            }
            let (r, res) = ui.allocate_exact_size(
                vec2(36.0, 36.0),
                if on { Sense::click() } else { Sense::hover() },
            );
            res.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::Button, on, all, t("Favorite"))
            });
            let p = ui.painter();
            let fill = if res.hovered() && on { LINE } else { RAISED };
            p.rect(r, 8.0, fill, (1.0, LINE), egui::StrokeKind::Inside);
            let c = match (on, all) {
                (false, _) => OFF,
                (_, true) => TEXT,
                _ => SECOND,
            };
            let i = Rect::from_center_size(r.center(), vec2(16.0, 16.0));
            if all {
                // filled: the star's points and its inner corners, as a fan from the middle
                let pts: Vec<egui::Pos2> = [
                    (12.0, 3.5),
                    (14.6, 8.8),
                    (20.5, 9.7),
                    (16.3, 13.8),
                    (17.3, 19.6),
                    (12.0, 16.8),
                    (6.7, 19.6),
                    (7.7, 13.8),
                    (3.5, 9.7),
                    (9.4, 8.8),
                ]
                .iter()
                .map(|&(x, y)| i.min + vec2(x, y) * (16.0 / 24.0))
                .collect();
                let m = i.min + vec2(12.0, 12.3) * (16.0 / 24.0);
                for j in 0..10 {
                    p.add(egui::Shape::convex_polygon(
                        vec![m, pts[j], pts[(j + 1) % 10]],
                        c,
                        egui::Stroke::NONE,
                    ));
                }
            }
            icon(p, i, STAR, 1.75, c);
            let tip = match all {
                true => "Unmark as favorite on the camera",
                false => "Mark as favorite on the camera",
            };
            if res.on_hover_text(t(tip)).clicked() {
                cam.fav(cams, !all)
            }
        });
    }

    /// Asks for a file to open (the portal dialog blocks: off the UI thread).
    pub(crate) fn dialog(&mut self) {
        if self.dlg.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let ctx = self.ctx.clone();
        thread::spawn(move || {
            let p = rfd::FileDialog::new()
                .add_filter(
                    t("X5 video or photo"),
                    &["insv", "lrv", "mp4", "jpg", "jpeg", "insp"],
                )
                .pick_file();
            let _ = tx.send(p);
            ctx.request_repaint();
        });
        self.dlg = Some(rx);
    }

    /// The open item's line under its name: when it was made (its file's trailer, else the file's time, as the browser
    /// has them), its length, what it is (`dim`: its picture's size, a recording's equirect).
    pub(super) fn about(
        &self,
        p: &Path,
        video: bool,
        len: Option<f64>,
        dim: Option<[u32; 2]>,
    ) -> String {
        let m = (self.br.facts.get(p)).map(|f| meta(f, crate::camera::clock().2 as i64));
        let mut v = vec![];
        if let Some(c) = m.map(|m| m.created).filter(|&c| c > 0) {
            v.push(dated(c));
        }
        if let Some(l) = len.filter(|_| video) {
            v.push(crate::viewer::mmss(l));
        }
        if let Some([w, h]) = dim.filter(|d| d[0] > 0) {
            v.push(match (video, w == 2 * h) {
                (true, _) => res(w, h),
                (false, true) => tr!("360 photo · {w} × {h}", w, h),
                _ => format!("{w} × {h}"),
            });
        }
        v.join(" · ")
    }
}

/// The open item's name over its line, cut to the room there is; its files on hover.
pub(super) fn title(ui: &mut Ui, name: &str, sub: &str, files: &str) {
    let w = ui.available_width();
    let a = fit(ui, name, semibold(15.0), TEXT, w);
    let b = fit(ui, sub, FontId::proportional(12.0), QUIET, w);
    let (ha, hb) = (a.size().y, b.size().y);
    let (r, res) = ui.allocate_exact_size(
        vec2(a.size().x.max(b.size().x), ha + 1.0 + hb),
        Sense::hover(),
    );
    ui.painter().galley(r.min, a, TEXT);
    ui.painter().galley(r.min + vec2(0.0, ha + 1.0), b, QUIET);
    res.on_hover_text(files);
}

/// The open item's way back to the browser.
pub(super) fn back(ui: &mut Ui) -> bool {
    let g = ui
        .painter()
        .layout_no_wrap(t("Library").into(), medium(13.0), SECOND);
    let (r, res) = ui.allocate_exact_size(vec2(g.size().x + 32.0, 30.0), Sense::click());
    res.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, t("Library")));
    let hot = res.hovered() || res.has_focus();
    let c = if hot { TEXT } else { SECOND };
    let p = ui.painter();
    if hot {
        p.rect_filled(r, 8.0, SURFACE);
    }
    icon(
        p,
        Rect::from_center_size(pos2(r.left() + 14.0, r.center().y), vec2(16.0, 16.0)),
        BACK,
        2.0,
        c,
    );
    p.galley(pos2(r.left() + 26.0, r.center().y - g.size().y / 2.0), g, c);
    res.on_hover_text(t("Back to the browser")).clicked()
}

/// The sorts: the album's order and direction, its name.
const SORTS: [(Sort, bool, &str); 5] = [
    (Sort::Date, true, "Newest first"),
    (Sort::Date, false, "Oldest first"),
    (Sort::Name, false, "Name"),
    (Sort::Size, true, "Largest first"),
    (Sort::Length, true, "Longest first"),
];

/// The sort `i` of [`SORTS`] picked, or the search's best match first.
#[cfg(test)]
pub fn sort(b: &mut Browse, i: usize, best: bool) {
    (b.view.sort, b.view.desc, b.best) = (SORTS[i].0, SORTS[i].1, best)
}

#[cfg(test)]
mod tests;
