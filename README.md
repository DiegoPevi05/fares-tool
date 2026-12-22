# fares

Suite of small tools with a shared core, CLI, and radial "Sunflower" GUI.

## Workspace layout

- `crates/fares-core` – shared `Tool` trait + `ToolError`
- `crates/tool-image` – image converter, resizer, and cropper (`ImageConverter`), pure logic
- `crates/fares-cli`  – CLI binary `fares` (one subcommand per tool)
- `crates/fares-gui`  – `eframe`/`egui` GUI with the radial **FARES** sunflower menu

## Run the GUI (Sunflower Menu)

```bash
cargo run -p fares-gui -- ./tests/data/diego_vertical_video_sc.png
```

- **Right-click** anywhere on the image canvas to open the **FARES** sunflower radial menu at your cursor.
- **Left-click a petal**:
  - **Convert**: Pick target format (`PNG`, `JPG`, `WebP`, `BMP`, `GIF`, `TIFF`) and output filename/path.
  - **Resize**: Set pixel width/height, choose an aspect ratio preset (`Original`, `Free`, `1:1`, `16:9`, `4:3`, `3:2`, `9:16`) or enter a **Custom Ratio** (`W : H`), and save.
  - **Crop**: Drag directly on the image with the left mouse button to select the crop box (with optional aspect ratio lock) and save.

## Windows Explorer Right-Click Integration

Run `scripts/install-windows-context-menu.ps1` in Windows PowerShell to add **"🌻 Open with Fares"** when right-clicking any image file in Windows File Explorer.

## Run the CLI

```bash
cargo run -p fares-cli -- image convert photo.png --to jpg
cargo run -p fares-cli -- image resize photo.png --width 800
cargo run -p fares-cli -- image crop photo.png --x 0 --y 0 --width 200 --height 200
```
