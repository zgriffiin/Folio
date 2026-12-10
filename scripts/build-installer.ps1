$ErrorActionPreference = 'Stop'
# Builds the Folio setup wizard: a release build of folio.exe plus pdfium.dll, packed by
# Inno Setup 6 from installer/folio.iss into target\installer\Folio-setup-<version>.exe.
# Needs Inno Setup 6: winget install --id JRSoftware.InnoSetup --scope user
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root

$iscc = (Get-Command iscc -ErrorAction SilentlyContinue).Source
if (-not $iscc) {
    $iscc = @("$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe", "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe") |
        Where-Object { Test-Path $_ } | Select-Object -First 1
}
if (-not $iscc) { throw 'Inno Setup 6 is not installed. Run: winget install --id JRSoftware.InnoSetup --scope user' }
if (-not (Test-Path 'deps\pdfium\bin\pdfium.dll')) { throw 'pdfium.dll is missing. Run: powershell -NoProfile -File scripts/get-pdfium.ps1' }

cargo build --release
if ($LASTEXITCODE) { throw 'cargo build --release failed' }

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
& $iscc /Qp "/DAppVersion=$version" installer\folio.iss
if ($LASTEXITCODE) { throw 'Inno Setup could not build the installer' }
Write-Host "Wrote $root\target\installer\Folio-setup-$version.exe"
