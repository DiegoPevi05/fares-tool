# Windows Explorer "Open with Fares (Sunflower)" Context Menu Installer

param(
    [string]$ExePath = ""
)

$ErrorActionPreference = "Stop"

$wslLinuxPath = "/home/fares00/documents/projects/fares/target/debug/fares-gui"
# wslg.exe launches Linux GUI apps without opening a black console window on Windows!
$CommandStr = "wslg.exe -e bash -lc `"$wslLinuxPath '`$(wslpath -u '%1')'`""

$Extensions = @(".png", ".jpg", ".jpeg", ".webp", ".bmp", ".gif", ".tiff")

foreach ($ext in $Extensions) {
    $regBase = "HKCU:\Software\Classes\SystemFileAssociations\$ext\shell\FaresSunflower"
    New-Item -Path $regBase -Force | Out-Null
    Set-ItemProperty -Path $regBase -Name "(Default)" -Value "🌻 Fares Tools (Sunflower)"
    New-Item -Path "$regBase\command" -Force | Out-Null
    Set-ItemProperty -Path "$regBase\command" -Name "(Default)" -Value $CommandStr
}

$starBase = "HKCU:\Software\Classes\*\shell\FaresSunflower"
New-Item -Path $starBase -Force | Out-Null
Set-ItemProperty -Path $starBase -Name "(Default)" -Value "🌻 Fares Tools (Sunflower)"
New-Item -Path "$starBase\command" -Force | Out-Null
Set-ItemProperty -Path "$starBase\command" -Name "(Default)" -Value $CommandStr

Write-Host "✅ Installed '🌻 Fares Tools (Sunflower)' into Windows Explorer right-click menu!"
Write-Host "Command configured: $CommandStr"
