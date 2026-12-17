# One-command verification for Canary Gate on Windows.
# Runs format check, clippy, Rust tests, adapter self-tests, and the offline fixture demo.
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
Push-Location $root
try {
    Write-Host '==> cargo fmt --all -- --check'
    cargo fmt --all -- --check
    if ($LASTEXITCODE -ne 0) { throw 'format check failed' }

    Write-Host '==> cargo clippy --workspace --all-targets -- -D warnings'
    cargo clippy --workspace --all-targets -- -D warnings
    if ($LASTEXITCODE -ne 0) { throw 'clippy failed' }

    Write-Host '==> cargo test --workspace'
    cargo test --workspace
    if ($LASTEXITCODE -ne 0) { throw 'tests failed' }

    Write-Host '==> adapter self-tests (no harness install)'
    node adapters/opencode/test_adapter.mjs
    if ($LASTEXITCODE -ne 0) { throw 'opencode adapter test failed' }
    node adapters/claude-code/test_adapter.mjs
    if ($LASTEXITCODE -ne 0) { throw 'claude-code adapter test failed' }
    node adapters/codex/test_adapter.mjs
    if ($LASTEXITCODE -ne 0) { throw 'codex adapter test failed' }

    Write-Host '==> bundled fixture demo (offline)'
    $demoDir = Join-Path ([System.IO.Path]::GetTempPath()) ('canary-verify-' + [guid]::NewGuid().ToString('N'))
    try {
        cargo run -q -p canary-cli -- --data-dir $demoDir demo-adapters
        if ($LASTEXITCODE -ne 0) { throw 'demo-adapters failed' }
    } finally {
        Remove-Item -Recurse -Force $demoDir -ErrorAction SilentlyContinue
    }

    Write-Host 'All checks passed.'
} finally {
    Pop-Location
}
