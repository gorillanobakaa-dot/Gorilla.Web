# gorilla_no_shadow VERSION: a new install is never hidden by an old copy. POSIX sh, runs as root after the install.
# Other copies of the programs, on PATH or in a person's own folders, get the ending .replaced-by-VERSION. Nothing is
# deleted. apt runs this with a PATH without /usr/local/bin, so it is named here. $KEEP lists the folders the package itself filled.
gorilla_no_shadow() {
  gns_dirs="$(printf '%s\n' "/usr/local/bin:$PATH" | tr ':' '\n'; ls -d /home/*/.local/bin /Users/*/.local/bin /root/.local/bin 2>/dev/null || true)"
  printf '%s\n' "$gns_dirs" | while IFS= read -r gns_d; do
    [ -n "$gns_d" ] && gns_d="$(cd "$gns_d" 2>/dev/null && pwd -P)" || continue
    case " $KEEP " in *" $gns_d "*) continue ;; esac
    for gns_n in gorilla-web gorilla-web-window; do
      if [ -e "$gns_d/$gns_n" ] || [ -L "$gns_d/$gns_n" ]; then
        mv "$gns_d/$gns_n" "$gns_d/$gns_n.replaced-by-$1" && echo "gorilla-web: moved an older copy aside: $gns_d/$gns_n"
      fi
    done
  done
  return 0
}
