#!/bin/zsh
# Take in the scan engine of the program Simple Scan at a fixed revision.
#   tools/take-scan-engine.sh <folder of Simple Scan> <revision>
# It copies the two parts Papermoth uses, and the pretend scanner for the tests, into vendor/ and notes the revision in vendor/scan-engine/FROM.txt.
set -e
from=$1; rev=$2; here=${0:A:h:h}
[ -n "$rev" ] || { echo "which folder, and which revision?"; exit 1; }
t=$(mktemp -d)
git -C "$from" archive "$rev" engine save pretend | tar -x -C "$t"
for p in engine save pretend; do
  to=$here/vendor/scan-$p
  mkdir -p "$to"
  # Their own tests need the sample pages, which stay where they are.
  rsync -a --delete --exclude tests "$t/$p/" "$to/"
  perl -0pi -e 's/version\.workspace = true/version = "0.1.0"/; s/edition\.workspace = true/edition = "2024"/; s/license\.workspace = true/license = "MIT OR Apache-2.0"/; s/path = "\.\.\/engine"/path = "..\/scan-engine"/; s/\n\[dev-dependencies\]\n(?:[^\[]*\n)*//' "$to/Cargo.toml"
done
git -C "$from" log -1 --format="Simple Scan %H, %cd: %s" --date=short "$rev" > "$here/vendor/scan-engine/FROM.txt"
cat "$here/vendor/scan-engine/FROM.txt"
