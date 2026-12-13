#requires -Version 7
<#
  Reproducible baseline validation on a real Windows host. No elevation, tunnel,
  pairing credentials or live agent are needed. Fails immediately on any failed command.
  This validates the existing chat branch, NOT an extended PC-access implementation.

  From PowerShell 7, with Rust/MSVC + Visual Studio C++ build tools and Windows SDK:
    ./spec/tools/test-windows.ps1

  The full existing suite also contains Unix shell fixtures. It is compiled here;
  platform-independent tests and the new chat integration tests are then executed.
#>
[CmdletBinding()]
param()

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if (-not $IsWindows) { throw 'Run this script on Windows; it does not emulate Windows.' }
$root = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path

function Invoke-Checked {
    param([string]$Program, [string[]]$Arguments)
    Write-Host "> $Program $($Arguments -join ' ')"
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Program failed with exit code $LASTEXITCODE" }
}

Push-Location $root
$previousFlags = $env:RUSTFLAGS
try {
    # rustup honors rust-toolchain.toml. Do not substitute a different toolchain silently.
    Invoke-Checked -Program 'rustup' -Arguments @('show', 'active-toolchain')
    Invoke-Checked -Program 'rustc' -Arguments @('--version', '--verbose')
    Invoke-Checked -Program 'cargo' -Arguments @('--version')
    $env:RUSTFLAGS = (($previousFlags, '-D warnings') | Where-Object { $_ }) -join ' '
    Invoke-Checked -Program 'cargo' -Arguments @('build', '--workspace', '--all-targets', '--locked')
    Invoke-Checked -Program 'cargo' -Arguments @('test', '--workspace', '--no-run', '--locked')
    Invoke-Checked -Program 'cargo' -Arguments @('test', '-p', 'proxtrace-core', '-p', 'proxtrace-screen', '--locked')
    Invoke-Checked -Program 'cargo' -Arguments @('test', '-p', 'proxtrace-server', '--locked', '--test', 'server', 'chat_signed_roundtrip_replay_tampering_and_pause', '--', '--exact')
    Invoke-Checked -Program 'cargo' -Arguments @('test', '-p', 'proxtrace-server', '--locked', '--lib', 'chat::tests::')
    Invoke-Checked -Program 'cargo' -Arguments @('test', '-p', 'proxtrace-app', '--locked', 'conversation_', '--', '--test-threads=1')

    $testDir = Join-Path $root 'target/validation'
    New-Item -ItemType Directory -Force $testDir | Out-Null
    $testExe = Join-Path $testDir 'std-tests.exe'
    Invoke-Checked -Program 'rustc' -Arguments @('--edition', '2021', '--test', 'spec/tools/std-tests.rs', '-D', 'warnings', '-o', $testExe)
    Invoke-Checked -Program $testExe -Arguments @('--test-threads=1')
    Write-Host 'Baseline compilation and selected Windows tests passed. Interactive UI, UAC and desktop automation are NOT validated by this script.'
}
finally {
    $env:RUSTFLAGS = $previousFlags
    Pop-Location
}
