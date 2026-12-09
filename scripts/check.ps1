$ErrorActionPreference = 'Stop'
# The quality gate: dependency checks, formatting, lints (including function size and complexity limits),
# the 500-line file limit, and all tests. CI runs this same script.
$root = Split-Path $PSScriptRoot -Parent
Push-Location $root
try {
    & "$PSScriptRoot\get-pdfium.ps1"
    & "$PSScriptRoot\check-deps.ps1"

    cargo fmt --check
    if ($LASTEXITCODE -ne 0) { throw 'cargo fmt --check failed; run cargo fmt' }

    cargo clippy --locked --all-targets -- -D warnings
    if ($LASTEXITCODE -ne 0) { throw 'cargo clippy failed' }

    $long = Get-ChildItem src, tests -Recurse -Filter *.rs | Where-Object { (Get-Content $_.FullName).Count -gt 500 }
    if ($long) { throw "Files over 500 lines: $($long.Name -join ', ')" }

    cargo test --locked
    if ($LASTEXITCODE -ne 0) { throw 'cargo test failed' }
    Write-Host 'All checks passed'
} finally {
    Pop-Location
}
