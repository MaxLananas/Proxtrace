# Run with Windows PowerShell -STA. Real disposable WinForms provider, not mouse/keyboard simulation.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName System.Drawing
$form = New-Object System.Windows.Forms.Form
$form.Text = 'Proxtrace UIA CI fixture'
$button = New-Object System.Windows.Forms.Button
$button.Text = 'Run action'; $button.AccessibleName = 'Run action'; $button.Top = 10
$status = New-Object System.Windows.Forms.Label
$status.Text = 'Waiting'; $status.Top = 50
$password = New-Object System.Windows.Forms.TextBox
$password.UseSystemPasswordChar = $true; $password.Text = 'px-test-only-password'; $password.Top = 90
$button.Add_Click({ $status.Text = 'Invoked' })
$form.Controls.Add($button); $form.Controls.Add($status); $form.Controls.Add($password)
$temp = Join-Path ([IO.Path]::GetTempPath()) ('proxtrace-uia-ci-' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory $temp | Out-Null
function Worker([string]$Mode, [string]$Target) {
    $script = Get-Content (Join-Path $PSScriptRoot '../../crates/server/src/accessibility.ps1') -Raw
    $script = $script.Replace('__PX_HANDLE__', $form.Handle.ToInt64().ToString()).Replace('__PX_MODE__', $Mode).Replace('__PX_TARGET__', $Target)
    $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($script))
    $out = Join-Path $temp ($Mode + '.json'); $err = Join-Path $temp ($Mode + '.err')
    $process = Start-Process -FilePath (Join-Path $PSHOME 'powershell.exe') -ArgumentList @('-NoProfile','-NonInteractive','-STA','-EncodedCommand',$encoded) -PassThru -RedirectStandardOutput $out -RedirectStandardError $err
    $deadline = [DateTime]::UtcNow.AddSeconds(15)
    while (-not $process.HasExited -and [DateTime]::UtcNow -lt $deadline) { [Windows.Forms.Application]::DoEvents(); Start-Sleep -Milliseconds 10; $process.Refresh() }
    if (-not $process.HasExited) { $process.Kill(); throw 'UIA fixture worker exceeded deadline' }
    $text = Get-Content $out -Raw -Encoding UTF8
    $value = $text | ConvertFrom-Json
    if ($text.Contains('px-test-only-password')) {
        $roles = @($value.elements | Where-Object { $_.name -like '*px-test-only-password*' } | ForEach-Object { $_.role }) -join ','
        throw "Password value leaked from provider roles=$roles; contents withheld from diagnostics"
    }
    if ($value.ok -ne $true) { throw "UIA fixture worker returned failure phase=$($value.phase) type=$($value.inner_type) hresult=$($value.hresult); no success assumed" }
    return $value
}
try {
    $form.Show(); [Windows.Forms.Application]::DoEvents()
    $observation = Worker 'observe' ''
    $target = @($observation.elements | Where-Object { $_.name -eq 'Run action' })
    if ($target.Count -ne 1) { throw 'UIA did not observe the fixture button' }
    if (-not @($observation.elements | Where-Object { $_.redacted -eq $true }).Count) { throw 'UIA password redaction not exercised' }
    Write-Host ('Fixture button class=' + $target[0].class + ' role=' + $target[0].role + ' patterns=' + ($target[0].patterns -join ','))
    $result = Worker 'invoke' ($target[0].runtime_id -join ',')
    [Windows.Forms.Application]::DoEvents()
    if ($status.Text -ne 'Invoked') { throw 'Actual UIA invoke did not change fixture state' }
    if ($result.application_effect_verified -ne $false) { throw 'Worker incorrectly claimed application verification' }
    Write-Host 'UIA real WinForms observation, password omission and invoke readback passed. This is not interactive-user desktop validation.'
} finally { $form.Close(); $form.Dispose(); Remove-Item $temp -Recurse -Force }
