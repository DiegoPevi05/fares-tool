# fares

Suite of small tools with a shared core, CLI, and radial "Sunflower" GUI.

## Workspace layout

- `crates/fares-core` – shared `Tool` trait + `ToolError`
- `crates/tool-image` – image converter, resizer, and cropper (`ImageConverter`), pure logic
- `crates/tool-video` – reads single frames and cuts videos with the decoders built into Windows, or FFmpeg if it is installed
- `crates/fares-cli`  – CLI binary `fares` (one subcommand per tool)
- `crates/fares-gui`  – `eframe`/`egui` GUI with the radial **FARES** sunflower menu

## Run on Windows

Needs [Rust](https://rustup.rs) and the Visual Studio C++ Build Tools.

```powershell
cargo build --release -p fares-gui
.\target\release\fares-gui.exe
```

The menu opens once, then Fares waits in the background:

- **Ctrl+Alt+F** opens the menu around the mouse, in any program. Press it again, press Esc, or click elsewhere to close it.
- **Hover or click** a category (Image) to open its options. Hover or click the center to go back.
- **Click** a tool to use it. Crop, Resize, Convert and Draw open the image selected in Explorer, or ask for a file.
- **Image > Screenshot** freezes the screen: drag an area, or click for the whole monitor. It opens in the editor, ready to draw on. Nothing is kept until you save it (by default in Pictures\Screenshots).
- **Video > Cut** keeps the part between two handles and saves it as MP4. **Video > Frame** saves the picture being shown. **Video > Convert** writes MP4, MOV, MKV, WebM, AVI, WMV, GIF, MP3 or WAV.
- **Settings** is the center of the main menu.
- **Settings > Shortcut** changes the shortcut to another key combination or a mouse button (middle or side buttons). It is saved in `%APPDATA%\fares\shortcut.txt`.
- **Settings > Quit** stops Fares.

Other ways to start it:

```powershell
fares-gui.exe photo.png               # image menu for one file
fares-gui.exe --tool crop photo.png   # straight to the editor
fares-gui.exe --video cut clip.mp4    # or: --video frame, --video convert
fares-gui.exe --screenshot            # choose an area of the screen
fares-gui.exe --background            # wait for the shortcut, without opening the menu now
fares-gui.exe --settings              # choose the shortcut
```

The editor shows only the image and is used with the mouse:

- **Drag** corners or edges to crop or resize. When cropping, drag on the image to draw a new area.
- **Click a corner** for exact X, Y, width, height, ratio and file format.
- **Draw** adds rectangles, circles and arrows: choose color, width, and border only or filled. Click a shape to move, resize, recolor or delete it (Del). Shift draws squares and circles, Ctrl+Z undoes.
- **Bottom button** saves a new file next to the original, which is never changed. The editor continues with the new file.
- **Enter** asks where to save, with which name and format, then closes the editor.
- **Right-click** to switch tools, **Esc** to close.

The video window works the same way (bottom button, Enter, right-click, Esc), and:

- **Space** or a click on the picture plays with sound; Cut stops at the end handle.
- **Left/Right** go one frame back or forward, with Shift one second.
- **Start and End** can be typed: `12.5`, `1:02.5` or `1:00:00`.
- **Convert** takes the whole video, or the part between the handles. GIFs are at most 640 pixels and 15 frames per second. It needs FFmpeg (see below).
- When cutting, MP4 and MOV files keep their format; MKV and others are encoded again.
- Videos Windows cannot read (Apple ProRes, H.264 4:2:2 and others) need FFmpeg: `winget install Gyan.FFmpeg.Essentials`. Fares finds it by itself and saves those cuts as H.264 MP4.

On Linux only the image editor is available.

To start with Windows, the registry value `Fares` in `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` runs the program with `--background`. It can be turned off in Task Manager > Startup apps.

To add menu options, edit `items` in `crates/fares-gui/src/radial.rs`.

### Explorer right-click menu

`scripts/install-windows-context-menu.ps1` adds **Fares Tools (Sunflower)** to image files, using the release build.
(`scripts/install-windows.sh` is the older variant that runs the Linux build through WSL.)

## Run the CLI

```bash
cargo run -p fares-cli -- image convert photo.png --to jpg
cargo run -p fares-cli -- image resize photo.png --width 800
cargo run -p fares-cli -- image crop photo.png --x 0 --y 0 --width 200 --height 200
```
