#!/bin/zsh
# Make the programs people install, from the last committed state.
#   tools/package.sh <folder for the results> [mac] [windows] [windows-arm] [linux] [linux-arm] [web]
# Needs: the Rust targets, zig and cargo-zigbuild for Windows and Linux, wasm-bindgen for the browser,
# and the example `shot`, which draws the icon.
set -e
here=${0:A:h:h}
out=${1:A}; shift
what=("$@"); [[ $#what -eq 0 ]] && what=(mac windows windows-arm linux linux-arm web)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$here/Cargo.toml" | head -1)
build=${BUILD:-$(git -C "$here" rev-list --count HEAD)}
target=${CARGO_TARGET_DIR:-$here/target}
work=$target/package; mkdir -p "$work" "$out"
jobs=${JOBS:-8}
cd "$here"

icons=$work/icons
if [[ ! -f $icons/1024.png ]]; then
  shot=$target/fast/examples/shot
  [[ -x $shot ]] || cargo build --profile fast -p papermoth --example shot -j $jobs
  "$shot" icons="$icons"
fi

mac() {
  export MACOSX_DEPLOYMENT_TARGET=11.0
  for t in aarch64-apple-darwin x86_64-apple-darwin; do
    cargo build --release -p papermoth -p papermoth-cli --target $t -j $jobs
  done
  local app=$work/Papermoth.app
  [[ -d $app ]] && mv "$app" "$work/old-$$.app"
  mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
  for b in papermoth papermoth-cli; do
    lipo -create -output "$app/Contents/MacOS/$b" "$target"/{aarch64,x86_64}-apple-darwin/release/$b
  done
  sed -e "s/VERSION/$version/" -e "s/BUILD/$build/" packaging/mac/Info.plist > "$app/Contents/Info.plist"
  local set=$work/Papermoth.iconset; mkdir -p "$set"
  for n in 16 32 128 256 512; do
    cp "$icons/$n.png" "$set/icon_${n}x$n.png"
    cp "$icons/$((n * 2)).png" "$set/icon_${n}x$n@2x.png"
  done
  iconutil -c icns -o "$app/Contents/Resources/Papermoth.icns" "$set"
  cp LICENCES.txt "$app/Contents/Resources/"
  # Signed on this computer only: without an Apple developer account, other Macs ask before the first start.
  codesign --force --sign - "$app/Contents/MacOS/papermoth-cli"
  codesign --force --sign - --identifier io.github.cosmicsharts.papermoth "$app"
  local room=$work/dmg; mkdir -p "$room"
  [[ -d $room/Papermoth.app ]] && mv "$room/Papermoth.app" "$work/old-dmg-$$.app"
  ditto "$app" "$room/Papermoth.app"
  [[ -e $room/Applications ]] || ln -s /Applications "$room/Applications"
  hdiutil create -quiet -ov -volname Papermoth -srcfolder "$room" -format ULFO "$out/Papermoth-$version-Mac.dmg"
}

# for_windows <Rust target> <end of the name>
for_windows() {
  local t=$1 r=$work/windows; mkdir -p "$r"
  python3 -I - "$icons" "$r/papermoth.ico" <<'P'
import struct, sys
d, to = sys.argv[1:]
v = [(n, open(f"{d}/{n}.png", "rb").read()) for n in (16, 24, 32, 48, 64, 256)]
head, at = struct.pack("<HHH", 0, 1, len(v)), 6 + 16 * len(v)
for n, b in v:
    head += struct.pack("<BBBBHHII", n % 256, n % 256, 0, 0, 1, 32, len(b), at)
    at += len(b)
open(to, "wb").write(head + b"".join(b for _, b in v))
P
  cp packaging/windows/papermoth.manifest packaging/windows/papermoth.rc "$r/"
  (cd "$r" && zig rc /:auto-includes none papermoth.rc papermoth.res)
  PAPERMOTH_RES=$r/papermoth.res cargo zigbuild --release -p papermoth -p papermoth-cli --target $t -j $jobs
  local room="$work/Papermoth $version for Windows${2:+ $2}"; mkdir -p "$room"
  cp $target/$t/release/{papermoth,papermoth-cli}.exe LICENCES.txt "$room/"
  for f in packaging/windows/*.cmd; do sed $'s/$/\r/' "$f" > "$room/${f:t}"; done
  (cd "$work" && zip -qr -X "$work/w.zip" "${room:t}" && mv "$work/w.zip" "$out/Papermoth-$version-Windows${2:+-$2}.zip")
}
windows() { for_windows x86_64-pc-windows-gnu }
windows-arm() { for_windows aarch64-pc-windows-gnullvm ARM64 }

# for_linux <Rust target> <end of the name>
for_linux() {
  local t=$1
  # Works with every Linux since 2020.
  cargo zigbuild --release -p papermoth -p papermoth-cli --target $t.2.31 -j $jobs
  local room=$work/papermoth-$version-linux${2:+-$2:l}; mkdir -p "$room"
  cp $target/$t/release/{papermoth,papermoth-cli} LICENCES.txt packaging/linux/{papermoth.desktop,install.sh} "$room/"
  cp "$icons/256.png" "$room/papermoth.png"
  local own=(--uid 0 --gid 0); tar --version | grep -q GNU && own=(--owner=0 --group=0)
  COPYFILE_DISABLE=1 tar $own -czf "$out/Papermoth-$version-Linux${2:+-$2}.tar.gz" -C "$work" "${room:t}"
}
linux() { for_linux x86_64-unknown-linux-gnu }
linux-arm() { for_linux aarch64-unknown-linux-gnu ARM64 }

web() {
  cargo rustc --release -p papermoth --lib --crate-type cdylib --target wasm32-unknown-unknown -j $jobs
  local r=$work/web; mkdir -p "$r"
  wasm-bindgen --target no-modules --no-typescript --out-dir "$r" --out-name papermoth $target/wasm32-unknown-unknown/release/papermoth_app.wasm
  # Everything in one file, so that it also opens from a folder with a double click.
  python3 -I - packaging/web/index.html "$r" "$icons/64.png" "$out/Papermoth.html" <<'P'
import base64, gzip, sys
page, r, icon, to = sys.argv[1:]
b = lambda p: base64.b64encode(open(p, "rb").read()).decode()
wasm = base64.b64encode(gzip.compress(open(f"{r}/papermoth_bg.wasm", "rb").read(), 9, mtime=0)).decode()
js = open(f"{r}/papermoth.js", encoding="utf-8").read().replace("</script", "<\\/script")
go = """
(async () => {
  const say = t => { const w = document.getElementById("wait"); if (w) w.firstElementChild.textContent = t; };
  try {
    const packed = Uint8Array.from(atob(document.getElementById("engine").textContent), c => c.charCodeAt(0));
    const bytes = await new Response(new Blob([packed]).stream().pipeThrough(new DecompressionStream("gzip"))).arrayBuffer();
    await wasm_bindgen({ module_or_path: bytes });
    await wasm_bindgen.start(document.getElementById("papermoth"));
    document.getElementById("wait").remove();
  } catch (e) {
    console.error(e);
    say("Papermoth could not start in this browser. It needs an up-to-date Chrome, Edge, Firefox or Safari. (" + e + ")");
  }
})();
"""
t = open(page, encoding="utf-8").read().replace("ICON", b(icon))
t = t.replace("<!-- PROGRAM -->", f'<script id="engine" type="application/octet-stream">{wasm}</script>\n<script>{js}</script>\n<script>{go}</script>')
open(to, "w", encoding="utf-8").write(t)
P
}

for w in $what; do $w; done
ls -la "$out"
