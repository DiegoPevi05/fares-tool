#!/bin/sh
# Removes what install.sh installed. Settings and the list of projects stay.
set -eu
data="${XDG_DATA_HOME:-$HOME/.local/share}"
rm -f "$HOME/.local/bin/fares-gui" "$data/applications/fares.desktop" "$data/icons/hicolor/256x256/apps/fares.png"

keys=org.gnome.settings-daemon.plugins.media-keys
path=/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/fares/
if list=$(gsettings get $keys custom-keybindings 2>/dev/null); then
    case "$list" in *"'$path'"*)
        new=$(printf '%s' "$list" | sed "s|, '$path'||; s|'$path', ||; s|'$path'||")
        [ "$new" = "[]" ] && new="@as []"
        gsettings set $keys custom-keybindings "$new"
        gsettings reset-recursively $keys.custom-keybinding:$path ;;
    esac
fi
echo "Fares is removed. Your settings are still in ${XDG_CONFIG_HOME:-$HOME/.config}/fares and $data/fares."
