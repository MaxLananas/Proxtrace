<# Local, visible preflight and opt-in setup. No service, scheduled task or automatic access grant. #>
[CmdletBinding()]
param(
    [string]$Workspace = (Join-Path $env:USERPROFILE 'ProxtraceWork'),
    [switch]$Build,
    [switch]$InstallBrowser,
    [switch]$Run
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
function Checked([string]$Program, [string[]]$Arguments) {
    & $Program @Arguments
    if ($LASTEXITCODE -ne 0) { throw "$Program failed ($LASTEXITCODE). See the preceding error; no success assumed." }
}
$identity = [Security.Principal.WindowsIdentity]::GetCurrent()
$principal = [Security.Principal.WindowsPrincipal]::new($identity)
$elevated = $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
Write-Host "Proxtrace preflight | elevated token: $elevated"
if ($elevated) { throw 'Use a normal, non-administrator PowerShell. PC endpoints deliberately refuse an elevated server.' }
Push-Location $root
try {
    Write-Host 'Emergency stop: Ctrl-X. PC revoke: Ctrl-R. No access enabled by this script.'
    if ($Build) { Checked 'cargo' @('build', '-p', 'proxtrace-app', '--locked') }
    if ($InstallBrowser) {
        Push-Location (Join-Path $root 'integrations\browser')
        try {
            Checked 'npm.cmd' @('ci', '--ignore-scripts', '--no-audit', '--no-fund')
            Checked 'npx.cmd' @('playwright', 'install', 'chromium')
        } finally { Pop-Location }
    }
    Write-Host 'Setup: /setup | Session dashboard: /dashboard | Evidence summary: /recap'
    if ($Run) {
        $exe = Join-Path $root 'target\debug\proxtrace.exe'
        if (-not (Test-Path $exe)) { throw 'Executable missing. Retry with -Build, or follow docs/PRODUCT-LAB.md.' }
        if (-not (Test-Path $Workspace -PathType Container)) { throw 'Create the chosen shared folder yourself, then retry -Workspace PATH.' }
        Checked $exe @('--workspace', $Workspace)
    }
} finally { Pop-Location }
