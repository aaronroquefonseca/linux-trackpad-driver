#!/usr/bin/env bash
# build-deb.sh — build linux-trackpad-driver-app_X.Y.Z_ARCH.deb (Trackpad Studio).
#
# Usage: build-deb.sh OUT_DIR
# Apart from debian/, so that building the driver never needs GTK. The version
# comes from app/Cargo.toml. Build on the oldest system to support: the package
# asks for at least the library versions it was built with.
# Needs: cargo, dpkg-dev, libgtk-4-dev, libadwaita-1-dev.
set -euo pipefail

mkdir -p -- "${1:?usage: build-deb.sh OUT_DIR}"
OUT="$(cd -- "$1" && pwd)"
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
NAME=linux-trackpad-driver-app
VERSION="$(sed -n 's/^version = "\(.*\)"$/\1/p' app/Cargo.toml | head -n 1)"
ARCH="$(dpkg --print-architecture)"

(cd app && CARGO_TARGET_DIR=target cargo build --locked --release)

WORK="$(mktemp -d)"
trap 'rm -rf -- "$WORK"' EXIT
chmod 755 "$WORK"
ROOT="$WORK/root"
app/install.sh "$ROOT"
strip --strip-unneeded "$ROOT/usr/bin/ltd-app"
install -Dm644 debian/copyright "$ROOT/usr/share/doc/$NAME/copyright"

# dpkg-shlibdeps only runs beside a debian/control.
mkdir -p "$WORK/debian" "$ROOT/DEBIAN"
printf 'Source: %s\n\nPackage: %s\nArchitecture: any\n' "$NAME" "$NAME" > "$WORK/debian/control"
LIBS="$(cd "$WORK" && dpkg-shlibdeps -O root/usr/bin/ltd-app)"
LIBS="${LIBS#shlibs:Depends=}"
[ -n "$LIBS" ] || { echo "build-deb: found no library packages" >&2; exit 1; }

cat > "$ROOT/DEBIAN/control" <<EOF
Package: $NAME
Version: $VERSION-1
Architecture: $ARCH
Maintainer: $(sed -n 's/^Maintainer: //p' debian/control)
Installed-Size: $(du -k -s "$ROOT/usr" | cut -f1)
Depends: linux-trackpad-driver (>= 0.1.7), hicolor-icon-theme, $LIBS
Section: utils
Priority: optional
Homepage: https://github.com/aaronroquefonseca/linux-trackpad-driver
Description: Trackpad Studio, a settings app for linux-trackpad-driver
 Shows your trackpads and changes how they click, feel and move the pointer.
 The driver works without this app.
EOF
dpkg-deb --root-owner-group --build "$ROOT" "$OUT/${NAME}_${VERSION}-1_${ARCH}.deb"
