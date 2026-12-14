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
function Worker([string]$Mode, [string]$Target, [switch]$AllowFailure) {
    $script = Get-Content (Join-Path $PSScriptRoot '../../crates/server/src/accessibility.ps1') -Raw
    $script = $script.Replace('__PX_HANDLE__', $rootHandle).Replace('__PX_MODE__', $Mode).Replace('__PX_TARGET__', $Target)
    $encoded = [Convert]::ToBase64String([Text.Encoding]::Unicode.GetBytes($script))
    $out = Join-Path $temp ($Mode + '.json'); $err = Join-Path $temp ($Mode + '.err')
    $process = Start-Process -FilePath (Join-Path $PSHOME 'powershell.exe') -ArgumentList @('-NoProfile','-NonInteractive','-MTA','-EncodedCommand',$encoded) -PassThru -RedirectStandardOutput $out -RedirectStandardError $err
    $deadline = [DateTime]::UtcNow.AddSeconds(15)
    while (-not $process.HasExited -and [DateTime]::UtcNow -lt $deadline) {
        [Windows.Forms.Application]::DoEvents()
        if ($null -ne $wpf) { $wpf.Dispatcher.Invoke([Action]{}, [System.Windows.Threading.DispatcherPriority]::Background) }
        Start-Sleep -Milliseconds 10; $process.Refresh()
    }
    if (-not $process.HasExited) { $process.Kill(); throw 'UIA fixture worker exceeded deadline' }
    $text = Get-Content $out -Raw -Encoding UTF8
    $value = $text | ConvertFrom-Json
    if ($text.Contains('px-test-only-password')) {
        $roles = @($value.elements | Where-Object { $_.name -like '*px-test-only-password*' } | ForEach-Object { $_.role }) -join ','
        throw "Password value leaked from provider roles=$roles; contents withheld from diagnostics"
    }
    if ($value.ok -ne $true -and -not $AllowFailure) { throw "UIA fixture worker returned failure phase=$($value.phase) type=$($value.inner_type) hresult=$($value.hresult); no success assumed" }
    return $value
}
try {
    $form.Show(); [Windows.Forms.Application]::DoEvents()
    $rootHandle = $form.Handle.ToInt64().ToString()
    $observation = Worker 'observe' ''
    $target = @($observation.elements | Where-Object { $_.name -eq 'Run action' })
    if ($target.Count -ne 1) { throw 'UIA did not observe the fixture button' }
    if (-not @($observation.elements | Where-Object { $_.redacted -eq $true }).Count) { throw 'UIA password redaction not exercised' }
    Write-Host ('Fixture button class=' + $target[0].class + ' role=' + $target[0].role + ' patterns=' + ($target[0].patterns -join ','))
    # Legacy WinForms controls may expose no InvokePattern at all. A clean refusal
    # is correct there; do not substitute a click or claim an unsupported action.
    if ($target[0].patterns -contains 'InvokePatternIdentifiers.Pattern') {
        $result = Worker 'invoke' ($target[0].runtime_id -join ',')
        [Windows.Forms.Application]::DoEvents()
        if ($status.Text -ne 'Invoked') { throw 'WinForms UIA invoke did not change fixture state' }
    } else {
        $result = Worker 'invoke' ($target[0].runtime_id -join ',') -AllowFailure
        if ($result.ok -eq $true -or $result.phase -ne 'invoke-pattern' -or $status.Text -ne 'Waiting') { throw 'Legacy unsupported-pattern refusal was not specifically verified' }
        Write-Host 'Legacy WinForms provider has no InvokePattern: refusal verified.'
    }
    Add-Type -AssemblyName PresentationFramework
    $wpf = New-Object System.Windows.Window
    $wpf.Title = 'Proxtrace WPF Invoke fixture'
    $wpf.Width = 400; $wpf.Height = 240
    $wpfPanel = New-Object System.Windows.Controls.StackPanel
    $wpfButton = New-Object System.Windows.Controls.Button
    $wpfButton.Content = 'Invoke supported action'
    [System.Windows.Automation.AutomationProperties]::SetName($wpfButton, 'Invoke supported action')
    $wpfStatus = New-Object System.Windows.Controls.TextBlock
    $wpfStatus.Text = 'Waiting'
    $wpfButton.Add_Click({ $wpfStatus.Text = 'Invoked' })
    $wpfPanel.Children.Add($wpfButton) | Out-Null
    $wpfPanel.Children.Add($wpfStatus) | Out-Null
    $wpf.Content = $wpfPanel
    $wpf.Show(); $wpf.UpdateLayout(); [Windows.Forms.Application]::DoEvents()
    $rootHandle = ([System.Windows.Interop.WindowInteropHelper]::new($wpf)).Handle.ToInt64().ToString()
    $wpfObservation = Worker 'observe' ''
    $wpfTarget = @($wpfObservation.elements | Where-Object { $_.name -eq 'Invoke supported action' -and $_.role -eq 'ControlType.Button' })
    if ($wpfTarget.Count -ne 1) { $shape = @($wpfObservation.elements | ForEach-Object { $_.role + ':' + $_.class + ':redacted=' + $_.redacted + ':nameLength=' + $_.name.Length }) -join ','; throw "WPF UIA button not observed; provider structure=$shape" }
    $result = Worker 'invoke' ($wpfTarget[0].runtime_id -join ',')
    [Windows.Forms.Application]::DoEvents()
    if ($wpfStatus.Text -ne 'Invoked') { throw 'Actual WPF UIA invoke did not change fixture state' }
    if ($result.application_effect_verified -ne $false) { throw 'Worker incorrectly claimed application verification' }
    Write-Host 'UIA real WinForms privacy/unsupported-pattern and WPF invoke readback passed. This is not interactive-user desktop validation.'
} finally { if ($null -ne $wpf) { $wpf.Close() }; $form.Close(); $form.Dispose(); Remove-Item $temp -Recurse -Force }
