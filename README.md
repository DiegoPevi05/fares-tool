# fares

Suite of small tools with a shared core, CLI, and radial "Sunflower" GUI.

## Workspace layout

- `crates/fares-core` – shared `Tool` trait + `ToolError`
- `crates/tool-image` – image converter, resizer, and cropper (`ImageConverter`), pure logic
- `crates/tool-video` – reads single frames and cuts videos with the decoders built into Windows, or FFmpeg if it is installed
- `crates/tool-clipboard` – clipboard history
- `crates/tool-notes` – notes: calculating, drawing with characters, and the files
- `crates/tool-code` – projects, ports in use, and generated values, in Windows and WSL, or in Linux
- `crates/tool-pdf` – writes new PDFs from chosen pages of PDFs and images; pages are drawn with the PDF reader of Windows
- `crates/fares-cli`  – CLI binary `fares` (one subcommand per tool)
- `crates/fares-gui`  – `eframe`/`egui` GUI with the radial **FARES** sunflower menu

## Install on Windows

Run `Fares-Setup-<version>.exe` (Windows 10 or 11, 64 bits). It needs no administrator rights and nothing else installed. Windows warns about an unknown publisher, because the installer is not signed: **More info > Run anyway**. Run a newer one to update; uninstall in Settings > Apps.

To build it, install NSIS (`winget install NSIS.NSIS`) and run `scripts/build-installer.ps1`. The result is in `dist`.

## Install on Linux

Unpack `fares-<version>-linux.zip` and run `./install.sh` in it. It builds Fares with [Rust](https://rustup.rs) for your user, without administrator rights, and says so if something is missing. On GNOME it also sets **Ctrl+Alt+F**; on other desktops, add a shortcut for `~/.local/bin/fares-gui` in the keyboard settings. `./uninstall.sh` removes it.

Works there: the ring, images, projects, ports, generated values and notes. Not yet: video, PDF, clipboard history, screenshots and colors, which are shown as "soon". Nothing stays in the background; the shortcut starts the ring each time.

`python scripts/build-linux-zip.py` makes the zip. The result is in `dist`.

## Build and run on Windows

Needs [Rust](https://rustup.rs) and the Visual Studio C++ Build Tools.

```powershell
cargo build --release -p fares-gui
.\target\release\fares-gui.exe
```

The menu opens once, then Fares waits in the background:

- **Ctrl+Alt+F** opens the menu in the middle of the screen, and a mouse button of your choice opens it around the mouse, in any program. Press it again or click elsewhere to close it. **Esc** goes back one ring, and closes the first one.
- **Click** a category (Image) to open its options. Click the center to go back.
- **Click** a tool to use it. Crop, Resize, Convert and Draw open the image selected in Explorer, or ask for a file.
- **Image > Screenshot** freezes the screen: drag an area, or click for the whole monitor. It opens in the editor, ready to draw on. Nothing is kept until you save it (by default in Pictures\Screenshots).
- **Image > Color** shows the pixels around the mouse. Click copies the color as HEX, Shift+click as RGB.
- **Video > Cut** keeps the part between two handles and saves it as MP4. **Video > Frame** saves the picture being shown. **Video > Convert** writes MP4, MOV, MKV, WebM, AVI, WMV, GIF, MP3 or WAV.
- **PDF > Pages** moves, turns and removes pages. **Merge** joins the PDFs and images selected in Explorer. **Split** saves chosen pages as one PDF or one per page. **To images** writes PNG or JPG.
- **Clipboard** shows the last 5 texts and images that were copied. Click one to copy it again. **See more** opens the whole history.
- **Code > Projects** shows the 5 most recent git repositories of Windows and WSL. Choose one, then open it in a terminal with Neovim, Claude Code or Antigravity (`agy`), or open a plain terminal, its folder or its GitHub page. **See more** lists all, with search.
- **Code > Ports** shows which program uses which port, in Windows and WSL, and stops it after a second click.
- **Code > Generate** copies a new UUID, a password, the Unix time or the date (ISO 8601, UTC).
- **Settings** is the center of the main menu.
- **Back** (the mouse button Mouse4 unless changed) returns to the previous ring. With the menu closed, in any program, it opens the ring used last; a Fares window in use is closed first. The button no longer goes back in browsers, unless you remove or change it.
- **Notes** keeps text in `Documents\Fares Notes`, one `.txt` file each, saved while you type.
- **Settings > Options** chooses which options the first ring shows.
- **Settings > Shortcut** sets a key combination and a mouse button (middle or side buttons) for opening the menu, and others for going back. They are saved in `%APPDATA%\fares\shortcut.txt`.
- **Settings > Quit** stops Fares.

### Without the mouse

- **1 to 6** choose an option of the ring at once: Ctrl+Alt+F, 1, 1 is Image > Crop.
- **Arrows** (or Tab) move and **Enter** chooses. **Esc** or **Backspace** goes back one ring, and closes the first one. The program in use keeps the focus, and these keys only work in the ring while it is open.
- **Settings > Shortcut** adds other keys for moving, such as W A S D or H J K L.
- **F1** lists the keys of any window. **T** opens the ring of tools in the image, video and PDF windows, **Ctrl+S** saves next to the original, **Enter** asks where to save, **Tab** goes through buttons and fields.
- Screenshot and Color: arrows move the cross (Shift faster, Ctrl by one pixel), Space marks the first corner, Enter takes it.

Other ways to start it:

```powershell
fares-gui.exe photo.png               # image menu for one file
fares-gui.exe --tool crop photo.png   # straight to the editor
fares-gui.exe --video cut clip.mp4    # or: --video frame, --video convert
fares-gui.exe --pdf merge a.pdf b.pdf # or: --pdf pages, --pdf split, --pdf images
fares-gui.exe --clipboard             # everything copied lately
fares-gui.exe --screenshot            # choose an area of the screen
fares-gui.exe --color                 # copy the color of a pixel
fares-gui.exe --projects              # all projects
fares-gui.exe --ports                 # ports in use
fares-gui.exe --background            # wait for the shortcut, without opening the menu now
fares-gui.exe --settings              # choose the shortcuts
```

The editor shows only the image and is used with the mouse:

- **Drag** corners or edges to crop or resize. When cropping, drag on the image to draw a new area.
- **Click a corner** for exact X, Y, width, height, ratio and file format.
- **Draw** adds rectangles, circles and arrows: choose color, width, and border only or filled. Click a shape to move, resize, recolor or delete it (Del). Shift draws squares and circles, Ctrl+Z undoes.
- **Bottom button** saves a new file next to the original, which is never changed. The editor continues with the new file.
- **Enter** asks where to save, with which name and format, then closes the editor.
- **Copy path** (top left, or **Y**) copies where the image was saved, ready to paste in code: relative to the project (the repository or added project it is in), or full. Outside of projects it is always the full one. The choice is remembered. **Ctrl+C** copies the relative path of the open image at any time, **Ctrl+Shift+C** the full one. Images in WSL get their Linux path.
- **Right-click** to switch tools, **Esc** to close.

The video window works the same way (bottom button, Enter, right-click, Esc), and:

- **Space** or a click on the picture plays with sound; Cut stops at the end handle.
- **Left/Right** go one frame back or forward, with Shift one second.
- **Start and End** can be typed: `12.5`, `1:02.5` or `1:00:00`.
- **Convert** takes the whole video, or the part between the handles. GIFs are at most 640 pixels and 15 frames per second. It needs FFmpeg (see below).
- When cutting, MP4 and MOV files keep their format; MKV and others are encoded again.
- Videos Windows cannot read (Apple ProRes, H.264 4:2:2 and others) need FFmpeg: `winget install Gyan.FFmpeg.Essentials`. Fares finds it by itself and saves those cuts as H.264 MP4.

The PDF window shows the pages as small pictures:

- **Click** selects, with Shift everything in between, Ctrl+A everything. **Double-click** shows a page large; Left/Right go on from there.
- **Drag** pages (or files, in Merge) to another place. Selected ones move together. **Del** removes, **Ctrl+Z** undoes.
- **Drop** more PDFs or images on the window, or use **+**, to add them.
- Text stays text and pictures keep their quality. Removed pages are not hidden inside the new file. Bookmarks, links and form fields of the remaining pages are kept; digital signatures are no longer valid.
- PDFs protected against changes only work with **To images**. PDFs that need a password cannot be opened yet.

The clipboard history:

- Keeps the last 50 texts and images for up to 7 days, while Fares is running. **Pinned** ones stay until they are removed.
- Is stored in `%LOCALAPPDATA%\fares\clipboard`, encrypted for your Windows user. Nothing leaves the computer.
- Leaves out what password managers mark as private. Text loses its formatting (bold, colors); copied files are not kept.
- **Click** or Enter copies and closes, **Del** removes, **Esc** closes.

Projects and ports:

- Repositories are looked for in your user folder of Windows and your home in WSL, up to 5 folders deep and without hidden ones. **Add folder…** adds any other. The list is in `%LOCALAPPDATA%\fares\projects.txt`.
- The programs start in Windows Terminal, in the place where the project is, so they have to be installed there. The terminal stays open when they end.
- The ring only looks in WSL if it is already running. The window of all projects starts it.
- In WSL, **Stop** asks the program to end. If it does not, the button changes to **Force**. In Windows it always ends at once, so unsaved work in it is lost. Programs of the system and of other users cannot be stopped.
- Generated passwords have 20 characters and are kept out of the clipboard history.

To start with Windows, the registry value `Fares` in `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` runs the program with `--background`. It can be turned off in Task Manager > Startup apps.

To add menu options, edit `items` in `crates/fares-gui/src/radial.rs`.

### Explorer right-click menu

`scripts/install-windows-context-menu.ps1` adds **Fares Tools (Sunflower)** to image files, using the release build.
(`scripts/install-windows.sh` is the older variant that runs the Linux build through WSL.)

## Notes

The list is on the left, and the search looks in the text too. A note is named after its first line, or as you like (F2).

**Calculating:** a line with a sum shows its result, from top to bottom:

```text
hotel = 80 * 3 → 240
food: 25 * 3 → 75
total → 315
total + 18% → 371.7
```

`total` and `average` use the lines above, up to an empty one, and `ans` is the last result. There are also `20% of 50`, `^`, `sqrt round floor ceil abs min max sin cos tan ln log`, `pi` and `e`. `#` starts a comment. Dates and phone numbers are left alone; with `=` at the end a line is always calculated.

**Drawing (Ctrl+D):** drag boxes and arrows with the mouse, or use the arrow keys and Space. They are characters, so any program shows them, best with a font like Consolas:

```text
┌─────────┐         ┌────────┐
│  Login  ├────────►│  Home  │
└─────────┘         └────────┘
```

In the file, a result follows its line after `→`. Fares calculates it again when it opens the note. If another program changed a note in the meantime, both versions are kept. Deleted notes go to the folder `Deleted` inside.

## Run the CLI

```bash
cargo run -p fares-cli -- image convert photo.png --to jpg
cargo run -p fares-cli -- image resize photo.png --width 800
cargo run -p fares-cli -- image crop photo.png --x 0 --y 0 --width 200 --height 200
```
