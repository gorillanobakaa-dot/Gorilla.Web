#!/usr/bin/env bash
# Builds gorilla-web_VERSION_amd64.deb. Usage: packaging/linux/build-deb.sh BINDIR VERSION OUTDIR (from the repository root)
set -euo pipefail
bin="$1" version="$2" out="$3"
root="$(mktemp -d)"; trap 'rm -r "$root"' EXIT
chmod 755 "$root"
install -Dm755 -t "$root/usr/bin" "$bin/gorilla-web" "$bin/gorilla-web-window"
install -Dm644 -t "$root/usr/share/applications" packaging/linux/gorilla-web.desktop
for size in 16 32 48 64 128 256; do
  install -Dm644 "packaging/icons/gorilla-web-$size.png" "$root/usr/share/icons/hicolor/${size}x$size/apps/gorilla-web.png"
done
install -Dm644 packaging/icons/gorilla-web.svg "$root/usr/share/icons/hicolor/scalable/apps/gorilla-web.svg"
install -Dm644 LICENSE "$root/usr/share/doc/gorilla-web/copyright"
install -Dm644 -t "$root/usr/share/doc/gorilla-web" docs/THIRD_PARTY_LICENSES.md
mkdir "$root/DEBIAN"
cat > "$root/DEBIAN/control" <<EOF
Package: gorilla-web
Version: $version
Architecture: amd64
Maintainer: Gorilla.Web <gorillanobakaa-dot@users.noreply.github.com>
Section: web
Priority: optional
Installed-Size: $(du -sk "$root/usr" | cut -f1)
Depends: libc6 (>= 2.35), libgcc-s1, libgl1, libegl1, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxrandr2, libxkbcommon0, libxkbcommon-x11-0, libwayland-client0, libwayland-cursor0, libwayland-egl1, hicolor-icon-theme
Homepage: https://github.com/gorillanobakaa-dot/Gorilla.Web
Description: small web reader for people, scripts and language models
 gorilla-web reads and searches the web from a terminal and prints compact text.
 gorilla-web-window shows the same pages in a small window. No telemetry.
EOF
{ printf '#!/bin/sh\nset -e\nKEEP="/usr/bin"\n'; cat packaging/no-shadow.sh
  printf '[ "$1" = configure ] && gorilla_no_shadow "%s"\nexit 0\n' "$version"; } > "$root/DEBIAN/postinst"
chmod 755 "$root/DEBIAN/postinst"
mkdir -p "$out"
dpkg-deb --root-owner-group --build "$root" "$out/gorilla-web_${version}_amd64.deb"
