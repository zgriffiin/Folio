$ErrorActionPreference = 'Stop'
# Dependency checks, run by check.ps1:
# 1. cargo-deny: known vulnerabilities in Rust crates, and crates from outside crates.io (deny.toml).
# 2. PDFium age: PDFium reads every PDF the user opens, but no advisory database covers the
#    pinned DLL, so the check fails once the pin falls too far behind the newest release.
$root = Split-Path $PSScriptRoot -Parent

# Pinned cargo-deny release (MIT / Apache-2.0), fetched like PDFium so local runs and CI match.
$denyVersion = '0.22.3'
$denySha256 = '244ce1116e926a0c16dec32fffcaac92f6580c14768c8609c3be6861291d724c'
$denyDir = Join-Path $root 'deps\cargo-deny'
$deny = Join-Path $denyDir 'cargo-deny.exe'
$denyMarker = Join-Path $denyDir '.folio-verified'
$denyVerified = "$denyVersion $denySha256"

# Days the pinned PDFium may trail the newest release. To update PDFium, change $tag and
# $sha256 in get-pdfium.ps1 and the pdfium_<n> feature of pdfium-render in Cargo.toml.
# When pdfium-render has no feature for the new tag yet, keep its newest feature: the engine
# tests in cargo test show whether the newer DLL works with it.
$maxPdfiumLagDays = 60

if (-not ((Test-Path $denyMarker) -and "$(Get-Content $denyMarker -Raw)".Trim() -eq $denyVerified -and (Test-Path $deny))) {
    if (Test-Path $denyDir) { Remove-Item $denyDir -Recurse -Force }
    $name = "cargo-deny-$denyVersion-x86_64-pc-windows-msvc"
    $staging = Join-Path $root 'deps\cargo-deny-download'
    Remove-Item $staging -Recurse -Force -ErrorAction SilentlyContinue
    New-Item -ItemType Directory $staging | Out-Null
    try {
        & curl.exe -fL --retry 3 "https://github.com/EmbarkStudios/cargo-deny/releases/download/$denyVersion/$name.tar.gz" -o "$staging\deny.tar.gz"
        if ($LASTEXITCODE -ne 0) { throw 'cargo-deny download failed' }
        if ((Get-FileHash "$staging\deny.tar.gz" -Algorithm SHA256).Hash.ToLowerInvariant() -ne $denySha256) { throw 'cargo-deny checksum mismatch' }
        # Windows' own tar; a Git tar on PATH misreads drive letters.
        & "$env:SystemRoot\System32\tar.exe" -xzf "$staging\deny.tar.gz" -C $staging "$name/cargo-deny.exe" "$name/LICENSE-MIT"
        if ($LASTEXITCODE -ne 0) { throw 'cargo-deny extraction failed' }
        Move-Item "$staging\$name" $denyDir
        Set-Content $denyMarker $denyVerified
    } finally {
        Remove-Item $staging -Recurse -Force -ErrorAction SilentlyContinue
    }
}

Push-Location $root
try {
    & $deny --locked check advisories sources
    if ($LASTEXITCODE -ne 0) { throw 'cargo deny failed: a dependency has a known problem (details above)' }
} finally {
    Pop-Location
}

$tagLine = Select-String -Path "$PSScriptRoot\get-pdfium.ps1" -Pattern "^\`$tag = '(.+)'$"
if (-not $tagLine) { throw 'Could not read the PDFium tag from get-pdfium.ps1' }
$tag = $tagLine.Matches[0].Groups[1].Value
# A token avoids GitHub's limit on anonymous API requests, which a shared office IP address
# reaches quickly. CI sets GITHUB_TOKEN; locally, a signed-in GitHub CLI gives one.
$token = $env:GITHUB_TOKEN
if (-not $token -and (Get-Command gh -ErrorAction SilentlyContinue)) {
    # The github.com token only, never one for another GitHub host.
    $token = try { gh auth token --hostname github.com 2>$null } catch { $null }
}
$headers = @{}
if ($token) { $headers.Authorization = "Bearer $token" }
$api = 'https://api.github.com/repos/bblanchon/pdfium-binaries/releases'
$pinned = Invoke-RestMethod -Headers $headers "$api/tags/$tag"
$latest = Invoke-RestMethod -Headers $headers "$api/latest"
$lagDays = ([DateTimeOffset]$latest.published_at - [DateTimeOffset]$pinned.published_at).TotalDays
$lag = [math]::Floor($lagDays)
if ($lagDays -gt $maxPdfiumLagDays) {
    throw "PDFium $tag is $lag days older than the newest release, $($latest.tag_name) (limit $maxPdfiumLagDays). Update it to get its security fixes."
}
Write-Host "PDFium $tag is $lag days older than the newest release, $($latest.tag_name) (limit $maxPdfiumLagDays)"
