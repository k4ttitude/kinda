#!/usr/bin/env bash
# Builds esptool.js from a pinned commit of https://github.com/espressif/esptool-js.
# Why not npm: 0.7.1, the newest release, leaves the ESP32-S31's watchdogs running
# (fixed in a07ee04) and resets wrongly after flashing (87ae1e5) and on a speed
# change (d64a31b). Once a release has all three, pin that instead.
set -euo pipefail
commit=d64a31b6641b1eb788c616abd135120f96d7e969
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
git clone -q https://github.com/espressif/esptool-js "$work"
cd "$work"
git checkout -q "$commit"
# Its postinstall and prepare scripts aren't needed: the build runs right below.
npm ci --ignore-scripts --no-audit --no-fund
npx tsc
npx rollup --config
cp bundle.js "$here/esptool.js"
{
  echo "esptool.js is built by build.sh from espressif/esptool-js at $commit."
  echo "It bundles esp-flasher-stub (Apache-2.0 or MIT), pako (MIT and Zlib) and atob-lite (MIT)."
  for f in LICENSE node_modules/pako/LICENSE node_modules/atob-lite/LICENSE*; do printf '\n==== %s ====\n\n' "${f#node_modules/}"; cat "$f"; done
} > "$here/LICENSES.txt"
