"""Packs the source and its installer for Linux: dist/fares-<version>-linux.zip"""

import re
import subprocess
import zipfile
from pathlib import Path

root = Path(__file__).resolve().parent.parent
version = re.search(r'^version = "([\d.]+)"', (root / "Cargo.toml").read_text("utf-8"), re.M)[1]
top = f"fares-{version}"

# Only what git knows or would add, so nothing private or built gets in.
wanted = ["Cargo.toml", "Cargo.lock", "crates"]
listed = subprocess.run(
    ["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard", "--", *wanted],
    cwd=root, check=True, capture_output=True,
).stdout.decode().split("\0")
files = {name: name for name in listed if name and (root / name).is_file()}
files |= {f"installer/linux/{n}": n for n in ("install.sh", "uninstall.sh", "README.txt")}

out = root / "dist" / f"{top}-linux.zip"
out.parent.mkdir(exist_ok=True)
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as z:
    for source, name in sorted(files.items()):
        data = (root / source).read_bytes()
        if b"\0" not in data:
            data = data.replace(b"\r\n", b"\n")
        info = zipfile.ZipInfo(f"{top}/{name}")
        info.compress_type = zipfile.ZIP_DEFLATED
        info.create_system = 3  # Unix, or the permissions are ignored
        info.external_attr = (0o100755 if name.endswith(".sh") else 0o100644) << 16
        z.writestr(info, data)
print(out, out.stat().st_size, "bytes,", len(files), "files")
