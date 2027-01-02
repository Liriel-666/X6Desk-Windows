//! The text people read, in the active locale. US English is the source and the key, so the code reads as before:
//! `t("Color")` is the active locale's text for it, the source itself where the locale's catalog has none (the source
//! locale looks nothing up). `tr!` fills named placeholders (`{name}`) after the lookup, so a translation may reorder
//! them; `trn!` picks the count's form first. The catalogs are `locales/<tag>.txt` (format: en-GB.txt's head),
//! compiled in and parsed once, on the first lookup in another locale. The locale follows the system unless the
//! Settings screen picks one ([`pick`]). A language is one catalog and one line of [`LOCALES`], its dates' and times'
//! forms ([`Dates`]) included.

use std::{
    borrow::Cow,
    collections::HashMap,
    fmt::{Display, Write},
    sync::{
        LazyLock,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
};

/// Tag (BCP 47), name in the Settings choice (in its own language), catalog, dates; the first is the source.
pub const LOCALES: [(&str, &str, &str, Dates); 3] = [
    (
        "en-US",
        "English (US)",
        "",
        Dates {
            day: "{weekday}, {month} {day}, {year}",
            time: "{h12}:{mm} {ap}",
            secs: "{h12}:{mm}:{ss} {ap}",
            short: "{wd}, {mon} {day}, {time}",
            dated: "{wd}, {mon} {day}, {year}, {time}",
            long: "{weekday}, {month} {day}, {year} at {secs}",
        },
    ),
    (
        "en-GB",
        "English (UK)",
        include_str!("../locales/en-GB.txt"),
        Dates {
            day: "{weekday} {day} {month} {year}",
            time: "{hh}:{mm}",
            secs: "{hh}:{mm}:{ss}",
            short: "{wd} {day} {mon}, {time}",
            dated: "{wd} {day} {mon} {year}, {time}",
            long: "{weekday} {day} {month} {year}, {secs}",
        },
    ),
    (
        "de-DE",
        "Deutsch",
        include_str!("../locales/de-DE.txt"),
        Dates {
            day: "{weekday}, {day}. {month} {year}",
            time: "{hh}:{mm}",
            secs: "{hh}:{mm}:{ss}",
            short: "{wd}, {day}. {mon}, {time}",
            dated: "{wd}, {day}. {mon} {year}, {time}",
            long: "{weekday}, {day}. {month} {year}, {secs}",
        },
    ),
];

/// How a locale writes a date and a time: templates filled by name. A date's `{weekday}` and `{wd}` (its weekday's
/// name and short name), `{day}`, `{month}` and `{mon}`, `{year}`; the names are the English ones looked up in the
/// locale's catalog (`Monday`, `Mon`, `January`, `Jan`). A time's `{hh}` (00–23), `{h12}` (1–12), `{mm}`, `{ss}` and
/// `{ap}` (`AM` or `PM`, looked up too). `{time}` and `{secs}` in a date are its time in this locale's forms.
#[derive(Clone, Copy)]
pub struct Dates {
    /// a day: `Friday, January 16, 2026`
    pub day: &'static str,
    /// a time: `3:29 PM`; with its seconds: `3:29:35 PM`
    pub time: &'static str,
    pub secs: &'static str,
    /// a day in short with its time: `Fri, Jan 16, 3:29 PM`; with its year: `Fri, Jan 16, 2026, 3:29 PM`
    pub short: &'static str,
    pub dated: &'static str,
    /// a day with its time to the second: `Friday, January 16, 2026 at 3:29:35 PM`
    pub long: &'static str,
}

/// The regions whose English spells the British way (en-GB): the UK and its dependencies, Ireland, Australia, New
/// Zealand, South Africa, South and Southeast Asia's Commonwealth members, Commonwealth Africa and the Caribbean.
/// Not Canada (colour but stabilize) nor the Philippines (US spelling). `UK` as some systems write it.
const GB: &[&str] = &[
    "GB", "UK", "IE", "IM", "JE", "GG", "GI", "MT", "CY", "AU", "NZ", "ZA", "IN", "PK", "BD", "LK",
    "NP", "SG", "MY", "BN", "HK", "NG", "GH", "KE", "UG", "TZ", "ZM", "ZW", "MW", "BW", "NA", "SZ",
    "LS", "MU", "FJ", "JM", "TT", "BB",
];

/// The active locale: an index into [`LOCALES`].
static ON: AtomicUsize = AtomicUsize::new(0);

/// Each locale's catalog, source → text.
static CATS: LazyLock<Vec<HashMap<&'static str, &'static str>>> =
    LazyLock::new(|| LOCALES.iter().map(|l| parse(l.2)).collect());

/// Each locale's entries whose source has placeholders, for [`tx`]: the most text around them first, so that a
/// specific source wins over a general one.
static HOLES: LazyLock<Vec<Vec<(&'static str, &'static str)>>> = LazyLock::new(|| {
    let lit = |k: &str| {
        k.split('{')
            .map(|p| p.split_once('}').map_or(p, |x| x.1).len())
            .sum::<usize>()
    };
    (CATS.iter())
        .map(|c| {
            let mut v: Vec<_> = c
                .iter()
                .filter(|e| e.0.contains('{'))
                .map(|e| (*e.0, *e.1))
                .collect();
            v.sort_by_key(|e| (std::cmp::Reverse(lit(e.0)), e.0));
            v
        })
        .collect()
});

/// The active locale's text for source `s`.
pub fn t(s: &str) -> &str {
    get(ON.load(Relaxed), s)
}

/// The active locale: an index into [`LOCALES`].
pub fn on() -> usize {
    ON.load(Relaxed)
}

/// Locale `i`'s text for source `s`.
pub fn get(i: usize, s: &str) -> &str {
    match i {
        0 => s,
        i => CATS[i].get(s).copied().unwrap_or(s),
    }
}

/// The active locale's text for `s`, a source text another crate filled in (the camera worker's notes, crate cam):
/// its entry, else that of the first source with placeholders that `s` fills, filled with what stands in their place.
pub fn tx(s: &str) -> Cow<'_, str> {
    let i = ON.load(Relaxed);
    if i == 0 {
        return Cow::Borrowed(s);
    }
    if let Some(v) = CATS[i].get(s) {
        return Cow::Borrowed(v);
    }
    for (k, v) in &HOLES[i] {
        if let Some(a) = holes(k, s) {
            let a: Vec<(&str, &dyn Display)> =
                a.iter().map(|(n, x)| (*n, x as &dyn Display)).collect();
            return Cow::Owned(fill(v, &a));
        }
    }
    Cow::Borrowed(s)
}

/// What `s` puts in the placeholders of source `k` (by name), if it is `k` filled in: its text between them.
fn holes<'a>(k: &'a str, s: &'a str) -> Option<Vec<(&'a str, &'a str)>> {
    let mut p = k.split('{');
    let mut r = s.strip_prefix(p.next()?)?;
    let p: Vec<(&str, &str)> = p.map(|x| x.split_once('}')).collect::<Option<_>>()?;
    let mut v = vec![];
    for (j, (n, lit)) in p.iter().enumerate() {
        let at = match j + 1 == p.len() {
            true => r.strip_suffix(lit)?.len(),
            false => r.find(lit).filter(|_| !lit.is_empty())?,
        };
        v.push((*n, &r[..at]));
        r = &r[at + lit.len()..];
    }
    Some(v)
}

/// The form for count `n` of a text with a singular and a plural: English's rule, which every locale so far shares.
pub fn tn<'a>(n: u64, one: &'a str, other: &'a str) -> &'a str {
    t(if n == 1 { one } else { other })
}

/// `s` with each `{name}` that `a` names replaced by its value; any other brace stays as written.
pub fn fill(s: &str, a: &[(&str, &dyn Display)]) -> String {
    let (mut o, mut r) = (String::with_capacity(s.len() + 16), s);
    while let Some(i) = r.find('{') {
        o += &r[..i];
        r = &r[i..];
        let v = r
            .find('}')
            .and_then(|j| Some((j, a.iter().find(|x| x.0 == &r[1..j])?.1)));
        match v {
            Some((j, v)) => {
                let _ = write!(o, "{v}");
                r = &r[j + 1..];
            }
            None => {
                o.push('{');
                r = &r[1..];
            }
        }
    }
    o + r
}

/// `t(s)` with its placeholders filled by name: `tr!("{n} files", n)` for a variable of that name, `tr!("{size}
/// free", size = mb(b))` for any value, `size = format_args!("{x:.1}")` for a formatted one.
macro_rules! tr {
    (@fill $s:expr $(, $k:ident $(= $v:expr)?)*) => {
        $crate::l10n::fill($s, &[$((stringify!($k), &tr!(@v $k $($v)?) as &dyn ::std::fmt::Display)),*])
    };
    (@v $k:ident) => { $k };
    (@v $k:ident $v:expr) => { $v };
    ($s:expr $(, $k:ident $(= $v:expr)?)* $(,)?) => {
        tr!(@fill $crate::l10n::t($s) $(, $k $(= $v)?)*)
    };
}

/// [`tr!`] of count `n`'s form: `trn!(n, "{n} camera found", "{n} cameras found", n)`.
macro_rules! trn {
    ($n:expr, $one:expr, $other:expr $(, $k:ident $(= $v:expr)?)* $(,)?) => {
        tr!(@fill $crate::l10n::tn($n as u64, $one, $other) $(, $k $(= $v)?)*)
    };
}

/// Makes locale `i` the active one; the next frame shows it.
pub fn set(i: usize) {
    ON.store(i.min(LOCALES.len() - 1), Relaxed)
}

/// The index of locale tag `s` as the settings file keeps it.
pub fn find(s: &str) -> Option<usize> {
    LOCALES.iter().position(|l| l.0 == s)
}

/// The locale for the Settings choice (an index into [`LOCALES`]; None: System) and the system's preferred languages,
/// best first: the first preference a locale serves, else the source.
pub fn pick(choice: Option<usize>, sys: &[String]) -> usize {
    let tags = LOCALES.map(|l| l.0);
    choice.unwrap_or_else(|| sys.iter().find_map(|s| serves(s, &tags)).unwrap_or(0))
}

/// Which of the locales tagged `tags` serves a system's language tag (`en_GB.UTF-8`, `en-AU`, `de_AT@euro`,
/// `zh-Hans-CN`): one of that language and region, English by the region's spelling, else one of that language.
fn serves(s: &str, tags: &[&str]) -> Option<usize> {
    let s = s.split(['.', '@']).next()?;
    if s == "C" || s == "POSIX" {
        return Some(0);
    }
    let mut p = s.split(['_', '-']);
    let lang = p.next()?.to_ascii_lowercase();
    let reg = p
        .find(|x| x.len() == 2 || x.len() == 3 && x.bytes().all(|b| b.is_ascii_digit()))
        .map(str::to_ascii_uppercase);
    let tag = |l: &&str| l.split('-').next() == Some(lang.as_str());
    if let Some(r) = &reg
        && let Some(i) = tags.iter().position(|l| tag(l) && l.ends_with(r.as_str()))
    {
        return Some(i);
    }
    match lang.as_str() {
        "en" => {
            let gb = reg.is_some_and(|r| GB.contains(&r.as_str()));
            tags.iter()
                .position(|&l| l == if gb { "en-GB" } else { "en-US" })
        }
        _ => tags.iter().position(tag),
    }
}

/// The preferred languages of a Unix environment (`var` reads one), as gettext takes them: the first of `LC_ALL`,
/// `LC_MESSAGES` and `LANG` set, after `LANGUAGE`'s list unless that first one is the C locale.
#[cfg(any(test, all(unix, not(target_os = "macos"))))]
pub fn env(var: impl Fn(&str) -> Option<String>) -> Vec<String> {
    let Some(l) = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|k| var(k).filter(|v| !v.is_empty()))
    else {
        return vec![];
    };
    if l.split('.')
        .next()
        .is_some_and(|c| c == "C" || c == "POSIX")
    {
        return vec![l];
    }
    let v = var("LANGUAGE").unwrap_or_default();
    (v.split(':').filter(|x| !x.is_empty()).map(Into::into))
        .chain([l])
        .collect()
}

/// The system's preferred languages, best first.
#[cfg(all(unix, not(target_os = "macos")))]
pub fn system() -> Vec<String> {
    env(|k| std::env::var(k).ok())
}

/// The user's preferred languages (System Settings › General › Language & Region), as CoreFoundation lists them.
#[cfg(target_os = "macos")]
pub fn system() -> Vec<String> {
    use std::ffi::{CStr, c_char, c_void};
    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        fn CFLocaleCopyPreferredLanguages() -> *const c_void;
        fn CFArrayGetCount(a: *const c_void) -> isize;
        fn CFArrayGetValueAtIndex(a: *const c_void, i: isize) -> *const c_void;
        fn CFStringGetCString(s: *const c_void, b: *mut c_char, n: isize, enc: u32) -> u8;
        fn CFRelease(p: *const c_void);
    }
    // SAFETY: the array is ours (a Copy function) and released once; its values are CFStrings it holds, read into a
    // buffer of the size given (kCFStringEncodingUTF8, NUL-terminated on success)
    unsafe {
        let a = CFLocaleCopyPreferredLanguages();
        if a.is_null() {
            return vec![];
        }
        let mut b = [0 as c_char; 64];
        let v = (0..CFArrayGetCount(a))
            .filter_map(|i| {
                let s = CFArrayGetValueAtIndex(a, i);
                let ok = CFStringGetCString(s, b.as_mut_ptr(), 64, 0x0800_0100) != 0;
                ok.then(|| CStr::from_ptr(b.as_ptr()).to_string_lossy().into_owned())
            })
            .collect();
        CFRelease(a);
        v
    }
}

/// The user's locale (Settings › Time & language › Region).
#[cfg(windows)]
pub fn system() -> Vec<String> {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetUserDefaultLocaleName(b: *mut u16, n: i32) -> i32;
    }
    let mut b = [0u16; 85];
    // SAFETY: the buffer holds LOCALE_NAME_MAX_LENGTH characters, as passed; the count includes the NUL
    let n = unsafe { GetUserDefaultLocaleName(b.as_mut_ptr(), b.len() as i32) };
    (n > 1)
        .then(|| String::from_utf16_lossy(&b[..n as usize - 1]))
        .into_iter()
        .collect()
}

/// A catalog's entries, source → text: `<` lines hold the source, `>` lines its text; an entry's lines of one kind
/// join with a space; `\n` is a line break, `\\` a backslash; `#` lines and blank ones are left out.
fn parse(c: &'static str) -> HashMap<&'static str, &'static str> {
    entries(c)
        .into_iter()
        .map(|(k, v)| {
            (
                &*Box::leak(k.into_boxed_str()),
                &*Box::leak(v.into_boxed_str()),
            )
        })
        .collect()
}

/// [`parse`]'s entries in catalog order.
fn entries(c: &str) -> Vec<(String, String)> {
    let mut v: Vec<(String, String)> = vec![];
    let mut last = b'>';
    for l in c.lines().filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let (k, s) = (l.as_bytes()[0], l.get(1..).unwrap_or_default());
        let s = s.strip_prefix(' ').unwrap_or(s);
        let s = (s.replace("\\\\", "\0").replace("\\n", "\n")).replace('\0', "\\");
        match (k, last) {
            (b'<', b'>') => v.push((s, String::new())),
            (b'>', b'<') => v.last_mut().unwrap().1 = s,
            (b'<' | b'>', _) => {
                let e = v.last_mut().unwrap();
                let x = if k == b'<' { &mut e.0 } else { &mut e.1 };
                *x += " ";
                *x += &s;
            }
            _ => panic!("catalog line {l:?}: neither < nor >"),
        }
        last = k;
    }
    v
}

#[cfg(test)]
mod tests;
