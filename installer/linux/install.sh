#!/bin/sh
# Builds Fares with Rust and installs it for this user. No administrator rights are used.
#   ./install.sh              install or update, with Ctrl+Alt+F as the shortcut (GNOME)
#   ./install.sh --no-shortcut
set -eu
cd "$(dirname "$0")"

bin="$HOME/.local/bin"
data="${XDG_DATA_HOME:-$HOME/.local/share}"
shortcut=yes
[ "${1:-}" = "--no-shortcut" ] && shortcut=no

say() { printf '\n%s\n' "$*"; }

# ----- what is needed
PATH="$HOME/.cargo/bin:$PATH"
if ! command -v cargo >/dev/null; then
    say "Rust is missing. Install it with:"
    echo "  curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh"
    echo "and run ./install.sh again."
    exit 1
fi
missing=""
command -v cc >/dev/null || missing="$missing compiler"
libraries=$( (/sbin/ldconfig -p || ldconfig -p) 2>/dev/null || true)
for lib in libX11.so.6 libXcursor.so.1 libXi.so.6 libxkbcommon.so.0 libxkbcommon-x11.so.0 libGL.so.1 libEGL.so.1; do
    case "$libraries" in *"$lib"*) ;; *) missing="$missing $lib" ;; esac
done
# FARES_NO_CHECK=1 goes on anyway, for systems that keep them somewhere else.
if [ -n "$missing" ] && [ -z "${FARES_NO_CHECK:-}" ]; then
    say "Missing:$missing"
    echo "Install what is missing with the line for your system, and run ./install.sh again:"
    echo "  Ubuntu, Debian:  sudo apt install build-essential libx11-6 libxcursor1 libxi6 libxkbcommon0 libxkbcommon-x11-0 libgl1 libegl1"
    echo "  Fedora:          sudo dnf install gcc libX11 libXcursor libXi libxkbcommon libxkbcommon-x11 mesa-libGL mesa-libEGL"
    echo "  Arch:            sudo pacman -S base-devel libx11 libxcursor libxi libxkbcommon libxkbcommon-x11 mesa"
    exit 1
fi

# ----- build and copy
say "Building Fares. The first time this takes a few minutes."
cargo build --release --locked -p fares-gui
mkdir -p "$bin" "$data/applications" "$data/icons/hicolor/256x256/apps"
# In one step, because an older one may be running.
cp "${CARGO_TARGET_DIR:-target}/release/fares-gui" "$bin/.fares-gui.new"
mv -f "$bin/.fares-gui.new" "$bin/fares-gui"
cp crates/fares-gui/assets/fares.png "$data/icons/hicolor/256x256/apps/fares.png"
cat > "$data/applications/fares.desktop" <<END
[Desktop Entry]
Type=Application
Name=Fares
Comment=Ring with tools for images and code
Exec="$bin/fares-gui"
Icon=fares
Terminal=false
Categories=Utility;Development;
StartupWMClass=fares
END

# ----- shortcut
keys=org.gnome.settings-daemon.plugins.media-keys
path=/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/fares/
done=no
case "${XDG_CURRENT_DESKTOP:-}" in *GNOME*|*Unity*) gnome=yes ;; *) gnome=no ;; esac
if [ $shortcut = yes ] && [ $gnome = yes ] && gsettings get $keys custom-keybindings >/dev/null 2>&1; then
    list=$(gsettings get $keys custom-keybindings)
    case "$list" in
        *"'$path'"*) ;; # keep the keys chosen before
        *)
            gsettings set $keys.custom-keybinding:$path name 'Fares'
            gsettings set $keys.custom-keybinding:$path binding '<Control><Alt>f'
            case "$list" in
                *"["*"'"*) gsettings set $keys custom-keybindings "${list%]}, '$path']" ;;
                *) gsettings set $keys custom-keybindings "['$path']" ;;
            esac ;;
    esac
    gsettings set $keys.custom-keybinding:$path command "$bin/fares-gui"
    done=yes
fi

say "Fares is installed: $bin/fares-gui"
if [ $done = yes ]; then
    echo "Ctrl+Alt+F opens it. To change that: Settings > Keyboard > Custom Shortcuts > Fares."
else
    echo "To open it with Ctrl+Alt+F, add a custom shortcut in the keyboard settings of your desktop"
    echo "with this command:  $bin/fares-gui"
fi
echo "To remove it again: ./uninstall.sh"
