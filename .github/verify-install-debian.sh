#!/usr/bin/env bash
# Installs the .deb for real in a clean Debian container, checks each item of the installer checklist, removes it and
# checks again. Writes {id: true} to $FIELDKIT_CHECKS and fails when one item is not proven.
set -u
installer="${FIELDKIT_INSTALLER:?}" version="${FIELDKIT_VERSION:?}"
proven="" failed=0
check() { local id="$1" why="$2"; shift 2; if "$@"; then proven+="${proven:+, }\"$id\": true"; echo "PASS $id"; else failed=1; echo "FAIL $id : $why"; fi; }
desktop=/usr/share/applications/gorilla-web.desktop
hicolor=/usr/share/icons/hicolor

# An older copy that would be found first.
mkdir -p /root/.local/bin /usr/local/bin
for old in /root/.local/bin /usr/local/bin; do printf '#!/bin/sh\necho old\n' > $old/gorilla-web; chmod 755 $old/gorilla-web; done

apt-get install -y "$installer" || { echo "the install failed"; exit 1; }
hash -r
[ "$(gorilla-web --version)" = "gorilla-web $version" ] || { echo "the installed program says '$(gorilla-web --version)'"; exit 1; }
gorilla-web fetch https://example.com --js off || { echo "the installed program could not read a page"; exit 1; }
# The package's own dependencies must be enough for the window: nothing but a virtual screen is added after it.
if ldd /usr/bin/gorilla-web-window | grep "not found"; then exit 1; fi
apt-get install -y --no-install-recommends xvfb xauth desktop-file-utils >/dev/null
xvfb-run -a gorilla-web-window --smoke https://example.com | tee /tmp/smoke.txt
grep -q "^OK .*Example Domain" /tmp/smoke.txt || { echo "the window did not open"; exit 1; }

field() { grep -m1 "^$1=" "$desktop" | cut -d= -f2-; }
icons() {
  local s
  for s in 16 32 48 64 128 256; do
    python3 - "$hicolor/${s}x$s/apps/gorilla-web.png" "$s" <<'PY' || return 1
import struct, sys
head = open(sys.argv[1], "rb").read(24)
sys.exit(head[:8] != b"\x89PNG\r\n\x1a\n" or struct.unpack(">II", head[16:]) != (int(sys.argv[2]),) * 2)
PY
  done
  [ -s $hicolor/scalable/apps/gorilla-web.svg ]
}
menus() { [ "$(field Name)" = Gorilla.Web ] && [[ "$(field Categories)" == *Network* ]] && [ "$(field Icon)" = gorilla-web ] && ! grep -qE '^(NoDisplay|Hidden)=true' $desktop; }
# The window program is no terminal program: it opens by itself, under the name its window carries.
entry() { [ "$(field Terminal)" = false ] && [ "$(field Exec)" = "gorilla-web-window %u" ] && grep -q "with_app_id(\"$(field StartupWMClass)\")" crates/web-window/src/main.rs; }
first() { [ "$(command -v gorilla-web)" = /usr/bin/gorilla-web ] && [ -e "/root/.local/bin/gorilla-web.replaced-by-$version" ] && [ -e "/usr/local/bin/gorilla-web.replaced-by-$version" ]; }
check usr_bin "the programs are not in /usr/bin" test -x /usr/bin/gorilla-web -a -x /usr/bin/gorilla-web-window
check desktop_file "$desktop is missing or wrong" desktop-file-validate $desktop
check icons "an icon is missing or has the wrong size" icons
check menus "the entry cannot show in menus" menus
check terminal_entry "the entry does not open the window program" entry
check no_shadow_copy "an older copy is found first" first
apt-get remove -y gorilla-web >/dev/null
removed() { [ -z "$(ls /usr/bin/gorilla-web* $desktop $hicolor/*/apps/gorilla-web.* 2>/dev/null)" ]; }
check remove_clean "files are left after the removal" removed
echo "{$proven}" > "${FIELDKIT_CHECKS:-/dev/null}"
exit $failed
