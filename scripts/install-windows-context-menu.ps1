# Adds "Fares Tools (Sunflower)" to the Explorer right-click menu of image files.
# Build first:  cargo build --release -p fares-gui

param(
    [string]$ExePath = "$PSScriptRoot\..\target\release\fares-gui.exe"
)

$ErrorActionPreference = "Stop"

if (-not (Test-Path -LiteralPath $ExePath)) {
    throw "Not found: $ExePath. Run: cargo build --release -p fares-gui"
}
$exe = (Resolve-Path -LiteralPath $ExePath).ProviderPath
$command = "`"$exe`" `"%1`""

foreach ($ext in ".png", ".jpg", ".jpeg", ".webp", ".bmp", ".gif", ".tif", ".tiff") {
    $key = "HKCU:\Software\Classes\SystemFileAssociations\$ext\shell\FaresSunflower"
    New-Item -Path "$key\command" -Force | Out-Null
    Set-ItemProperty -Path $key -Name "(Default)" -Value "Fares Tools (Sunflower)"
    Set-ItemProperty -Path $key -Name "Icon" -Value $exe
    Set-ItemProperty -Path "$key\command" -Name "(Default)" -Value $command
}

Write-Host "Installed. Command: $command"
