#!/bin/sh
# Installs Trackpad Studio after `cargo build --release` in this folder. Used by
# every package, and by hand: sudo ./install.sh
# Usage: install.sh [ROOT]   (ROOT is where a package collects its files)
set -eu
cd "$(dirname "$0")"
id=io.github.aaronroquefonseca.LinuxTrackpadDriver
usr="${1:-}/usr"
install -Dm755 target/release/ltd-app "$usr/bin/ltd-app"
install -Dm644 "data/$id.desktop" "$usr/share/applications/$id.desktop"
install -Dm644 "data/$id.metainfo.xml" "$usr/share/metainfo/$id.metainfo.xml"
install -Dm644 "data/$id.svg" "$usr/share/icons/hicolor/scalable/apps/$id.svg"
install -Dm644 "data/$id-symbolic.svg" "$usr/share/icons/hicolor/symbolic/apps/$id-symbolic.svg"
