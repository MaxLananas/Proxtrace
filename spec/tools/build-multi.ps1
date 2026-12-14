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
$uiHtml = (Resolve-Path clients/multi-ui.html).Path
$uiJs = (Resolve-Path clients/multi-ui.js).Path
$uiCss = (Resolve-Path clients/multi-ui.css).Path
$agentClient = (Resolve-Path clients/proxtrace_agent.py).Path
python -m PyInstaller --noconfirm --clean --onedir --name proxtrace-multi `
    --distpath target/multi-runtime --workpath target/multi-work --specpath target/multi-spec `
    --paths clients --copy-metadata cryptography --copy-metadata blake3 --copy-metadata pyinstaller --add-data "${uiHtml}:." --add-data "${uiJs}:." --add-data "${uiCss}:." `
    --add-data "${agentClient}:." clients/proxtrace_multi_ui.py
if ($LASTEXITCODE -ne 0) { throw 'Multi-agent runtime packaging failed.' }
# Relocate before testing: don't accidentally use dependencies from the source tree.
$pythonLicense = python -c "import sys,pathlib; print(pathlib.Path(sys.base_prefix)/'LICENSE.txt')"
if (-not (Test-Path $pythonLicense)) { throw 'Python distribution license not found.' }
Copy-Item $pythonLicense target/multi-runtime/proxtrace-multi/PYTHON-LICENSE.txt
Copy-Item docs/MULTI-RUNTIME-NOTICES.md target/multi-runtime/proxtrace-multi/THIRD-PARTY-NOTICES.md
$tmpRoot = if ($env:RUNNER_TEMP) { $env:RUNNER_TEMP } else { [IO.Path]::GetTempPath() }
$testDir = Join-Path $tmpRoot ('proxtrace-runtime-' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Force $testDir | Out-Null
try {
    Copy-Item -Recurse target/multi-runtime/proxtrace-multi/* $testDir
    Push-Location $testDir
    try {
        & ./proxtrace-multi.exe --self-test
        if ($LASTEXITCODE -ne 0) { throw 'Bundled runtime self-test failed.' }
    } finally { Pop-Location }
} finally { Remove-Item -Recurse -Force $testDir }
