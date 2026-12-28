$ErrorActionPreference = 'Stop'
# Writes target\THIRD-PARTY-LICENSES.txt: the licenses of PDFium and the libraries inside it, and of
# the crates and fonts in folio.exe. Most of them must go with every copy of Folio, so the setup and
# the zip both carry this file. build-installer.ps1 runs it.
# Needs deps\pdfium from scripts/get-pdfium.ps1.
$root = Split-Path $PSScriptRoot -Parent
Set-Location $root

# Some license texts are not UTF-8 (FreeType's), and would lose characters if read as UTF-8.
function Read-License($file) {
    $text = try { [IO.File]::ReadAllText($file.FullName, (New-Object Text.UTF8Encoding $false, $true)) }
        catch { [IO.File]::ReadAllText($file.FullName, [Text.Encoding]::GetEncoding(1252)) }
    if (-not $text.Trim()) { throw "$($file.Name) is empty" }
    "--- $($file.Name)`r`n`r`n$($text -replace '\r?\n', "`r`n")`r`n"
}

# PDFium and the libraries inside pdfium.dll: one file each, from the pinned download.
$pdfiumLicenses = 'deps\pdfium\licenses'
if (-not (Test-Path "$pdfiumLicenses\pdfium.txt")) {
    throw "$pdfiumLicenses is missing. Delete deps\pdfium, then run scripts/get-pdfium.ps1"
}
$pdfium = foreach ($file in Get-ChildItem $pdfiumLicenses -File) {
    "$('=' * 80)`r`nPDFium (pdfium.dll)`r`n`r`n$(Read-License $file)"
}

# The crates and fonts in folio.exe.
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { "$env:USERPROFILE\.cargo" }
# Texts for packages that name their license but do not contain it, by package or license name.
$standard = [ordered]@{
    # From the same repository and copyright holder.
    'alloc-stdlib' = "$cargoHome\registry\src\*\alloc-no-stdlib-*\LICENSE"
    'Apache-2.0' = "$(rustc --print sysroot)\share\doc\rust\licenses\Apache-2.0.txt"
    'BSL-1.0' = "$cargoHome\registry\src\*\error-code-*\LICENSE"
}
$crates = @(cargo tree --locked --target x86_64-pc-windows-msvc --edges normal --prefix none --no-dedupe --format '{p}|{l}|{r}' |
    Sort-Object -Unique | Where-Object { $_ -notlike 'folio *' })
if ($LASTEXITCODE -or -not $crates) { throw 'cargo tree failed' }
$texts = foreach ($crate in @('Rust-standard-library|MIT OR Apache-2.0|https://github.com/rust-lang/rust') + $crates) {
    $package, $license, $source = $crate -split '\|'
    $files = @(); $authors = ''
    if ($package -match '^(\S+) v(\S+)') {
        $folder = Get-Item "$cargoHome\registry\src\*\$($Matches[1])-$($Matches[2])" | Select-Object -First 1
        if (-not $folder) { throw "The source of $package is missing" }
        $files = @(Get-ChildItem $folder -Recurse -File | Where-Object {
            $_.Extension -ne '.rs' -and ($_.Name -match 'licen[sc]e|copying|copyright|notice' -or ($_.Directory.Name -eq 'fonts' -and $_.Extension -eq '.txt')) })
        if ((Get-Content "$folder\Cargo.toml" -Raw -Encoding UTF8) -match '(?s)\nauthors = \[(.*?)\]') {
            $authors = "`r`nAuthors: " + ($Matches[1] -replace '["\r\n]' -replace ',\s*$').Trim()
        }
    }
    # Some packages contain no license text, or only a line that points to it.
    if (-not ($files | Select-String -Pattern 'as[ -]is|without warrant' -List)) {
        $id = $standard.Keys | Where-Object { "$package $license".Contains($_) } | Select-Object -First 1
        if (-not $id) { throw "$package has no license text" }
        $text = Get-Item $standard[$id] | Select-Object -First 1
        if (-not $text) { throw "The text of $id is missing" }
        $files += $text
    }
    "$('=' * 80)`r`n$package`r`nLicense: $license$authors`r`n$source`r`n"
    foreach ($file in $files) { Read-License $file }
}

# AccessKit's crates contain code from Chromium, and none of them includes its license.
$chromium = "$('=' * 80)`r`nCode from Chromium in the accesskit crates`r`nhttps://github.com/AccessKit/accesskit`r`n`r`n" +
    (Read-License (Get-Item installer\accesskit-LICENSE.chromium))

# Two crates contain names from specifications of the W3C, whose license is only in their source.
$w3c = "$('=' * 80)`r`nNames from specifications of the W3C in the winit and cursor-icon crates`r`n`r`n" +
    (Read-License (Get-Item installer\w3c-LICENSE.txt))

# FreeType and libjpeg-turbo ask for their sentence in the documentation of a program that uses them.
$intro = @(
    'Folio contains the software and fonts below: PDFium and the libraries inside it in pdfium.dll, and'
    'the Rust standard library, Rust crates and fonts in folio.exe. Where a Rust package offers a choice'
    'of licenses, Folio uses it under Apache-2.0, or else the license whose text is below.'
    ''
    'Portions of this software are copyright (c) The FreeType Project (www.freetype.org). All rights reserved.'
    'This software is based in part on the work of the Independent JPEG Group.'
) -join "`r`n"
New-Item -ItemType Directory target -Force | Out-Null
[IO.File]::WriteAllText("$root\target\THIRD-PARTY-LICENSES.txt", "$intro`r`n`r`n" + ((@($pdfium) + @($texts) + $chromium + $w3c) -join "`r`n"))
Write-Host "Wrote $root\target\THIRD-PARTY-LICENSES.txt"
