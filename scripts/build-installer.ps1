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

# SHA256SUMS.txt.minisig: "Update now" trusts the checksums only when this signature, made with the
# publisher's secret key, matches the public key built into Folio (installer\release-key.pub).
# Checked before the build, so a missing tool or key costs no build.
$minisign = (Get-Command minisign -ErrorAction SilentlyContinue).Source
if (-not $minisign) { throw 'minisign is not installed. Run: winget install jedisct1.minisign' }
$secretKey = if ($env:FOLIO_RELEASE_KEY) { $env:FOLIO_RELEASE_KEY } else { "$env:USERPROFILE\.minisign\folio-release.key" }
if (-not (Test-Path $secretKey)) {
    throw "The release key is missing: $secretKey. Restore it from your backup, or set FOLIO_RELEASE_KEY to its path."
}

cargo build --release
if ($LASTEXITCODE) { throw 'cargo build --release failed' }

& "$PSScriptRoot\third-party-licenses.ps1"

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"' | Select-Object -First 1).Matches[0].Groups[1].Value
& $iscc /Qp "/DAppVersion=$version" installer\folio.iss
if ($LASTEXITCODE) { throw 'Inno Setup could not build the installer' }
Write-Host "Wrote $root\target\installer\Folio-setup-$version.exe"

# SHA256SUMS.txt: "Update now" in Folio checks the downloaded setup against it, so attach it to the
# release next to the setup. Lines read "<lowercase hex>  <file name>". The zip is listed when it is
# in the same folder (Folio-<version>-windows-x64.zip).
$out = "$root\target\installer"
$files = @("Folio-setup-$version.exe", "Folio-$version-windows-x64.zip") | Where-Object { Test-Path "$out\$_" }
$lines = $files | ForEach-Object { '{0}  {1}' -f (Get-FileHash "$out\$_" -Algorithm SHA256).Hash.ToLowerInvariant(), $_ }
[System.IO.File]::WriteAllText("$out\SHA256SUMS.txt", (($lines -join "`n") + "`n"), (New-Object System.Text.UTF8Encoding $false))
Write-Host "Wrote $out\SHA256SUMS.txt for: $($files -join ', ')"

# The signature goes under the name Folio downloads; minisign 2 would name it .minisig2.
$signature = "$out\SHA256SUMS.txt.minisig"
Remove-Item $signature -ErrorAction SilentlyContinue
& $minisign -S -s $secretKey -m "$out\SHA256SUMS.txt" -x $signature
if ($LASTEXITCODE) { throw 'minisign could not sign SHA256SUMS.txt' }
# -H refuses the old signature format, as Folio does.
& $minisign -V -H -p "$root\installer\release-key.pub" -m "$out\SHA256SUMS.txt" -x $signature
if ($LASTEXITCODE) { throw "The signature does not match installer\release-key.pub. Sign with the secret key that belongs to it and try again." }
Write-Host "Wrote $out\SHA256SUMS.txt.minisig. Attach SHA256SUMS.txt and SHA256SUMS.txt.minisig to the release next to the setup."
