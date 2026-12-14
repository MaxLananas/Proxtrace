#requires -Version 7
<# Build the existing scheduler + local UI as a relocatable Windows component.
   No Python/pip/SQLite setup is needed on the destination machine. #>
[CmdletBinding()]
param()
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
if (-not $IsWindows) { throw 'Build the Windows runtime on Windows.' }
Set-Location (Join-Path $PSScriptRoot '../..')
python -m pip install -r clients/requirements-multi.txt pyinstaller==6.22.3 --disable-pip-version-check
if ($LASTEXITCODE -ne 0) { throw 'Runtime build dependencies failed.' }
python -m PyInstaller --noconfirm --clean --onedir --name proxtrace-multi `
    --distpath target/multi-runtime --workpath target/multi-work --specpath target/multi-spec `
    --paths clients --add-data 'clients/multi-ui.html:.' --add-data 'clients/multi-ui.js:.' `
    --add-data 'clients/proxtrace_agent.py:.' clients/proxtrace_multi_ui.py
if ($LASTEXITCODE -ne 0) { throw 'Multi-agent runtime packaging failed.' }
# Relocate before testing: don't accidentally use dependencies from the source tree.
$testDir = Join-Path $env:RUNNER_TEMP ('proxtrace-runtime-' + [Guid]::NewGuid().ToString('N'))
if (-not $env:RUNNER_TEMP) { $testDir = Join-Path ([IO.Path]::GetTempPath()) ('proxtrace-runtime-' + [Guid]::NewGuid().ToString('N')) }
New-Item -ItemType Directory -Force $testDir | Out-Null
try {
    Copy-Item -Recurse target/multi-runtime/proxtrace-multi/* $testDir
    Push-Location $testDir
    try {
        & ./proxtrace-multi.exe --self-test
        if ($LASTEXITCODE -ne 0) { throw 'Bundled runtime self-test failed.' }
    } finally { Pop-Location }
} finally { Remove-Item -Recurse -Force $testDir }
