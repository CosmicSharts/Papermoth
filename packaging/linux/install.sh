#!/bin/sh
# Put Papermoth into your own home folder. Needs no administrator. Run with --remove to take it out again.
set -e
here=$(cd "$(dirname "$0")" && pwd)
bin=${XDG_BIN_HOME:-$HOME/.local/bin}
share=${XDG_DATA_HOME:-$HOME/.local/share}
if [ "$1" = --remove ]; then
  rm -f "$bin/papermoth" "$bin/papermoth-cli" "$share/applications/papermoth.desktop" "$share/icons/hicolor/256x256/apps/papermoth.png"
  echo "Papermoth was removed. Your settings are still in ${XDG_CONFIG_HOME:-$HOME/.config}/Papermoth."
  exit
fi
mkdir -p "$bin" "$share/applications" "$share/icons/hicolor/256x256/apps"
install -m 755 "$here/papermoth" "$here/papermoth-cli" "$bin/"
install -m 644 "$here/papermoth.png" "$share/icons/hicolor/256x256/apps/papermoth.png"
# Quoted only when the path needs it: xdg-mime takes the quotes for part of the name and falls back to another program.
case $bin in *[!A-Za-z0-9_./-]*) run="\"$bin/papermoth\"" ;; *) run=$bin/papermoth ;; esac
sed "s|^Exec=papermoth|Exec=$run|" "$here/papermoth.desktop" > "$share/applications/papermoth.desktop"
command -v update-desktop-database >/dev/null 2>&1 && update-desktop-database "$share/applications" || true
echo "Papermoth is in your list of programs now."
