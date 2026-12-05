#!/bin/sh
# Prepare a Linux test host for the test coordinator: Nix for the build tools, Rex and Tailscale.
#
# The coordinator ships everything else, and every step runs in the tested revision's development
# shell (its flake.nix), so the host needs no clone of its own. Without --apply this only checks
# and prints what it would change. It changes only the current user's files, and prints the
# command for anything that needs root or a sign-in.
set -eu

REX_PORT=7297
DROP_IN="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/rex.service.d/tailnet.conf"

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

if command -v nix >/dev/null; then
  ok "Nix $(nix --version | sed 's/.* //')"
else
  owner "install Nix (needs root): sh <(curl -L https://nixos.org/nix/install) --daemon"
fi

rex=$(command -v rex || true)
if [ -n "$rex" ]; then
  ok "Rex at $rex"
else
  owner "install Rex (needs root): curl -fsSL https://pkgs.superlogical.com/rex/install.sh | sh"
fi

if command -v tailscale >/dev/null && tailscale status >/dev/null 2>&1; then
  ok "Tailscale is up"
elif command -v tailscale >/dev/null; then
  owner "sign in to Tailscale: sudo tailscale up"
else
  owner "install Tailscale (needs root): curl -fsSL https://tailscale.com/install.sh | sh, then sudo tailscale up"
fi

# The Rex server runs as this user's systemd unit, which `rex server install` writes, enabled so it
# starts at boot with lingering. The drop-in adds the tailnet listener to the unit's own command,
# so the coordinator reaches the server through Tailscale identity.
if [ -n "$rex" ]; then
  unit="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/rex.service"
  if [ -f "$unit" ]; then
    ok "the rex.service user unit is installed"
  else
    change "install the Rex server as a user unit" "$rex" server install
  fi
  if [ "$(loginctl show-user "$(id -un)" -p Linger --value 2>/dev/null)" = yes ]; then
    ok "this user's services start at boot (lingering)"
  else
    owner "let this user's services start at boot (may ask for a password): loginctl enable-linger $(id -un)"
  fi
  if systemctl --user is-enabled rex.service >/dev/null 2>&1; then
    ok "rex.service starts at boot"
  else
    change "systemctl --user enable rex.service" systemctl --user enable rex.service
  fi
  base=$(sed -n 's/^ExecStart=//p' "$unit" 2>/dev/null | tail -n 1)
  wanted="ExecStart=$base --extra-listen tailnet://:$REX_PORT"
  if [ -n "$base" ] && grep -qxF -- "$wanted" "$DROP_IN" 2>/dev/null; then
    ok "the Rex server listens on the tailnet ($DROP_IN)"
  else
    write_drop_in() {
      mkdir -p "$(dirname "$DROP_IN")"
      base=$(sed -n 's/^ExecStart=//p' "$unit" | tail -n 1)
      printf '%s\n' "# Add the tailnet listener, so the test coordinator reaches this server through Tailscale identity." \
        '[Service]' 'ExecStart=' "ExecStart=$base --extra-listen tailnet://:$REX_PORT" > "$DROP_IN"
      systemctl --user daemon-reload
    }
    change "write $DROP_IN" write_drop_in
    # Restarting the server ends every terminal it holds, perhaps this one.
    owner "restart the Rex server: systemctl --user restart rex.service"
  fi
fi

[ $pending = 0 ] && echo "nothing to change"
exit $pending
