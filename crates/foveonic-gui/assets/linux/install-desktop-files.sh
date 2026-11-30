#!/bin/sh
# Installs the desktop entry, AppStream metadata, icon and license below PREFIX.
# Every Linux package calls this, so the list has one owner. The 1024-pixel
# app icon is resized because icon themes and Flathub stop at 512 pixels.
set -eu
prefix=$1
id=app.foveonic.Foveonic
here=$(dirname "$0")
icons="$prefix/share/icons/hicolor/512x512/apps"
install -Dm644 "$here/$id.desktop" -t "$prefix/share/applications"
install -Dm644 "$here/$id.metainfo.xml" -t "$prefix/share/metainfo"
install -Dm644 "$here/../../../../LICENSE" -t "$prefix/share/licenses/$id"
mkdir -p "$icons"
gdk-pixbuf-thumbnailer -s 512 "$here/../icon.png" "$icons/$id.png"
