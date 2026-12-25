#!/usr/bin/env bash
# build-rpm.sh — build the linux-trackpad-driver-app RPM (Trackpad Studio).
#
# Usage: build-rpm.sh OUT_DIR
# The version comes from app/Cargo.toml.
# Needs: rpm-build, cargo, gcc, gtk4-devel, libadwaita-devel.
set -euo pipefail

mkdir -p -- "${1:?usage: build-rpm.sh OUT_DIR}"
OUT="$(cd -- "$1" && pwd)"
cd "$(dirname "${BASH_SOURCE[0]}")/../.."
VERSION="$(sed -n 's/^version = "\(.*\)"$/\1/p' app/Cargo.toml | head -n 1)"

WORK="$(mktemp -d)"
trap 'rm -rf -- "$WORK"' EXIT
mkdir -p "$WORK/SOURCES"
tar --mtime='@0' --transform "s,^,linux-trackpad-driver-${VERSION}/," \
  --exclude=app/target -czf "$WORK/SOURCES/linux-trackpad-driver-${VERSION}.tar.gz" \
  app LICENSE-MIT LICENSE-APACHE
rpmbuild -bb --define "_topdir $WORK" --define "ltd_version $VERSION" \
  packaging/app/linux-trackpad-driver-app.spec
# Not the debuginfo and debugsource packages.
cp -- "$WORK"/RPMS/*/linux-trackpad-driver-app-"$VERSION"-*.rpm "$OUT/"
