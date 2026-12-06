#!/bin/sh
# Prepare an Apple silicon macOS test host for the test coordinator: the build and test tools, Rex and Tailscale.
#
# The coordinator ships everything else. Without --apply this only checks and prints what it would
# change. It changes only what the current user may, and prints the command for anything that
# needs a password or a sign-in.
set -eu

REX_PORT=7297
AGENT_LABEL=local.rex.server
AGENT="$HOME/Library/LaunchAgents/$AGENT_LABEL.plist"
MINIMUM_PYTHON=3.10
BREW=/opt/homebrew/bin/brew
# Where the Rex app and a separately installed command-line tool keep `rex`.
REX_CANDIDATES="$HOME/.local/bin/rex
/Applications/Rex.app/Contents/Helpers/Rex Server.rex/Contents/MacOS/rex"

apply=false
case "${1:-}" in
  --apply) apply=true ;;
  '') ;;
  *) echo "usage: $0 [--apply]" >&2; exit 2 ;;
esac
pending=0
ok() { echo "ok: $*"; }
owner() { echo "for you to run: $*"; pending=1; }
# change DESCRIPTION COMMAND...: run COMMAND with --apply, otherwise say it would.
change() {
  description=$1; shift
  if $apply; then echo "changing: $description"; "$@"; else echo "would change: $description"; pending=1; fi
}

if [ ! -x "$BREW" ]; then
  owner "install Homebrew (asks for your password): /bin/bash -c \"\$(curl -fsSL https://raw.githubusercontent.com/Homebrew/install/HEAD/install.sh)\""
  exit 1
fi
ok "Homebrew"
# brew_tool COMMAND FORMULA: install FORMULA unless COMMAND is already there.
brew_tool() {
  if command -v "$1" >/dev/null || [ -x "/opt/homebrew/bin/$1" ]; then
    ok "$1"
  else
    change "brew install $2" "$BREW" install "$2"
  fi
}
# Rust links with the Command Line Tools, which also bring git. /usr/bin/git exists without them,
# as a stub that offers to install them.
if xcode-select -p >/dev/null 2>&1; then
  ok "the Command Line Tools"
else
  owner "install the Command Line Tools (a dialog asks to confirm): xcode-select --install"
fi
brew_tool cmake cmake
brew_tool exiftool exiftool
if /opt/homebrew/bin/python3 -c "import sys; sys.exit(sys.version_info < tuple(map(int, '$MINIMUM_PYTHON'.split('.'))))" 2>/dev/null; then
  ok "Homebrew Python $MINIMUM_PYTHON or newer"
else
  change "brew install python" "$BREW" install python
fi

rustup=$(command -v rustup || echo "$HOME/.cargo/bin/rustup")
if [ -x "$rustup" ]; then
  ok "rustup at $rustup"
else
  install_rustup() { curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --no-modify-path; }
  change "install rustup" install_rustup
fi
if [ -x "$rustup" ] && "$rustup" toolchain list | grep -q '^stable-'; then
  ok "the stable Rust toolchain"
else
  change "rustup toolchain install stable" "$rustup" toolchain install stable
fi
# The change gate lints the browser build.
if [ -x "$rustup" ] && "$rustup" target list --installed | grep -q '^wasm32-unknown-unknown$'; then
  ok "the wasm32-unknown-unknown Rust target"
else
  change "rustup target add wasm32-unknown-unknown" "$rustup" target add wasm32-unknown-unknown
fi
# The change gate's browser check drives Chrome for Testing from Node.
if [ -x /opt/homebrew/bin/node ]; then
  ok "Homebrew Node"
else
  change "brew install node" "$BREW" install node
fi
if ls -d "$HOME"/Library/Caches/ms-playwright/chromium-* >/dev/null 2>&1; then
  ok "Chrome for Testing from Playwright"
else
  change "npx playwright install chromium" /opt/homebrew/bin/npx --yes playwright install chromium
fi

rex=$(command -v rex || true)
if [ -z "$rex" ]; then
  rex=$(printf '%s\n' "$REX_CANDIDATES" | while read -r candidate; do
    if [ -x "$candidate" ]; then echo "$candidate"; break; fi
  done)
fi
if [ -n "$rex" ]; then
  ok "Rex at $rex"
else
  owner "install Rex: https://www.superlogical.com/rex/docs/installation"
fi

# The tailnet listener asks the open-source tailscaled who is calling. The Tailscale app has no
# such local interface, and running both makes two nodes for one machine.
if [ -d /Applications/Tailscale.app ]; then
  echo "warning: the Tailscale app is installed; sign it out and quit it so only tailscaled runs"
fi
if [ -x /opt/homebrew/bin/tailscale ]; then
  ok "Homebrew tailscale"
else
  change "brew install tailscale" "$BREW" install tailscale
fi
if [ -S /var/run/tailscaled.socket ]; then
  ok "tailscaled is running"
else
  owner "start tailscaled (asks for your password): sudo $BREW services start tailscale"
fi
if /opt/homebrew/bin/tailscale status >/dev/null 2>&1; then
  ok "Tailscale is up"
else
  owner "sign in to Tailscale: /opt/homebrew/bin/tailscale up"
fi

# A login item keeps the Rex server running with the tailnet listener.
if [ -d /Applications/Rex.app ]; then
  echo "warning: the Rex app runs a server of its own; a test host runs the command-line server from the login item instead"
fi
if [ -n "$rex" ]; then
  wanted="<?xml version=\"1.0\" encoding=\"UTF-8\"?>
<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">
<plist version=\"1.0\">
<dict>
  <key>Label</key><string>$AGENT_LABEL</string>
  <key>ProgramArguments</key>
  <array>
    <string>$rex</string>
    <string>server</string><string>run</string>
    <string>--extra-listen</string><string>tailnet://:$REX_PORT</string>
  </array>
  <key>RunAtLoad</key><true/>
  <key>KeepAlive</key><true/>
</dict>
</plist>"
  domain="gui/$(id -u)"
  # Starting or restarting the server ends the terminals it holds, perhaps this one, so those
  # are left to you.
  start="\"$rex\" server stop; launchctl bootstrap $domain \"$AGENT\""
  loaded=false
  if launchctl print "$domain/$AGENT_LABEL" >/dev/null 2>&1; then
    loaded=true
    start="launchctl bootout $domain/$AGENT_LABEL; $start"
  fi
  if [ "$(cat "$AGENT" 2>/dev/null)" = "$wanted" ]; then
    ok "the Rex login item $AGENT"
    if $loaded; then ok "the Rex login item is loaded"; else owner "start the Rex login item: $start"; fi
  else
    write_agent() { mkdir -p "$(dirname "$AGENT")" && printf '%s\n' "$wanted" > "$AGENT"; }
    change "write $AGENT" write_agent
    owner "restart the Rex server from it: $start"
  fi
fi

[ $pending = 0 ] && echo "nothing to change"
exit $pending
