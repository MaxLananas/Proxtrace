#requires -Version 7
<#
  Reproducible workspace validation on a real Windows host. No elevation, tunnel,
  pairing credentials or live agent are needed. Fails immediately on any failed command.
  Includes chat, explicit host authority, cancellation, output bounds and emergency revocation.

  From PowerShell 7, with Rust/MSVC + Visual Studio C++ build tools and Windows SDK:
    ./spec/tools/test-windows.ps1

  The full existing suite also contains Unix shell fixtures. It is compiled here;
  platform-independent tests and the new chat integration tests are then executed.
#>
[CmdletBinding()]
param()

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
if (-not $IsWindows) { throw 'Run this script on Windows; it does not emulate Windows.' }
$root = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path

function Invoke-Checked {
    param([string]$Program, [string[]]$Arguments)
    Write-Host "> $Program $($Arguments -join ' ')"
    $output = & $Program @Arguments 2>&1
    $code = $LASTEXITCODE
    Write-Host ($output -join "`n")
    if ($code -ne 0) {
        $diagnostic = (($output | Select-Object -Last 80) -join "`n").Replace('%', '%25').Replace("`r", '%0D').Replace("`n", '%0A')
        Write-Host "::error title=Windows validation failed::$diagnostic"
        throw "$Program failed with exit code $code"
    }
    $summary = (($output | Select-String 'test result:') -join ' ').Replace('%', '%25').Replace("`r", '%0D').Replace("`n", '%0A')
    if ($summary) { Write-Host "::notice title=Windows tests::$summary" }
}

Push-Location $root
$previousFlags = $env:RUSTFLAGS
try {
    # rustup honors rust-toolchain.toml. Do not substitute a different toolchain silently.
    Invoke-Checked -Program 'rustup' -Arguments @('show', 'active-toolchain')
    Invoke-Checked -Program 'rustc' -Arguments @('--version', '--verbose')
    $elevated = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
    Write-Host "::notice title=Windows execution context::Elevated runner token=$elevated. Host endpoint refuses elevated tokens; native controlled-process tests still exercise Windows processes."
    Invoke-Checked -Program 'cargo' -Arguments @('--version')
    $env:RUSTFLAGS = (($previousFlags, '-D warnings') | Where-Object { $_ }) -join ' '
    Invoke-Checked -Program 'cargo' -Arguments @('build', '--workspace', '--all-targets', '--locked')
    Invoke-Checked -Program 'cargo' -Arguments @('test', '--workspace', '--no-run', '--locked')
    Invoke-Checked -Program 'cargo' -Arguments @('test', '-p', 'proxtrace-core', '-p', 'proxtrace-screen', '--locked')
    Invoke-Checked -Program 'cargo' -Arguments @('test', '-p', 'proxtrace-server', '--locked', '--test', 'server', 'chat_signed_roundtrip_replay_tampering_and_pause', '--', '--exact')
    Invoke-Checked -Program 'cargo' -Arguments @('test', '-p', 'proxtrace-server', '--locked', '--lib', 'chat::tests::')
    Invoke-Checked -Program 'cargo' -Arguments @('test', '-p', 'proxtrace-app', '--locked', 'conversation_', '--', '--test-threads=1')

    Invoke-Checked -Program 'cargo' -Arguments @('test', '-p', 'proxtrace-platform', '--locked', '--lib', 'controlled::tests::')
    Invoke-Checked -Program 'cargo' -Arguments @('test', '-p', 'proxtrace-server', '--locked', 'host_')
    Invoke-Checked -Program 'cargo' -Arguments @('test', '-p', 'proxtrace-server', '--locked', '--lib', 'desktop::tests::')
    Invoke-Checked -Program 'cargo' -Arguments @('test', '-p', 'proxtrace-server', '--locked', '--lib', 'mission::tests::')
    Invoke-Checked -Program 'cargo' -Arguments @('test', '-p', 'proxtrace-server', '--locked', '--lib', 'accessibility::tests::')
    foreach ($script in @('try-windows.ps1','test-uia-windows.ps1','validate-user-session.ps1')) {
        $syntaxTokens = $null; $syntaxErrors = $null
        [System.Management.Automation.Language.Parser]::ParseFile((Join-Path $root "spec/tools/$script"), [ref]$syntaxTokens, [ref]$syntaxErrors) | Out-Null
        if ($syntaxErrors.Count -gt 0) { throw "PowerShell syntax errors: $script" }
    }

    $testDir = Join-Path $root 'target/validation'
    New-Item -ItemType Directory -Force $testDir | Out-Null
    $testExe = Join-Path $testDir 'std-tests.exe'
    Invoke-Checked -Program 'rustc' -Arguments @('--edition', '2021', '--test', 'spec/tools/std-tests.rs', '-D', 'warnings', '-o', $testExe)
    Invoke-Checked -Program $testExe -Arguments @('--test-threads=1')
    Write-Host 'Workspace compilation and selected Windows tests passed. Interactive UI, UAC and desktop automation are NOT validated by this script.'
}
finally {
    $env:RUSTFLAGS = $previousFlags
    Pop-Location
}
