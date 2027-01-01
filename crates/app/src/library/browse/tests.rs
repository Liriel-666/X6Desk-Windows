use super::*;
use std::time::Duration;

/// Dates as the tiles and the details name them, in US and British English: the calendar both ways, weekdays, a local
/// stamp, the 12-hour clock's midnight and noon; none for no date.
#[test]
fn dates() {
    assert_eq!((days(1970, 1, 1), civil(0)), (0, (1970, 1, 1)));
    for (y, m, d) in [
        (2024, 2, 29),
        (2026, 1, 16),
        (2000, 3, 1),
        (1969, 12, 31),
        (2100, 2, 28),
    ] {
        assert_eq!(civil(days(y, m, d)), (y, m, d));
    }
    assert_eq!(days(2026, 1, 17) - days(2026, 1, 16), 1);
    let t = days(2026, 1, 16) * 86400 + 15 * 3600 + 29 * 60 + 35;
    assert_eq!(stamp(t), 20260116152935);
    // the source locale's, en-US, as the tests run
    assert_eq!(day(20260116152935), "Friday, January 16, 2026");
    assert_eq!(day(20261130000000), "Monday, November 30, 2026");
    assert_eq!(short(20260117163412), "Sat, Jan 17, 4:34 PM");
    assert_eq!(dated(20260116195241), "Fri, Jan 16, 2026, 7:52 PM");
    assert_eq!(
        long(20260117163412),
        "Saturday, January 17, 2026 at 4:34:12 PM"
    );
    assert_eq!(hm(20260116092935), "9:29 AM");
    let at = |h: u64, mi: u64| (hm(20260116000000 + h * 10000 + mi * 100), hm2(h, mi));
    for (h, mi, s) in [
        (0, 0, "12:00 AM"),
        (0, 59, "12:59 AM"),
        (1, 5, "1:05 AM"),
        (11, 59, "11:59 AM"),
        (12, 0, "12:00 PM"),
        (12, 30, "12:30 PM"),
        (13, 0, "1:00 PM"),
        (23, 59, "11:59 PM"),
    ] {
        assert_eq!(at(h, mi), (s.into(), s.into()));
    }
    assert_eq!(
        long(20260101000005),
        "Thursday, January 1, 2026 at 12:00:05 AM"
    );
    assert_eq!(
        (day(0), short(0), long(0)),
        ("Date unknown".into(), String::new(), String::new())
    );
    // en-GB's
    let gb = l10n::find("en-GB").unwrap();
    let g = |d, f| form(gb, d, f).unwrap();
    assert_eq!(g(20260116152935, |l| l.day), "Friday 16 January 2026");
    assert_eq!(g(20261130000000, |l| l.day), "Monday 30 November 2026");
    assert_eq!(g(20260117163412, |l| l.short), "Sat 17 Jan, 16:34");
    assert_eq!(g(20260116195241, |l| l.dated), "Fri 16 Jan 2026, 19:52");
    assert_eq!(
        g(20260117163412, |l| l.long),
        "Saturday 17 January 2026, 16:34:12"
    );
    assert_eq!(
        g(20260101000005, |l| l.long),
        "Thursday 1 January 2026, 00:00:05"
    );
    for (d, s) in [
        (20260116092935, "09:29"),
        (20260116000000, "00:00"),
        (20260116120000, "12:00"),
        (20260116235900, "23:59"),
    ] {
        assert_eq!(g(d, |_| "{time}"), s);
    }
    assert_eq!(form(gb, 0, |l| l.day), None);
}

/// The names and lines a tile and the file list show.
#[test]
fn names() {
    assert_eq!(nick("VID_20260116_152935_00_603.insv"), "VID …603");
    assert_eq!(nick("LRV_20260116_152935_01_603.lrv"), "LRV …603");
    assert_eq!(nick("v635.insv"), "v635");
    assert_eq!(
        tail("IMG_20260117_163412_00_640.insp"),
        "…163412_00_640.insp"
    );
    assert_eq!(tail("v635.insv"), "v635.insv");
    assert_eq!(
        (rate(29.97002997), rate(30.0), rate(59.94)),
        ("29.97".into(), "30".into(), "59.94".into())
    );
    let it = |n: &str, kind, dim| Item {
        uris: vec![format!("/d/{n}")],
        kind,
        dim,
        ..Default::default()
    };
    let tr = Tr {
        fps: 29.97,
        ..Default::default()
    };
    let v = it("VID_20260116_152935_00_603.insv", Kind::Video, [7680, 3840]);
    assert_eq!(line(&v, Some(&tr)), "VID …603 · 8K 360 · 29.97 fps");
    assert_eq!(line(&v, None), "VID …603 · 8K 360");
    // a lens's size, as the trailer and the camera give it
    let l = it("VID_20260116_152935_00_603.insv", Kind::Video, [2880, 2880]);
    assert_eq!(
        (size(&l, l.dim), line(&l, None)),
        ([5760, 2880], "VID …603 · 5.7K 360".into())
    );
    let p = it(
        "IMG_20260117_163412_00_640.insp",
        Kind::Photo,
        [11904, 5952],
    );
    assert_eq!(line(&p, None), "IMG …640 · 360 photo · 11904 × 5952");
    let f = it("v635_flat1080.mp4", Kind::Video, [1920, 1080]);
    assert_eq!(line(&f, None), "v635_flat1080 · 1080p");
}

/// The details' 360° audio comes from a video's trailer (audio mode 10): not a stereo recording's, nor one without
/// sound.
#[test]
fn quad_known() {
    let p = std::env::temp_dir().join(format!("x5desk-known-{}.insv", std::process::id()));
    let hz = [500.0, 700.0, 900.0, 1100.0];
    for (hz, want) in [
        (Some(&hz[..]), true),
        (Some(&hz[..2]), false),
        (None, false),
    ] {
        let _ = std::fs::remove_file(&p);
        match hz {
            Some(hz) => ::export::synth::insv_aac(&p, 30, 64, &media::synth::aac(hz, 1)),
            None => ::export::synth::insv(&p, 30, 64),
        }
        .unwrap();
        assert_eq!(trailer(&p).unwrap().foa, want, "{hz:?}");
    }
    std::fs::remove_file(&p).unwrap();
}

fn put(p: &Path, t: u64) {
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, b"x").unwrap();
    let f = std::fs::File::options().write(true).open(p).unwrap();
    f.set_modified(UNIX_EPOCH + Duration::from_secs(t)).unwrap();
}

/// A look at the folders and the lists' files: the download folder's items as the album groups them (a recording's
/// lens file and proxy one item, a photo and its raw another; partial, hidden and empty files left out) and a download
/// finished elsewhere; the export folder's; the recent list's, one not there an item of that file alone. Files without
/// a trailer are dated by their modification time; a second look keeps the facts of what did not change.
#[test]
fn folders() {
    let d = cam::sim::dir("look");
    let (dl, ex, old) = (d.join("dl"), d.join("ex"), d.join("old"));
    let t = (days(2026, 1, 16) * 86400 + 15 * 3600) as u64;
    for (p, k) in [
        (dl.join("VID_20260116_152935_00_603.insv"), 0),
        (dl.join("LRV_20260116_152935_01_603.lrv"), 1),
        (dl.join("IMG_20260116_174103_00_620.jpg"), 2),
        (dl.join("IMG_20260116_174103_00_620.dng"), 3),
        (dl.join("VID_20260116_160000_00_610.insv.part"), 4),
        (dl.join(".hidden.mp4"), 5),
        (ex.join("VID_20260116_152935_00_603_flat1080.mp4"), 86400),
        (old.join("VID_20260101_100000_00_500.insv"), 6),
    ] {
        put(&p, t + k)
    }
    std::fs::write(dl.join("VID_20260116_170000_00_611.insv"), b"").unwrap();
    let gone = d.join("card/VID_20260102_100000_00_501.insv");
    let recent = [
        ex.join("VID_20260116_152935_00_603_flat1080.mp4"),
        gone.clone(),
    ];
    let down = [
        dl.join("VID_20260116_152935_00_603.insv"),
        old.join("VID_20260101_100000_00_500.insv"),
    ];
    // the editor's media: a recent one, and two the recents no longer have, one of them gone, which are no items
    let lost = d.join("card/VID_20260103_100000_00_502.insv");
    let media = [
        gone.clone(),
        lost.clone(),
        dl.join("VID_20260116_152935_00_603.insv"),
    ];
    let f = look(
        &recent,
        &down,
        &media,
        &[dl.clone(), ex.clone()],
        &HashMap::new(),
        0,
    );
    assert_eq!(f.gone, HashSet::from([gone.clone(), lost]));
    let names = |v: &[Item]| -> Vec<Vec<String>> {
        v.iter()
            .map(|it| it.uris.iter().map(|u| album::name(u).to_owned()).collect())
            .collect()
    };
    let mut fo = names(&f.items[0]);
    fo.sort();
    assert_eq!(
        fo,
        [
            vec![
                "IMG_20260116_174103_00_620.jpg",
                "IMG_20260116_174103_00_620.dng"
            ],
            vec!["VID_20260101_100000_00_500.insv"],
            vec![
                "VID_20260116_152935_00_603.insv",
                "LRV_20260116_152935_01_603.lrv"
            ],
        ]
    );
    let v = f.items[0]
        .iter()
        .find(|it| it.uris.len() == 2 && it.kind == Kind::Video)
        .unwrap();
    assert_eq!((v.date, v.size), (20260116150000, 1));
    assert_eq!(
        names(&f.items[1]),
        [vec!["VID_20260116_152935_00_603_flat1080.mp4"]]
    );
    assert_eq!(f.items[1][0].date, 20260117150000);
    assert_eq!(
        names(&f.items[2]),
        [
            vec!["VID_20260116_152935_00_603_flat1080.mp4"],
            vec!["VID_20260102_100000_00_501.insv"]
        ]
    );
    // the one not there: dated by its name
    assert_eq!(f.items[2][1].date, 20260102100000);
    assert_eq!(f.facts.len(), 6, "{:?}", f.facts.keys());
    let f2 = look(
        &recent,
        &down,
        &media,
        &[dl.clone(), ex.clone()],
        &f.facts,
        0,
    );
    assert_eq!(f2.items, f.items);
    std::fs::remove_dir_all(&d).unwrap();
}

fn item(n: &str, kind: Kind, date: u64, size: u64, fav: bool) -> Item {
    Item {
        key: format!("/DCIM/Camera01/{}", key(n)),
        kind,
        uris: vec![format!("/DCIM/Camera01/{n}")],
        date,
        size,
        fav,
        ..Default::default()
    }
}

/// The tiles of each source: a downloaded camera item is one tile, the folder's item with its camera twin (whose
/// favourite flag counts), and not among the album's not downloaded after the folder's (nor when partly downloaded); the album shows it with its
/// download, Not downloaded leaves it out; the kinds, the favourites and the sorts as the album's.
#[test]
fn merge() {
    let loc = |n: &str, kind, date, size| Item {
        key: format!("/home/x5desk/{}", key(n)),
        uris: vec![format!("/home/x5desk/{n}")],
        ..item(n, kind, date, size, false)
    };
    let local = [
        loc(
            "VID_20260116_152935_00_603.insv",
            Kind::Video,
            20260116152935,
            900,
        ),
        loc(
            "IMG_20260116_174103_00_620.jpg",
            Kind::Photo,
            20260116174103,
            12,
        ),
    ];
    let album = [
        item(
            "VID_20260116_152935_00_603.insv",
            Kind::Video,
            20260116152935,
            800,
            true,
        ),
        item(
            "VID_20260117_135131_00_631.insv",
            Kind::Video,
            20260117135131,
            950,
            false,
        ),
        item(
            "IMG_20260117_163412_00_640.insp",
            Kind::Photo,
            20260117163412,
            21,
            false,
        ),
    ];
    let have = |k: &str| k == album[0].key;
    let v = View::default();
    let e = |loc: Option<usize>, cam: Option<usize>| Ent { loc, cam };
    // newest first
    assert_eq!(
        ents(Src::Folder, &local, &album, &have, &v),
        (
            vec![e(Some(1), None), e(Some(0), Some(0))],
            vec![e(None, Some(2)), e(None, Some(1))]
        )
    );
    // partly downloaded (its proxy not): the folder's tile, still to download in the album's sources
    let none = |_: &str| false;
    assert_eq!(
        ents(Src::Folder, &local, &album, &none, &v),
        (
            vec![e(Some(1), None), e(Some(0), Some(0))],
            vec![e(None, Some(2)), e(None, Some(1))]
        )
    );
    assert_eq!(ents(Src::New, &local, &album, &none, &v).0.len(), 3);
    assert_eq!(ents(Src::Exports, &local, &album, &have, &v).1, []);
    assert_eq!(
        ents(Src::Album, &local, &album, &have, &v).0,
        [e(None, Some(2)), e(None, Some(1)), e(Some(0), Some(0))]
    );
    assert_eq!(
        ents(Src::New, &local, &album, &have, &v).0,
        [e(None, Some(2)), e(None, Some(1))]
    );
    let with = |f: &dyn Fn(&mut View)| {
        let mut v = View::default();
        f(&mut v);
        v
    };
    // the twin's favourite
    let fav = with(&|v| v.fav = true);
    assert_eq!(
        ents(Src::Folder, &local, &album, &have, &fav),
        (vec![e(Some(0), Some(0))], vec![])
    );
    let photos = with(&|v| v.kind = Some(Kind::Photo));
    assert_eq!(
        ents(Src::Folder, &local, &album, &have, &photos),
        (vec![e(Some(1), None)], vec![e(None, Some(2))])
    );
    let oldest = with(&|v| v.desc = false);
    assert_eq!(
        ents(Src::Album, &local, &album, &have, &oldest).0[0],
        e(Some(0), Some(0))
    );
    let size = with(&|v| v.sort = Sort::Size);
    assert_eq!(
        ents(Src::Album, &local, &album, &have, &size).0[0],
        e(None, Some(1))
    );
    let name = with(&|v| (v.sort, v.desc) = (Sort::Name, false));
    assert_eq!(
        ents(Src::Album, &local, &album, &have, &name).0[0],
        e(None, Some(2))
    );
    // the album's name search
    let find = with(&|v| v.find = "631".into());
    assert_eq!(
        ents(Src::Album, &local, &album, &have, &find).0,
        [e(None, Some(1))]
    );
}

/// The search's entries: an item two local sources list once, in both; its camera twin with it (also Not downloaded
/// while some of its files are not here); an AEB shot one entry, its first bracket the file judged; the album's items
/// not here after them, a card's as the card's; the matches per source and scope.
#[test]
fn search_entries() {
    let loc = |n: &str, kind, date| Item {
        key: format!("/home/x5desk/{}", key(n)),
        uris: vec![format!("/home/x5desk/{n}")],
        ..item(n, kind, date, 1, false)
    };
    let vid = loc(
        "VID_20260116_152935_00_603.insv",
        Kind::Video,
        20260116152935,
    );
    let ph = loc(
        "IMG_20260116_174103_00_620.jpg",
        Kind::Photo,
        20260116174103,
    );
    let aeb = Item {
        uris: [
            "640.insp", "642.insp", "641.insp", "640.dng", "642.dng", "641.dng",
        ]
        .map(|x| format!("/home/x5desk/IMG_20260117_163412_00_{x}"))
        .into(),
        brackets: 3,
        ..loc(
            "IMG_20260117_163412_00_640.insp",
            Kind::Photo,
            20260117163412,
        )
    };
    let album = [
        item(
            "VID_20260116_152935_00_603.insv",
            Kind::Video,
            20260116152935,
            9,
            false,
        ),
        item(
            "VID_20260117_135131_00_631.insv",
            Kind::Video,
            20260117135131,
            9,
            false,
        ),
        Item {
            brackets: 3,
            ..item(
                "IMG_20260117_163412_00_640.insp",
                Kind::Photo,
                20260117163412,
                9,
                false,
            )
        },
    ];
    let have = |k: &str| k == album[0].key;
    let items = [
        vec![vid.clone(), aeb.clone()],
        vec![],
        vec![vid.clone(), ph.clone()],
    ];
    let (cur, v) = hits(&items, &album, &have, false);
    assert_eq!(cur, [vid, aeb, ph]);
    let e = |loc: Option<usize>, cam: Option<usize>| Ent { loc, cam };
    let b = |s: &[Src]| s.iter().fold(0, |b, s| b | s.bit());
    use Src::*;
    assert_eq!(
        v,
        [
            (e(Some(0), Some(0)), b(&[Folder, Recent, Album])),
            (e(Some(1), Some(2)), b(&[Folder, Album, New])),
            (e(Some(2), None), b(&[Recent])),
            (e(None, Some(1)), b(&[Album, New])),
        ]
    );
    assert_eq!(
        file(&cur[1]),
        Some(PathBuf::from(
            "/home/x5desk/IMG_20260117_163412_00_640.insp"
        ))
    );
    assert_eq!(counts(v.iter().map(|x| x.1)), [2, 0, 2, 3, 2, 0, 4, 3, 3]);
    let (_, v) = hits(&items, &album, &have, true);
    let bits: Vec<u8> = v.iter().map(|x| x.1).collect();
    assert_eq!(
        bits,
        [
            b(&[Folder, Recent, Card]),
            b(&[Folder, Card]),
            b(&[Recent]),
            b(&[Card])
        ]
    );
    assert_eq!(counts(bits.into_iter()), [2, 0, 2, 0, 0, 3, 4, 3, 3]);
}

/// What an entry is judged by: a local file by its own pictures, asked for at once; an album item with none here by
/// its thumbnail, none while it has none; a downloaded one by its thumbnail's (from before the download) until its
/// file's are in, the thumbnail not asked for again; a file with none (not a recording, not a 360 photo) by its
/// twin's thumbnail; with no twin, never.
#[test]
fn judged() {
    let it = item(
        "VID_20260117_141148_00_635.insv",
        Kind::Video,
        20260117141148,
        9,
        false,
    );
    let p = PathBuf::from("/home/x5desk/VID_20260117_141148_00_635.insv");
    let (fi, ti) = (Id::File(p.clone()), Id::Thumb(it.key.clone()));
    let cam = || Some((&it, "SIM0001", None));
    let asked = |f: &find::Find| {
        let mut v: Vec<Id> = f.wait.keys().cloned().collect();
        v.sort_by_key(|i| matches!(i, Id::Thumb(_)));
        v
    };
    let mut f = find::Find::fake();
    assert_eq!(judge(&mut f, Some(p.clone()), None), Some(None));
    assert_eq!(asked(&f), std::slice::from_ref(&fi));
    let mut f = find::Find::fake();
    assert_eq!(judge(&mut f, None, cam()), Some(None));
    assert_eq!(asked(&f), std::slice::from_ref(&ti));
    f.wait.clear();
    f.emb.insert(ti.clone(), Err("no thumbnail yet".into()));
    assert_eq!(judge(&mut f, None, cam()), None);
    f.emb.insert(ti.clone(), Ok(vec![]));
    assert_eq!(judge(&mut f, None, cam()), Some(Some(ti.clone())));
    assert_eq!(
        judge(&mut f, Some(p.clone()), cam()),
        Some(Some(ti.clone()))
    );
    assert_eq!(asked(&f), std::slice::from_ref(&fi));
    f.emb.insert(fi.clone(), Ok(vec![]));
    assert_eq!(
        judge(&mut f, Some(p.clone()), cam()),
        Some(Some(fi.clone()))
    );
    let mut f = find::Find::fake();
    f.emb.insert(fi.clone(), Err("not a 360 photo".into()));
    assert_eq!(judge(&mut f, Some(p.clone()), cam()), Some(None));
    assert_eq!(asked(&f), std::slice::from_ref(&ti));
    let mut f = find::Find::fake();
    f.emb.insert(fi.clone(), Err("not a 360 photo".into()));
    assert_eq!(judge(&mut f, Some(p), None), None);
    assert!(f.wait.is_empty());
}

/// Ranks as English writes them.
#[test]
fn ranks() {
    let v: Vec<String> = [1, 2, 3, 4, 11, 12, 13, 21, 22, 23, 100, 101, 111]
        .map(nth)
        .into();
    let w = [
        "1st", "2nd", "3rd", "4th", "11th", "12th", "13th", "21st", "22nd", "23rd", "100th",
        "101st", "111th",
    ];
    assert_eq!(v, w);
    assert_eq!(
        (cs(21_860), cs(3_723_400)),
        ("0:21.86".into(), "1:02:03.40".into())
    );
}

/// The sources by their hook names; the local ones' places among a look's items.
#[test]
fn sources() {
    for (s, n, _) in SRCS {
        assert_eq!(Src::parse(n), Some(s));
    }
    assert_eq!(Src::parse("camera"), None);
    let l: Vec<Option<usize>> = SRCS.iter().map(|x| x.0.local()).collect();
    assert_eq!(l, [Some(0), Some(1), Some(2), None, None, None]);
}

/// Day groups: where each day starts among the tiles' dates; one group when not sorted by date.
#[test]
fn day_runs() {
    let d = [
        20260117163412,
        20260117135131,
        20260116174103,
        20260116152935,
    ];
    assert_eq!(runs(&d, true), [(0, 20260117), (2, 20260116)]);
    assert_eq!(runs(&d, false), [(0, 0)]);
    assert_eq!(runs(&[], true), []);
}

/// A photo without a trailer picture scaled down into the thumbnail box by a whole factor, each pixel its block's mean.
#[test]
fn photo_thumb() {
    let d = cam::sim::dir("small");
    let p = d.join("grab.jpg");
    // a flat 1920 × 1080 grab: by 6, 320 × 180
    let (w, h) = (1920u32, 1080u32);
    let px: Vec<u8> = (0..w * h)
        .flat_map(|i| [(i % w * 255 / w) as u8, 128, 64, 255])
        .collect();
    std::fs::write(&p, media::jpeg::encode(&px, w, h, 92, None).unwrap()).unwrap();
    let (tw, th, t) = small(&p).unwrap();
    assert_eq!((tw, th, t.len()), (320, 180, 320 * 180 * 4));
    // the left edge dark, the right bright, green and blue as they were (JPEG's error aside)
    let at = |x: u32, c: usize| t[(90 * tw + x) as usize * 4 + c] as i32;
    assert!(
        at(0, 0) < 12 && at(319, 0) > 240,
        "{} {}",
        at(0, 0),
        at(319, 0)
    );
    assert!((at(160, 1) - 128).abs() < 6 && (at(160, 2) - 64).abs() < 6);
    std::fs::remove_dir_all(&d).unwrap();
}
