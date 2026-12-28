$ErrorActionPreference = 'Stop'
# Pinned PDFium build from bblanchon/pdfium-binaries (BSD-3-Clause / Apache-2.0).
# The tag must match the pdfium_<n> feature of pdfium-render in Cargo.toml (see the
# exception in scripts/check-deps.ps1).
# This is the build without V8, so PDF JavaScript never runs.
$tag = 'chromium/8179'
$asset = 'pdfium-win-x64.tgz'
$sha256 = '836a77c9053f624839c66010cddea7b675628a36b8831d2330178bb169d241b6'
$root = Split-Path $PSScriptRoot -Parent
$target = Join-Path $root 'deps\pdfium'
$marker = Join-Path $target '.folio-verified'
$verified = "$tag $sha256"

if ((Test-Path $marker) -and "$(Get-Content $marker -Raw)".Trim() -eq $verified -and (Test-Path "$target\bin\pdfium.dll") -and (Test-Path "$target\licenses\pdfium.txt")) {
    Write-Host "Verified PDFium $tag already present"; exit 0
}
if (Test-Path $target) { throw "$target is not a complete copy of the pinned release (a copy from before the licenses were added lacks its licenses folder); delete it, then run this script again" }

# In CI, a token avoids GitHub's limit on anonymous API requests.
$headers = @{}
if ($env:GITHUB_TOKEN) { $headers.Authorization = "Bearer $env:GITHUB_TOKEN" }
$release = Invoke-RestMethod -Headers $headers "https://api.github.com/repos/bblanchon/pdfium-binaries/releases/tags/$tag"
if ($release.draft -or $release.prerelease -or
    [DateTimeOffset]::UtcNow - [DateTimeOffset]$release.published_at -lt [TimeSpan]::FromHours(48)) {
    throw 'PDFium release is unverified or less than 48 hours old'
}
$entry = $release.assets.Where({ $_.name -eq $asset })[0]
if (-not $entry -or $entry.digest -ne "sha256:$sha256") { throw "Release asset $asset is missing or changed" }

# Windows' own tar; a Git tar on PATH misreads drive letters.
$tar = "$env:SystemRoot\System32\tar.exe"
$staging = Join-Path $root 'deps\pdfium-download'
Remove-Item $staging -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory $staging | Out-Null
try {
    & curl.exe -fL --retry 3 "https://github.com/bblanchon/pdfium-binaries/releases/download/$tag/$asset" -o "$staging\$asset"
    if ($LASTEXITCODE -ne 0) { throw "$asset download failed" }
    if ((Get-FileHash "$staging\$asset" -Algorithm SHA256).Hash.ToLowerInvariant() -ne $sha256) { throw "$asset checksum mismatch" }
    New-Item -ItemType Directory "$staging\out" | Out-Null
    & $tar -xzf "$staging\$asset" -C "$staging\out" bin/pdfium.dll LICENSE licenses
    if ($LASTEXITCODE -ne 0) { throw 'Extraction failed' }
    Move-Item "$staging\out" $target
    Set-Content $marker $verified
} finally {
    Remove-Item $staging -Recurse -Force -ErrorAction SilentlyContinue
}
Write-Host "Fetched PDFium $tag (released $($release.published_at)); SHA-256 verified: $sha256"
