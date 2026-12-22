#!/usr/bin/env bash
set -euo pipefail

export PATH="$HOME/.cargo/bin:$PATH"
REG="/mnt/c/WINDOWS/System32/reg.exe"

echo "1/2 Building fares-gui binary..."
cargo build -p fares-gui

WSL_BIN="/home/fares00/documents/projects/fares/target/debug/fares-gui"
CMD_STR="wslg.exe -e bash -lc \"$WSL_BIN '\$(wslpath -u \"%1\")'\""

echo "2/2 Registering 'Fares Tools (Sunflower)' in Windows Explorer Right-Click menu..."
for ext in .png .jpg .jpeg .webp .bmp .gif .tiff; do
    "$REG" add "HKCU\\Software\\Classes\\SystemFileAssociations\\$ext\\shell\\FaresSunflower" /ve /d "Fares Tools (Sunflower)" /f < /dev/null > /dev/null
    "$REG" add "HKCU\\Software\\Classes\\SystemFileAssociations\\$ext\\shell\\FaresSunflower\\command" /ve /d "$CMD_STR" /f < /dev/null > /dev/null
done

"$REG" add "HKCU\\Software\\Classes\\*\\shell\\FaresSunflower" /ve /d "Fares Tools (Sunflower)" /f < /dev/null > /dev/null
"$REG" add "HKCU\\Software\\Classes\\*\\shell\\FaresSunflower\\command" /ve /d "$CMD_STR" /f < /dev/null > /dev/null

echo "✅ Done! Right-click any image in Windows File Explorer and select 'Fares Tools (Sunflower)'."
