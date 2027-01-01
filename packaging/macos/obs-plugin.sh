#!/bin/bash
# Copyright 2026 Andreas Monitzer. This file alone is available under the PolyForm Noncommercial License 1.0.0 (as all
# of x5desk) or, at your option, the GNU General Public License, version 2 or any later version: it builds the GPL'd
# OBS plugin (`crates/obs`). SPDX-License-Identifier: PolyForm-Noncommercial-1.0.0 OR GPL-2.0-or-later
#
# obs-plugin.sh [--sign <identity>|-] [--out <dir>] [--install]
#
# The OBS plugin for macOS: crate obs built for release (arm64, macOS 13: OBS 33's minimum) and laid out as
# <dir>/x5desk-obs.plugin (default target/obs-plugin) with its Info.plist (obs-plugin.plist), its licence, the commit it
# was built from and the notices of the crates compiled into it; checked; signed with the hardened runtime. The identity
# is by default crates/app/Cargo.toml's `signing-identity` (the Developer ID), which needs the login keychain, so the
# real HOME; `--sign -` signs ad hoc. cargo-packager runs it before it packages x5desk.app, which carries the bundle and
# copies it into OBS ("Install in OBS"; crates/app/Cargo.toml). `--install` puts it into this user's OBS plugins itself
# (with OBS closed; restart OBS).
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
out=$root/target/obs-plugin
ident=
install=0
usage="usage: $0 [--sign <identity>|-] [--out <dir>] [--install]"
while (($#)); do
  case $1 in
    --sign)
      ident=${2:?$usage}
      shift 2
      ;;
    --out)
      out=${2:?$usage}
      shift 2
      ;;
    --install)
      install=1
      shift
      ;;
    *)
      echo "$usage" >&2
      exit 2
      ;;
  esac
done
fail() {
  echo "obs-plugin.sh: $*" >&2
  exit 1
}
# the crates besides its own that go into the plugin, each with its licence files in THIRD-PARTY.txt; a new one fails
# the check below until it is added here (after checking its licence goes with the GPL)
third_party=(libc mach2)
# crates of Rust's standard library compiled into it that rustc's notice file (RUST-STD-COPYRIGHT.html) leaves out (Rust
# 1.100): in THIRD-PARTY.txt too, at the version std's Cargo.lock (rust-src) names; the check below finds new ones
std_extra=(addr2line object)
# std's own crates, which that file's "In-tree files" cover (`__rustc`: rustc's allocator shims)
in_tree=(std core alloc compiler_builtins panic_unwind panic_abort unwind std_detect __rustc)

# 1. Apple silicon only (OBS's arm64 build). The real home from the user database: HOME may be a scratch one.
[[ $(uname -m) == arm64 ]] || fail "not on arm64 but $(uname -m)"
realhome=$(eval echo "~$(id -un)")
cargo_home=${CARGO_HOME:-$HOME/.cargo}
rustup_home=${RUSTUP_HOME:-$HOME/.rustup}
if [[ -z $ident ]]; then
  ident=$(sed -n 's/^signing-identity = "\(.*\)"$/\1/p' "$root/crates/app/Cargo.toml")
  [[ -n $ident ]] || fail "no signing-identity in crates/app/Cargo.toml"
fi

# 2. In its own target dir, so it neither waits for the workspace build's lock nor throws away its cache. Source paths
# in the binary mapped to short names (rustc takes the last matching prefix: the broad one first). No debug info (the
# workspace's release profile has some): its debug map would name the standard library's objects under $RUSTUP_HOME.
build=$root/target/obs-plugin/build
(cd "$root" && MACOSX_DEPLOYMENT_TARGET=13.0 CARGO_PROFILE_RELEASE_DEBUG=0 CARGO_PROFILE_RELEASE_STRIP=debuginfo \
  RUSTFLAGS="--remap-path-prefix=$realhome=~ --remap-path-prefix=$cargo_home=/cargo \
--remap-path-prefix=$rustup_home=/rustup --remap-path-prefix=$root=." \
  CARGO_TARGET_DIR=$build cargo build --release --locked -p obs)
dylib=$build/release/libx5desk_obs.dylib
version=$(cd "$root" && cargo pkgid --offline -p obs)
version=${version##*[#@]}
# CFBundleVersion, which x5desk's "Install in OBS" compares: a build number as cargo-packager gives x5desk.app, so a new
# build of the same version still differs from the copy in OBS
build_no=$(date -u +%Y%m%d.%H%M%S)

# 3. The bundle
b=$out/x5desk-obs.plugin
bin=$b/Contents/MacOS/x5desk-obs
res=$b/Contents/Resources
rm -rf "$b"
mkdir -p "$b/Contents/MacOS" "$res"
cp "$dylib" "$bin"
sed -e "s/@VERSION@/$version/g" -e "s/@BUILD@/$build_no/g" "$root/packaging/macos/obs-plugin.plist" \
  > "$b/Contents/Info.plist"
cp "$root/crates/obs/LICENSE" "$res/LICENSE"
# a source archive has no .git (and may lie inside another checkout)
top=$(git -C "$root" rev-parse --show-toplevel 2> /dev/null || true)
if [[ -n $top && $top -ef $root ]] && commit=$(git -C "$root" rev-parse HEAD 2> /dev/null); then
  [[ -z $(git -C "$root" status --porcelain) ]] || commit+=-dirty
else
  commit="unknown (built outside git)"
fi
echo "x5desk-obs $version is built from the source at https://github.com/anlumo/x5desk, commit $commit" > "$res/SOURCE"
# "libc v0.2.191 MIT OR Apache-2.0": the crates in the plugin, without obs itself
tree=$(cd "$root" && cargo tree -p obs -e normal --target aarch64-apple-darwin --prefix none --offline --locked \
  --format '{p} {l}')
deps=$(grep -v '^obs v' <<< "$tree" | sed 's/ (\*)$//' | sort -u || true)
sysroot=$(cd "$root" && rustc --print sysroot)
rustv=$(cd "$root" && rustc --version | awk '{print $2}')
# notice <name> <version> <licence> <source dir> [<remark>]: a crate's entry, its licence files from the registry
notice() {
  local files=("$4"/LICENSE*) copy f
  [[ -f ${files[0]} ]] || fail "$4: no LICENSE files"
  printf '\n%s\n%s %s (https://crates.io/crates/%s): %s%s\n' "$(printf '=%.0s' {1..80})" "$1" "$2" "$1" "$3" \
    "${5:+ ($5)}"
  copy=$(grep -h '^Copyright' "${files[@]}" | grep -vF '[yyyy]' | sort -u || true)
  echo "${copy:-(its licence files name no copyright holder)}"
  for f in "${files[@]}"; do
    printf '\n----- %s -----\n\n' "$(basename "$f")"
    cat "$f"
  done
}
{
  echo "x5desk-obs contains these crates besides its own code and Rust's standard library (RUST-STD-COPYRIGHT.html;"
  echo "the last ones here are std's too, missing from that file), each under the licence named, at the user's choice"
  echo "where it names several."
  for name in "${third_party[@]}"; do
    line=$(grep "^$name v" <<< "$deps") || fail "$name is no longer in the plugin: remove it from third_party"
    read -r _ ver lic <<< "$line"
    ver=${ver#v}
    src=$(ls -d "$cargo_home"/registry/src/*/"$name-$ver" 2> /dev/null | head -1 || true)
    [[ -n $src ]] || fail "$name $ver: no source in $cargo_home/registry/src"
    notice "$name" "$ver" "$lic" "$src"
  done
  for name in "${std_extra[@]}"; do
    ver=$(awk -v n="\"$name\"" '$1 == "name" && $3 == n {getline; gsub(/"/, "", $3); print $3; exit}' \
      "$sysroot/lib/rustlib/src/rust/library/Cargo.lock" 2> /dev/null || true)
    src=
    [[ -z $ver ]] || src=$(ls -d "$cargo_home"/registry/src/*/"$name-$ver" 2> /dev/null | head -1 || true)
    # the licence files of another version where this one is not in the registry
    [[ -n $src ]] || src=$(ls -d "$cargo_home"/registry/src/*/"$name"-[0-9]* 2> /dev/null | sort -V | tail -1 || true)
    [[ -n $src ]] || fail "$name: no source in $cargo_home/registry/src to take its licence files from"
    have=${src##*/"$name"-}
    remark="in Rust $rustv's standard library"
    [[ $have == "$ver" ]] || remark+="; the licence files of $name $have"
    lic=$(sed -n 's/^license = "\(.*\)"$/\1/p' "$src/Cargo.toml")
    notice "$name" "${ver:-(version unknown without rust-src)}" "${lic:-see below}" "$src" "$remark"
  done
} > "$res/THIRD-PARTY.txt"
cp "$sysroot/share/doc/rust/COPYRIGHT-library.html" "$res/RUST-STD-COPYRIGHT.html"

# 4. Checks on the release binary
[[ $(lipo -archs "$bin") == arm64 ]] || fail "$bin: not arm64 only but $(lipo -archs "$bin")"
name=$(otool -D "$bin" | sed -n 2p)
[[ $name == @rpath/x5desk-obs ]] || fail "install name $name"
other=$(otool -L "$bin" | sed 1d | awk '{print $1}' |
  grep -v -e '^@rpath/x5desk-obs$' -e '^/usr/lib/' -e '^/System/Library/Frameworks/' || true)
[[ -z $other ]] || fail "links outside the system: $other"
# exactly 13.0: newer refuses OBS 33's oldest macOS, older means MACOSX_DEPLOYMENT_TARGET was lost (cargo's is 11.0)
minos=$(vtool -show-build "$bin" | awk '$1 == "minos" {print $2}')
[[ $minos == 13.0 || $minos == 13.0.0 ]] || fail "minos ${minos:-missing}, not 13.0"
flat=$(dyld_info -fixups "$bin" | { grep -o '<flat-namespace>/_[A-Za-z0-9_]*' || true; } | sed 's|.*/_||' |
  LC_ALL=C sort -u)
grep -qx blog <<< "$flat" || fail "no flat-namespace import of blog: not linked with -undefined dynamic_lookup?"
libobs=${X5_OBS_APP_DIR:-/Applications/OBS.app}/Contents/Frameworks/libobs.framework/libobs
if [[ -f $libobs ]]; then
  missing=$(LC_ALL=C comm -23 <(echo "$flat") <(nm -gU "$libobs" | awk '{print $NF}' | sed 's/^_//' | LC_ALL=C sort -u))
  [[ -z $missing ]] || fail "imports that $libobs lacks: $missing"
else
  echo "note: no $libobs, so the $(wc -l <<< "$flat" | tr -d ' ') flat-namespace imports are not checked against it"
fi
exports=$(nm -gU "$bin" | awk '{print $NF}' | LC_ALL=C sort | tr '\n' ' ')
want="_obs_current_module _obs_module_description _obs_module_load _obs_module_name _obs_module_set_pointer "
want+="_obs_module_ver "
[[ $exports == "$want" ]] || fail "exports $exports"
# every byte, not `strings -a`, which misses the symbol table's (the debug map's object paths)
for p in "$realhome" "$cargo_home" "$rustup_home" "$root"; do
  if LC_ALL=C grep -qaF "$p" "$bin"; then fail "$bin names $p"; fi
done
while read -r dep _; do
  [[ -z $dep || " ${third_party[*]} " == *" $dep "* ]] || fail "$dep is in the plugin, not in third_party"
done <<< "$deps"
# Every crate compiled in has its notice: the crate roots of its symbols (Rust's v0 mangling: `Cs<hash>_<length>[_]
# <name>`) and the crates of the registry paths in it (panic locations) are ours, std's in-tree ones, in third_party or
# std_extra, or named in RUST-STD-COPYRIGHT.html.
crates=$({
  nm -U "$bin" | awk '{print $NF}' | grep '^_*_R' | awk '{
    s = $0
    while (match(s, /Cs[0-9A-Za-z]*_[1-9][0-9]*_?/)) {
      n = substr(s, RSTART, RLENGTH); sub(/^Cs[0-9A-Za-z]*_/, "", n); sub(/_$/, "", n)
      print substr(s, RSTART + RLENGTH, n + 0); s = substr(s, RSTART + RLENGTH + n)
    }
  }' || true
  # the paths run on without separators: one registry dir (std's, or src/<index>) and the crate's
  LC_ALL=C grep -aoE '/cargo/registry/(src/)?[A-Za-z0-9._-]+/[A-Za-z0-9_-]+-[0-9]+\.[0-9]+\.[0-9]+[A-Za-z0-9.+-]*/' \
    "$bin" | sed -E 's|.*/([A-Za-z0-9_-]+)-[0-9]+\.[0-9]+\.[0-9]+[A-Za-z0-9.+-]*/$|\1|' || true
} | tr - _ | LC_ALL=C sort -u)
grep -qx x5desk_obs <<< "$crates" || fail "no crate found in the symbols: the notices can't be checked"
named=$(grep -oE 'crates\.io/crates/[A-Za-z0-9_-]+/' "$res/RUST-STD-COPYRIGHT.html" | sed 's|.*/crates/||; s|/$||' |
  tr - _)
known=" x5desk_obs ${in_tree[*]} ${third_party[*]//-/_} ${std_extra[*]//-/_} $(tr '\n' ' ' <<< "$named") "
for c in $crates; do
  [[ $known == *" $c "* ]] || fail "$c is in the plugin without a notice: add it to third_party or std_extra"
done
plutil -lint -s "$b/Contents/Info.plist" || fail "Info.plist does not lint"
if grep -q '@[A-Z]*@' "$b/Contents/Info.plist"; then fail "a placeholder is left in Info.plist"; fi
echo "checks passed: arm64, $name, system links only, minos $minos, $(wc -l <<< "$flat" | tr -d ' ') libobs imports," \
  "6 exports, no build paths, a notice for each of its $(wc -w <<< "$crates" | tr -d ' ') crates"

# 5. Signed with the hardened runtime (OBS loads it either way: it disables library validation)
if [[ $ident == - ]]; then
  codesign --force --timestamp=none --options runtime --sign - "$b"
else
  codesign --force --timestamp --options runtime --sign "$ident" "$b"
fi
codesign --verify --strict --verbose=2 "$b"
info=$(codesign -dv "$b" 2>&1)
if [[ $ident != - ]]; then
  team=$(sed -n 's/^TeamIdentifier=//p' <<< "$info")
  [[ -n $team && $team != "not set" ]] || fail "signed without a Team ID"
  if [[ $ident =~ \(([A-Z0-9]{10})\)$ && $team != "${BASH_REMATCH[1]}" ]]; then
    fail "Team ID $team, not ${BASH_REMATCH[1]}"
  fi
  grep -q '^Timestamp=' <<< "$info" || fail "no secure timestamp"
fi

# 6. Into this user's OBS: the old bundle removed first, never overwritten in place (rewriting a signed binary that a
# process maps can get it killed)
if ((install)); then
  if pgrep -x OBS > /dev/null; then fail "OBS is running: quit it first"; fi
  dest=$HOME/Library/Application\ Support/obs-studio/plugins
  mkdir -p "$dest"
  rm -rf "$dest/x5desk-obs.plugin"
  ditto "$b" "$dest/x5desk-obs.plugin"
  # ditto keeps a downloaded bundle's quarantine on APFS (clones keep extended attributes), as x5desk's install knows
  xattr -r -d com.apple.quarantine "$dest/x5desk-obs.plugin" 2> /dev/null || true
  # not `xattr | grep -q`: under pipefail grep's early exit (xattr's SIGPIPE) or xattr's failure would skip `fail`
  q=$(xattr -r -l "$dest/x5desk-obs.plugin" 2>&1 || true)
  if grep -q 'com\.apple\.quarantine' <<< "$q"; then
    fail "com.apple.quarantine left on $dest/x5desk-obs.plugin"
  fi
  echo "installed into $dest; start OBS again"
fi

# 7.
echo "$b"
echo "$info"
