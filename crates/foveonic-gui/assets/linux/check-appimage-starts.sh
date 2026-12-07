#!/bin/bash
# Starts an AppImage the way the AppImage catalog tests it: on Ubuntu 22.04
# with only the catalog's X server and graphics packages, under Xvfb, without
# network. Passes once a window shows and the app stays running. Libraries
# the app loads at run time that the package forgot fail here, not on users.
set -euo pipefail

# The X server, X client and graphics packages among those the catalog's
# test installs on its runner. libxkbcommon-x11 is not one of them.
packages='xvfb xterm icewm x11-utils x11-apps xdotool libgl1 libgl1-mesa-dri libvulkan1 mesa-vulkan-drivers libsdl2-2.0-0'
# The catalog waits 10 seconds, then up to 20 more for a window, and lets
# the window draw for 2 seconds before its screenshot.
startup_seconds=10
window_seconds=20
draw_seconds=2

if [ "${1:-}" != --inside ]; then
  appimage=$(readlink -f "$1")
  image=foveonic-appimage-check
  docker build -q -t "$image" - <<EOF
FROM ubuntu:22.04
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends $packages
EOF
  exec docker run --rm --network none \
    -v "$appimage:/app.AppImage:ro" -v "$(readlink -f "$0"):/check.sh:ro" \
    "$image" /check.sh --inside /app.AppImage
fi

# Containers have no FUSE to mount the AppImage, so it runs extracted.
export DISPLAY=:99 APPIMAGE_EXTRACT_AND_RUN=1
log=/tmp/app.log
Xvfb :99 -screen 0 800x600x24 > /dev/null 2>&1 &
# Mounted files keep the host's permissions; the copy is made executable.
cp "$2" /tmp/app.AppImage
chmod +x /tmp/app.AppImage
cd /tmp
./app.AppImage > "$log" 2>&1 &
app=$!
sleep "$startup_seconds"
for _ in $(seq "$window_seconds"); do
  kill -0 "$app" 2> /dev/null || break
  xdotool search --onlyvisible --name . > /dev/null 2>&1 && break
  sleep 1
done
window=$(xdotool search --onlyvisible --name . 2> /dev/null || true)
sleep "$draw_seconds"
cat "$log"
if ! kill -0 "$app" 2> /dev/null; then
  echo "::error::The AppImage exited instead of showing a window"
  exit 1
fi
if [ -z "$window" ]; then
  echo "::error::The AppImage showed no window"
  exit 1
fi
if grep -E 'could not be loaded|error while loading shared libraries' "$log"; then
  echo "::error::The AppImage could not load a library"
  exit 1
fi
echo "The AppImage showed a window"
