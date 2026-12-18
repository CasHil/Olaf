#!/bin/bash
# Record what upstream's terminal UI (the Zig `olaf` without arguments)
# draws for typed keys, for the replay test of the Rust CLI
# (rust/cli/tests/tui_cases.rs). Run it again only when the expected
# output should change, and review the diff.
#
#   rust/bench/record_tui_cases.sh <upstream olaf binary>
#
# Build the reference as for record_cli_cases.sh. Each case is a
# tui_session.py run in a pseudo-terminal, stored like rust/cli-cases:
# <name>.toml, <name>.stdout and <name>.stderr.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
rust=$(cd "$here/.." && pwd)
bin=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
cases="$rust/tui-cases"
mkdir -p "$cases"
find "$cases" -maxdepth 1 -type f \( -name '*.toml' -o -name '*.stdout' -o -name '*.stderr' \) -delete

record() { # name session-args...
	local name=$1 sep="" a
	shift
	{
		printf 'bin.name = "olaf"\nargs = ['
		for a in "$@"; do
			a=${a//\\/\\\\}
			a=${a//\"/\\\"}
			printf '%s"%s"' "$sep" "$a"
			sep=", "
		done
		printf ']\nfs.sandbox = true\n'
	} > "$cases/$name.toml"
	timeout 300 python3 "$rust/cli/tui_session.py" "$bin" "$@" \
		> "${cases:?}/${name:?}.stdout" 2> "${cases:?}/${name:?}.stderr" || true
}

UP='\e[A' DOWN='\e[B' ENTER='\r' BS='\x7f'

# Browsing: cursor keys, folders, home, hidden files, back. (Not above
# the sandbox: with about a thousand entries in a folder upstream crashes.)
record browse j j k "$DOWN" "$UP" "$DOWN" "$ENTER" "$BS" '~' h h "$BS" j "$ENTER" j "$ENTER" q
# Store, query and fragmented query of one clip, then of a clip that
# was never stored, then files that are not audio or empty.
record operations j j j s m f j j j j m s j j j j j j s m Q
record errors j j j j j j j j j s m f j j j j j j j j j j s q
# Ctrl+S stores (letters arrive with Ctrl as well), Ctrl+C quits.
record ctrl j j j '\x13' '\x03'
# A lone ESC quits after its timeout; a pasted text is ignored.
record paste j j j '\e[200~s q\e[201~' 'x\e[200~s ~' 'y\e[201~' 'z~' '\e'
# Long folders scroll; a small window truncates.
record scroll many=40 "$DOWN" "$ENTER" j j j j j j j j j j j j j j j j j j j j j j j j j j j j k k "$BS" q
record small size=40x10 j j j s m q
record tiny size=12x4 j j q
# Start-up probes: mode 2027, Kitty text sizing and graphics, iTerm2
# capabilities, multiplexers and the width override, with names whose
# width depends on the terminal.
record probe-2027 answer=2027,da1 'file=⌚ watch.mp3' 'file=☀ sun.wav' j q
record probe-kitty env=TERM=xterm-kitty answer=2027,cpr,kitty,da1 'file=⌚ watch.mp3' q
record probe-kitty-sizing env=KITTY_WINDOW_ID=1 answer=cpr,kitty,da1 'file=⌚ watch.mp3' q
record probe-iterm env=TERM_PROGRAM=iTerm.app env=TERM_FEATURES=T3Sx answer=2027,iterm 'file=⌚ watch.mp3' q
record probe-tmux env=TMUX=/tmp/x answer=2027,da1 'file=⌚ watch.mp3' q
record probe-override env=ZZ_UNICODE_WIDTH=unicode env=TERM=screen 'file=⌚ watch.mp3' q
record probe-ghostty env=TERM=xterm-ghostty answer=da1 'file=⌚ watch.mp3' q
