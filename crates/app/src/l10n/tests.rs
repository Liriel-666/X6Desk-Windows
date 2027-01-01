use super::*;
use std::path::Path;

/// The en-GB catalog against the source text (the string literals of the app and of crate cam, whose camera notes the
/// app shows, tests and the agents' engine left out): every source with a US spelling has its entry, every entry's
/// source is a live one, the entry keeps the source's placeholders, no source has two entries. The source and the
/// README spell the US way. Left out: what is no text the app shows (`NOT`).
#[test]
fn gb() {
    const US: [&str; 21] = [
        "color",
        "center",
        "licens",
        "gray",
        "analyz",
        "favorit",
        "stabiliz",
        "canceled",
        "canceling",
        "minimiz",
        "maximiz",
        "authoriz",
        "recogniz",
        "optimiz",
        "normaliz",
        "behavior",
        "neighbor",
        "judgment",
        "artifact",
        "traveled",
        "anymore",
    ];
    const UK: [&str; 40] = [
        "colour",
        "stabilis",
        "licence",
        "centre",
        "grey",
        "analysed",
        "analysing",
        "analyse ",
        "favourite",
        "metre",
        "minimis",
        "maximis",
        "recognis",
        "behaviour",
        "neighbour",
        "organis",
        "normalis",
        "optimis",
        "visualis",
        "customis",
        "synchronis",
        "initialis",
        "catalogue",
        "dialogue",
        "artefact",
        "travell",
        "anonymis",
        "monetis",
        "whilst",
        "honour",
        "flavour",
        "harbour",
        "aluminium",
        "anticlockwise",
        "judgement",
        "programme",
        "cancell",
        "authoris",
        "notaris",
        // not "many more"
        " any more",
    ];
    // the font licence's own name; a settings key; a test hook's token; the jobs' cancel sentinels; a log line
    const NOT: [&str; 5] = [
        "· {} · SIL Open Font License 1.1",
        "colour",
        "color",
        "cancelled",
        "x5desk: not maximised in 3 s; going on at {:.0} × {:.0}",
    ];
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut src = vec![];
    for d in [root.join("src"), root.join("../cam/src")] {
        let mut dirs = vec![d];
        while let Some(d) = dirs.pop() {
            for f in std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().path()) {
                let n = f.file_name().unwrap().to_string_lossy();
                if n.contains("tests") || n.starts_with("agent") || n == "verify.rs" {
                    continue;
                }
                match f.is_dir() {
                    true => dirs.push(f),
                    false if f.extension().is_some_and(|x| x == "rs") => {
                        // LF, as a checkout with CRLF line ends is
                        let s = std::fs::read_to_string(&f).unwrap().replace("\r\n", "\n");
                        // the inline test module, last
                        let m = ["mod tests {", "pub(crate) mod tests {"]
                            .map(|m| format!("\n#[cfg(test)]\n{m}"));
                        let s = m
                            .iter()
                            .filter_map(|m| s.find(m.as_str()))
                            .min()
                            .map_or(&s[..], |e| &s[..e]);
                        src.extend(lits(s).into_iter().map(|l| (f.clone(), l)));
                    }
                    _ => {}
                }
            }
        }
    }
    let cat = entries(LOCALES[1].2);
    let keys: HashMap<&str, &str> = cat.iter().map(|e| (e.0.as_str(), e.1.as_str())).collect();
    let mut bad = vec![];
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    for (f, l) in src.iter().filter(|x| !NOT.contains(&x.1.as_str())) {
        let low = l.to_lowercase();
        // a US form at a word's start, not in an identifier
        let us = US.iter().any(|w| {
            low.match_indices(w).any(|(i, _)| {
                let a = low[..i].rfind(|c: char| !word(c)).map_or(0, |b| b + 1);
                let e = low[i..]
                    .find(|c: char| !word(c))
                    .map_or(low.len(), |e| i + e);
                a == i && !low[a..e].contains('_')
            })
        });
        if us && !keys.contains_key(l.as_str()) {
            bad.push(format!("no en-GB entry: {}: {l:?}", f.display()));
        }
        bad.extend(
            (UK.iter().filter(|w| low.contains(*w)))
                .map(|w| format!("British {w}: {}: {l:?}", f.display())),
        );
    }
    let live: std::collections::HashSet<&str> = src.iter().map(|x| x.1.as_str()).collect();
    for (k, v) in &cat {
        if !live.contains(k.as_str()) {
            bad.push(format!("stale entry: {k:?}"));
        }
        if names(k) != names(v) || v.is_empty() {
            bad.push(format!("placeholders differ: {k:?} → {v:?}"));
        }
    }
    if keys.len() != cat.len() {
        bad.push(format!("{} entries for {} sources", cat.len(), keys.len()));
    }
    // British usage: number plates where US English says license plates
    for (k, v) in &cat {
        let v = v.to_lowercase();
        if k.to_lowercase().contains("license plate")
            && (v.contains("licence plate") || !v.contains("number plate"))
        {
            bad.push(format!("not number plates: {k:?} → {v:?}"));
        }
    }
    let rd = std::fs::read_to_string(root.join("../../README.md"))
        .unwrap()
        .to_lowercase();
    bad.extend(
        UK.iter()
            .filter(|w| rd.contains(*w))
            .map(|w| format!("README.md: {w}")),
    );
    assert!(bad.is_empty(), "{bad:#?}");
    assert_eq!(parse(LOCALES[1].2).len(), cat.len());
    println!("en-GB: {} entries", cat.len());
    // the reader: comments out, raw and escaped strings whole, continuation lines joined, char literals and lifetimes
    // skipped, file names of the compile-time macros left out
    let s = "a(\"x\\\"y\\n\") // \"c\"\n'\"' 'b: &'b str /* \"d\" */ r#\"e\"f\"# '\\'' b\"g\" \"h \\\n    i\" \
             include_str!(\"j.txt\")";
    assert_eq!(lits(s), ["x\"y\n", "e\"f", "g", "h i"]);
}

/// A catalog's entries: multi-line texts joined with a space, `\n` a line break, `\\` a backslash, a leading space
/// kept, notes and blank lines left out.
#[test]
fn format() {
    let c =
        "# a note\n< One\n> Uno\n\n< A long\n< text\n> Un texte\n> long\n<  · x\\ny\n>  · x\\\\y\n";
    let e = entries(c);
    let e: Vec<(&str, &str)> = e.iter().map(|e| (e.0.as_str(), e.1.as_str())).collect();
    assert_eq!(
        e,
        [
            ("One", "Uno"),
            ("A long text", "Un texte long"),
            (" · x\ny", " · x\\y")
        ]
    );
}

/// The locale from a Unix environment (gettext's order: `LC_ALL`, `LC_MESSAGES`, `LANG`; `LANGUAGE`'s list first
/// unless that is the C locale), the regions that spell the British way, a language without a catalog passed over for
/// the next, the Settings choice over all of it, and French Canada's French once a catalog has it.
#[test]
fn pick() {
    let env = |v: &[(&str, &str)]| {
        let v: Vec<(String, String)> = v
            .iter()
            .map(|(k, x)| (k.to_string(), x.to_string()))
            .collect();
        super::env(|k| v.iter().find(|x| x.0 == k).map(|x| x.1.clone()))
    };
    let (us, gb) = (find("en-US").unwrap(), find("en-GB").unwrap());
    let sys = |v: &[(&str, &str)]| super::pick(None, &env(v));
    assert_eq!(sys(&[]), us);
    assert_eq!(sys(&[("LANG", "en_GB.UTF-8")]), gb);
    assert_eq!(sys(&[("LANG", "en_US.UTF-8")]), us);
    for r in [
        "en_AU.UTF-8",
        "en_NZ",
        "en_IE.UTF-8@euro",
        "en_IN",
        "en_ZA.UTF-8",
        "en-SG",
        "en_UK",
    ] {
        assert_eq!(sys(&[("LANG", r)]), gb, "{r}");
    }
    for r in [
        "en_CA.UTF-8",
        "en",
        "en_PH",
        "C",
        "C.UTF-8",
        "POSIX",
        "ja_JP.UTF-8",
        "zh-Hans-CN",
    ] {
        assert_eq!(sys(&[("LANG", r)]), us, "{r}");
    }
    // LC_ALL over LC_MESSAGES over LANG; an empty one does not count
    let v = [
        ("LC_ALL", "en_GB.UTF-8"),
        ("LC_MESSAGES", "en_US.UTF-8"),
        ("LANG", "en_US.UTF-8"),
    ];
    assert_eq!(sys(&v), gb);
    let v = [
        ("LC_ALL", ""),
        ("LC_MESSAGES", "en_AU.UTF-8"),
        ("LANG", "en_US.UTF-8"),
    ];
    assert_eq!(sys(&v), gb);
    // LANGUAGE's list first, a language without a catalog passed over, unless the locale is C
    let v = [("LANGUAGE", "de_AT:en_GB:en"), ("LANG", "de_AT.UTF-8")];
    assert_eq!(sys(&v), find("de-DE").unwrap());
    let v = [("LANGUAGE", "de:fr"), ("LANG", "en_GB.UTF-8")];
    assert_eq!(sys(&v), find("de-DE").unwrap());
    assert_eq!(sys(&[("LANGUAGE", "en_GB"), ("LANG", "C.UTF-8")]), us);
    assert_eq!(sys(&[("LANGUAGE", "en_GB")]), us);
    // macOS's and Windows' tags
    assert_eq!(super::pick(None, &["de-AT".into(), "en-GB".into()]), find("de-DE").unwrap());
    assert_eq!(super::pick(None, &["en-US".into(), "en-GB".into()]), us);
    // the Settings choice over the system's
    assert_eq!(super::pick(Some(us), &["en-GB".into()]), us);
    assert_eq!(super::pick(Some(gb), &["en-US".into()]), gb);
    assert_eq!(super::pick(Some(gb), &[]), gb);
    // Canada: US English, or French; with no French catalog yet French falls back to en-US, and once one is there
    // French Canada takes it, a Canadian one first
    for r in ["fr_CA.UTF-8", "fr-CA", "fr_CA"] {
        assert_eq!(sys(&[("LANG", r)]), us, "{r}");
        assert_eq!(super::pick(None, &[r.into()]), us, "{r}");
        assert_eq!(serves(r, &["en-US", "en-GB", "fr-FR"]), Some(2), "{r}");
        assert_eq!(serves(r, &["en-US", "fr-FR", "fr-CA"]), Some(2), "{r}");
        assert_eq!(serves(r, &["en-US", "en-GB"]), None, "{r}");
    }
    assert_eq!(serves("en_CA.UTF-8", &["en-US", "en-GB", "fr-CA"]), Some(0));
    let v = [("LANGUAGE", "fr_CA:fr"), ("LANG", "fr_CA.UTF-8")];
    assert_eq!(sys(&v), us);
}

/// The lookup by locale (the source looks nothing up), named placeholders filled in any order (a brace that names no
/// value stays), the count's form, and a source filled elsewhere matched by its entry's placeholders.
#[test]
fn lookup() {
    let gb = find("en-GB").unwrap();
    assert_eq!(get(0, "Color"), "Color");
    assert_eq!(get(gb, "Color"), "Colour");
    assert_eq!(get(gb, "Library"), "Library");
    let s: &'static str = get(gb, "Stabilization");
    assert_eq!(s, "Stabilisation");
    assert_eq!(get(gb, "Blur license plates"), "Blur number plates");
    let a: [(&str, &dyn Display); 2] = [("n", &3), ("file", &"v.insv")];
    assert_eq!(fill("{file} has {n} {n}", &a), "v.insv has 3 3");
    assert_eq!(fill("{n}: {x} {} {{n}", &a), "3: {x} {} {3");
    // the source locale: as the code reads, as the tests run
    let (n, file) = (2, "v.insv");
    assert_eq!(
        tr!("{file}: {n} of {total}", n, file, total = 5),
        "v.insv: 2 of 5"
    );
    assert_eq!(trn!(1, "{n} file", "{n} files", n = 1), "1 file");
    assert_eq!(trn!(n, "{n} file", "{n} files", n), "2 files");
    assert_eq!(tr!("{x} s", x = format_args!("{:.2}", 1.5)), "1.50 s");
    assert_eq!(
        tx("favorite flag set on 3 files"),
        "favorite flag set on 3 files"
    );
    let (k, s) = (
        "favorite flag set on {n} files",
        "favorite flag set on 3 files",
    );
    assert_eq!(holes(k, s), Some(vec![("n", "3")]));
    let abc = Some(vec![("a", "x"), ("b", "1"), ("c", "2")]);
    assert_eq!(holes("{a}: {b} of {c}", "x: 1 of 2"), abc);
    assert_eq!(holes("favorites: {e}", s), None);
    assert_eq!(holes("{l} %", "9 %, low"), None);
}

/// The placeholders of `s`, sorted.
fn names(s: &str) -> Vec<&str> {
    let mut v: Vec<&str> = (s.split('{').skip(1))
        .filter_map(|p| p.split_once('}').map(|x| x.0))
        .filter(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .collect();
    v.sort_unstable();
    v
}

/// The string literals of Rust source `s` as the program has them, comments left out, and the file names of
/// `include_str!`, `include_bytes!` and `env!`.
fn lits(s: &str) -> Vec<String> {
    let (b, mut i, mut v) = (s.as_bytes(), 0, vec![]);
    while i < b.len() {
        let id = i > 0 && (b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_');
        let h = b[i + 1..].iter().take_while(|&&c| c == b'#').count();
        match b[i] {
            b'/' if b.get(i + 1) == Some(&b'/') => i += s[i..].find('\n').unwrap_or(s.len() - i),
            b'/' if b.get(i + 1) == Some(&b'*') => i += s[i..].find("*/").unwrap() + 2,
            b'r' if !id && b.get(i + 1 + h) == Some(&b'"') => {
                let (a, end) = (i + 2 + h, format!("\"{}", "#".repeat(h)));
                let e = a + s[a..].find(&end).unwrap();
                v.push(s[a..e].to_string());
                i = e + end.len();
            }
            b'"' => {
                let mut j = i + 1;
                while b[j] != b'"' {
                    j += 1 + (b[j] == b'\\') as usize;
                }
                let file = ["include_str!(", "include_bytes!(", "env!("]
                    .iter()
                    .any(|m| s[..i].ends_with(m));
                if !file {
                    v.push(unescape(&s[i + 1..j]));
                }
                i = j + 1;
            }
            b'\'' if b.get(i + 1) == Some(&b'\\') => i += 3 + s[i + 3..].find('\'').unwrap() + 1,
            b'\'' => {
                let c = s[i + 1..].chars().next().map_or(1, char::len_utf8);
                i += if s[i + 1 + c..].starts_with('\'') {
                    2 + c
                } else {
                    1
                };
            }
            _ => i += 1,
        }
    }
    v
}

/// A string literal's text: escapes resolved, a line continuation's break and indent gone.
fn unescape(s: &str) -> String {
    let (mut o, mut c) = (String::new(), s.chars().peekable());
    while let Some(x) = c.next() {
        if x != '\\' {
            o.push(x);
            continue;
        }
        match c.next() {
            Some('\n') => while c.next_if(|x| x.is_whitespace()).is_some() {},
            Some('n') => o.push('\n'),
            Some('t') => o.push('\t'),
            Some('0') => o.push('\0'),
            Some('u') => {
                let h: String = c.by_ref().skip(1).take_while(|&x| x != '}').collect();
                o.push(char::from_u32(u32::from_str_radix(&h, 16).unwrap()).unwrap());
            }
            Some(x) => o.push(x),
            None => {}
        }
    }
    o
}
