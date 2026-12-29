# Builds Fares and its installer for Windows: dist\Fares-Setup-<version>.exe
# Needs NSIS:  winget install NSIS.NSIS

param(
    [string]$Makensis,
    # The program, if it is built already
    [string]$Exe,
    # Another name, to try the installer next to a real installation
    [string]$Name = "Fares"
)

$ErrorActionPreference = "Stop"
$root = (Resolve-Path "$PSScriptRoot\..").ProviderPath

if (-not $Makensis) {
    $places = @((Get-Command makensis -ErrorAction Ignore).Source, "${env:ProgramFiles(x86)}\NSIS\makensis.exe", "$env:ProgramFiles\NSIS\makensis.exe")
    $Makensis = $places | Where-Object { $_ -and (Test-Path -LiteralPath $_) } | Select-Object -First 1
    if (-not $Makensis) { throw "NSIS is missing. Run: winget install NSIS.NSIS" }
}
if (-not (Get-Command $Makensis -ErrorAction Ignore)) { throw "NSIS is not at $Makensis. Run: winget install NSIS.NSIS" }
if (-not $Exe) {
    # In its own folder, because the program in target\release may be running.
    cargo build --release -p fares-gui --manifest-path "$root\Cargo.toml" --target-dir "$root\target\installer"
    if ($LASTEXITCODE) { throw "The build failed." }
    $Exe = "$root\target\installer\release\fares-gui.exe"
}
$version = [regex]::Match((Get-Content -Raw "$root\Cargo.toml"), '(?m)^version = "([\d.]+)"').Groups[1].Value
New-Item -ItemType Directory -Force "$root\dist" | Out-Null
$out = "$root\dist\$($Name -replace ' ', '-')-Setup-$version.exe"
$defines = "/DVERSION=$version", "/DEXE=$((Resolve-Path $Exe).ProviderPath)", "/DOUT=$out", "/DICON=$root\crates\fares-gui\assets\fares.ico"
if ($Name -ne "Fares") { $defines += "/DNAME=$Name", "/DDATA=$($Name.ToLower() -replace ' ', '-')" }
& $Makensis /V2 /WX @defines "$root\installer\fares.nsi"
if ($LASTEXITCODE) { throw "The installer could not be built." }
Get-Item $out
