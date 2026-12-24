#!/bin/bash
# Builds gorilla-web-VERSION-mac-10.13-x86_64.pkg on a Mac. Usage: packaging/macos/build-pkg.sh BINDIR VERSION OUTDIR
set -euo pipefail
bin="$1" version="$2" out="$3" mac=packaging/macos
work="$(mktemp -d)"; trap 'rm -r "$work"' EXIT
for program in gorilla-web gorilla-web-window; do   # the promise in the file name: starts on macOS 10.13
  least="$(otool -l "$bin/$program" | awk '/LC_VERSION_MIN_MACOSX/{v=1} /LC_BUILD_VERSION/{v=1} v && ($1=="version"||$1=="minos"){print $2; exit}')"
  [ "$(printf '%s\n10.13\n' "$least" | sort -t. -k1,1n -k2,2n | tail -1)" = 10.13 ] || { echo "$program needs macOS $least"; exit 1; }
  echo "$program: least macOS $least"
done
app="$work/root/Applications/Gorilla.Web.app/Contents"
mkdir -p "$app/MacOS" "$app/Resources" "$work/root/usr/local/bin" "$work/scripts" "$out"
install -m 755 "$bin/gorilla-web-window" "$app/MacOS/"
sed "s/@VERSION@/$version/" "$mac/Info.plist" > "$app/Info.plist"
install -m 644 "$mac/gorilla-web.icns" LICENSE docs/THIRD_PARTY_LICENSES.md "$app/Resources/"
install -m 755 "$bin/gorilla-web" "$mac/gorilla-web-uninstall" "$work/root/usr/local/bin/"
ln -s "/Applications/Gorilla.Web.app/Contents/MacOS/gorilla-web-window" "$work/root/usr/local/bin/gorilla-web-window"
sed -e "/@NO_SHADOW@/{r packaging/no-shadow.sh
d;}" -e "s/@VERSION@/$version/" "$mac/postinstall" > "$work/scripts/postinstall"
chmod 755 "$work/scripts/postinstall"
# Without this the installer puts the app wherever an older copy of it lies, not in /Applications.
pkgbuild --analyze --root "$work/root" "$work/parts.plist"
plutil -replace 0.BundleIsRelocatable -bool NO "$work/parts.plist"
pkgbuild --root "$work/root" --component-plist "$work/parts.plist" --scripts "$work/scripts" --ownership recommended \
  --identifier io.github.gorillanobakaa-dot.gorilla-web --version "$version" "$out/gorilla-web-$version-mac-10.13-x86_64.pkg"
