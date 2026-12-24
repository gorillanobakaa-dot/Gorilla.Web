#!/bin/bash
# Installs the .pkg for real on a GitHub Mac, checks each item of the installer checklist, runs the uninstaller and
# checks again. Writes {id: true} to $FIELDKIT_CHECKS and fails when one item is not proven.
# Limit: GitHub has no macOS 10.13. The build refuses a program that asks for a newer one; a start there is not proven.
set -u
installer="${FIELDKIT_INSTALLER:?}" version="${FIELDKIT_VERSION:?}"
proven="" failed=0
check() { local id="$1" why="$2"; shift 2; if "$@"; then proven="$proven${proven:+, }\"$id\": true"; echo "PASS $id"; else failed=1; echo "FAIL $id : $why"; fi; }
APP="/Applications/Gorilla.Web.app"
BIN=/usr/local/bin/gorilla-web
sw_vers

printf '#!/bin/sh\necho old\n' > /tmp/old-gorilla-web; chmod 755 /tmp/old-gorilla-web
mkdir -p "$HOME/.local/bin"; cp /tmp/old-gorilla-web "$HOME/.local/bin/gorilla-web"
sudo installer -pkg "$installer" -target / -verbose || { echo "the install failed"; sudo tail -30 /var/log/install.log; exit 1; }
sudo grep "gorilla-web:" /var/log/install.log | tail -5
[ "$($BIN --version)" = "gorilla-web $version" ] || { echo "the installed program says '$($BIN --version)'"; exit 1; }
$BIN fetch https://example.com --js off || { echo "the installed program could not read a page"; exit 1; }
/usr/local/bin/gorilla-web-window sandbox-check || { echo "the window program does not start"; exit 1; }

print() { /usr/libexec/PlistBuddy -c "Print :$1" "$APP/Contents/Info.plist"; }
docked() { defaults read com.apple.dock persistent-apps | grep -q Gorilla.Web.app; }
bundle() { plutil -lint "$APP/Contents/Info.plist" && [ "$(print CFBundleShortVersionString)" = "$version" ] && [ -x "$APP/Contents/MacOS/$(print CFBundleExecutable)" ] && [ -s "$APP/Contents/Resources/$(print CFBundleIconFile).icns" ]; }
listed() {
  local tool=/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister
  "$tool" -f "$APP"; "$tool" -dump > /tmp/ls.txt; grep -q "$APP" /tmp/ls.txt
}
path_ok() { local p; p="$(cat /etc/paths | paste -sd: -)"; [ "$(PATH="$p" bash -c 'command -v gorilla-web')" = "$BIN" ]; }
first() { path_ok && [ ! -e "$HOME/.local/bin/gorilla-web" ] && [ -e "$HOME/.local/bin/gorilla-web.replaced-by-$version" ]; }
check app_bundle "no valid $APP" bundle
check launchpad_spotlight "the app is not registered" listed
check desktop_icon "no Desktop icon" test "$(readlink "$HOME/Desktop/Gorilla.Web")" = "$APP"
check on_path "gorilla-web is not on PATH" path_ok
check no_shadow_copy "an older copy is found first" first
check dock "the app is not in the Dock" docked
sudo /usr/local/bin/gorilla-web-uninstall --yes
removed() { [ ! -e "$APP" ] && [ ! -e $BIN ] && [ ! -L "$HOME/Desktop/Gorilla.Web" ] && [ ! -L $BIN-window ] && [ ! -e $BIN-uninstall ] && ! docked && ! pkgutil --pkg-info io.github.gorillanobakaa-dot.gorilla-web >/dev/null 2>&1; }
check uninstall_clean "something is left after the uninstall" removed
echo "{$proven}" > "${FIELDKIT_CHECKS:-/dev/null}"
exit $failed
