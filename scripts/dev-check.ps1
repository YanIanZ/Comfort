# Comfort Framework developer quality gate (D6, Windows).
# Runs fmt check, clippy, workspace tests, doc tests, and example builds.
# Fails fast on the first failing stage; every stage reports its exit code.
$ErrorActionPreference = 'Continue'
Set-Location (Join-Path $PSScriptRoot '..')

function Step {
    param([string]$Name, [scriptblock]$Command)
    Write-Host "`n=== $Name ===" -ForegroundColor Cyan
    & $Command
    if ($LASTEXITCODE -eq 0) {
        Write-Host "[PASS] $Name" -ForegroundColor Green
    } else {
        Write-Host "[FAIL] $Name (exit $LASTEXITCODE)" -ForegroundColor Red
        Write-Host "`n=== SUMMARY ===" -ForegroundColor Cyan
        Write-Host "Quality gate failed with exit code $LASTEXITCODE."
        exit $LASTEXITCODE
    }
}

Step 'cargo fmt --check' { cargo fmt --all --check }
Step 'cargo clippy --workspace' { cargo clippy --workspace --all-targets -- -D warnings }
Step 'cargo test --workspace' { cargo test --workspace }
Step 'cargo test --doc' { cargo test --workspace --doc }
Step 'cargo doc' { cargo doc --no-deps }
Step 'examples build' { cargo build --examples }

Write-Host "`n=== SUMMARY ===" -ForegroundColor Cyan
Write-Host 'All quality gates passed.' -ForegroundColor Green
exit 0
