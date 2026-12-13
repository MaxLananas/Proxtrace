#requires -Version 7
<# Explicit local validation pack. No uploads; no services; no stored grant; no automatic UAC consent. #>
[CmdletBinding()]
param([Parameter(Mandatory=$true)][string]$ReportPath, [switch]$IncludeUia)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
if (-not $IsWindows) { throw 'Run this pack on a real Windows standard-user session.' }
$elevated = ([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if ($elevated) { throw 'This pack needs a standard token. Relaunch PowerShell without administrator.' }
if (-not [IO.Path]::IsPathFullyQualified($ReportPath) -or (Test-Path $ReportPath)) { throw 'Choose a new absolute report path in an existing private directory.' }
$root = (Resolve-Path (Join-Path $PSScriptRoot '../..')).Path
$checks = [Collections.Generic.List[object]]::new()
Push-Location $root
try {
    & pwsh -NoProfile -File ./spec/tools/test-windows.ps1
    $checks.Add(@{name='standard-user-native-and-signed-endpoints'; exit_code=$LASTEXITCODE})
    if ($IncludeUia) {
        Write-Host 'Creating a disposable WinForms fixture for real UIA observation/invoke; not a test of your applications.'
        & powershell.exe -NoProfile -STA -File ./spec/tools/test-uia-windows.ps1
        $checks.Add(@{name='real-disposable-uia-provider'; exit_code=$LASTEXITCODE})
    }
    $report = [ordered]@{schema='proxtrace.local-validation.v1'; at_utc=[DateTime]::UtcNow.ToString('o'); elevated=$elevated; checks=@($checks.ToArray()); manual_still_required=@('multi-monitor/DPI capture and focus races','keyboard/mouse in an interactive application','browser job cancellation on your standard-user desktop','UAC broker is NOT implemented'); privacy='No upload, no user name, titles, arguments, captures or cookies included.'}
    $bytes = [Text.UTF8Encoding]::new($false).GetBytes(($report | ConvertTo-Json -Depth 6))
    $file = [IO.File]::Open($ReportPath, [IO.FileMode]::CreateNew, [IO.FileAccess]::Write)
    try { $file.Write($bytes,0,$bytes.Length); $file.Flush($true) } finally { $file.Dispose() }
    Write-Host 'Local report created exclusively. Read the checks; this is not a claim that all manual desktop tests passed.'
    if (@($checks | Where-Object { $_.exit_code -ne 0 }).Count) { exit 1 }
} finally { Pop-Location }
