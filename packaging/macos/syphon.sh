#!/bin/bash
# Syphon.framework for the Syphon output (macOS, crate live's `syphon`): Syphon-Framework at the pinned commit, as it
# is, built for arm64 into target/syphon/Syphon.framework. A dev build and the tests load it from there, cargo-packager
# copies it into x5desk.app (crates/app/Cargo.toml). The fetch is by commit, which git verifies (GitHub's archives are
# not byte-stable). Needs Xcode and its Metal Toolchain (`xcodebuild -downloadComponent MetalToolchain`): the shaders
# go into the framework's default.metallib, and without it a SyphonMetalServer does not start. Built unsigned (the
# linker's ad hoc signature, which an unhardened dev build loads); cargo-packager signs it with the app's identity.
# Idempotent: target/syphon/stamp holds the commit, a hash of this script (its flags) and one of the framework's files,
# so a framework replaced or built by another version of the script is built again.
set -euo pipefail
SHA=f4761677a45b8034a3c2069ec0f3d2553da81fba
URL=https://github.com/Syphon/Syphon-Framework
root=$(cd "$(dirname "$0")/../.." && pwd)
out=$root/target/syphon
fw=$out/Syphon.framework
lib=Versions/A/Resources/default.metallib

# the framework's files and links, hashed in a fixed order
files() {
  (cd "$fw" && find . -type f -print0 | LC_ALL=C sort -z | xargs -0 shasum -a 256 &&
    find . -type l | LC_ALL=C sort | while read -r l; do echo "$l -> $(readlink "$l")"; done) | shasum -a 256
}
stamp() {
  printf '%s\nscript %s\nframework %s\n' "$SHA" "$(shasum -a 256 < "$0" | cut -d' ' -f1)" "$(files | cut -d' ' -f1)"
}
if [[ -f $out/stamp && -f $fw/$lib && $(cat "$out/stamp") == "$(stamp)" ]]; then
  echo "$fw: up to date ($SHA)"
  exit 0
fi
if ! xcrun metal --version > /dev/null 2>&1; then
  echo "no Metal Toolchain (xcrun metal); install it once: xcodebuild -downloadComponent MetalToolchain" >&2
  exit 1
fi

# the source, exactly the commit (fetched unless there already): nothing changed or added in the checkout
src=$out/src
[[ -d $src/.git ]] || git init -q "$src"
git -C "$src" cat-file -e "$SHA^{commit}" 2> /dev/null || git -C "$src" fetch -q --depth 1 "$URL" "$SHA"
git -C "$src" -c advice.detachedHead=false checkout -q --force "$SHA"
git -C "$src" clean -q -f -d -x
if [[ $(git -C "$src" rev-parse HEAD) != "$SHA" || -n $(git -C "$src" status --porcelain) ]]; then
  echo "$src: not $SHA as it is" >&2
  exit 1
fi

# 15.0: the app's minimum (crates/app/Cargo.toml)
rm -rf "$out/build" "$out/obj"
xcodebuild -quiet -project "$src/Syphon.xcodeproj" -target Syphon -configuration Release ARCHS=arm64 \
  ONLY_ACTIVE_ARCH=NO MACOSX_DEPLOYMENT_TARGET=15.0 CODE_SIGNING_ALLOWED=NO SYMROOT="$out/build" OBJROOT="$out/obj" \
  build
built=$out/build/Release/Syphon.framework
if [[ ! -f $built/$lib ]]; then
  echo "$built: no $lib (the Metal Toolchain did not compile the shaders)" >&2
  exit 1
fi
if ! lipo "$built/Syphon" -verify_arch arm64; then
  echo "$built/Syphon: not arm64" >&2
  exit 1
fi

# the notice the app carries (About, crate live's LICENSE-syphon): License.txt, then the Metal files' own header
notice() {
  cat "$src/License.txt"
  printf '\n\nThe Metal files (SyphonMetal*, SyphonServerRendererMetal*, SyphonServerMetalTypes.h):\n\n'
  sed -n '/Copyright 2020/,/SUCH DAMAGE/s/^ //p' "$src/SyphonMetalServer.h"
}
if ! diff -u "$root/crates/live/LICENSE-syphon" <(notice); then
  echo "Syphon's licence differs from crates/live/LICENSE-syphon: update that file (and About)" >&2
  exit 1
fi

# symlinks kept (Versions/Current, the top-level links)
rm -rf "$fw" "$out/stamp"
ditto "$built" "$fw"
stamp > "$out/stamp"
echo "$fw: built ($SHA)"
