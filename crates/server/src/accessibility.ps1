# Embedded by the server; only the validated numeric window handle is substituted.
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false)
try {
    Add-Type -AssemblyName UIAutomationClient
    Add-Type -AssemblyName UIAutomationTypes
    $mode = '__PX_MODE__'
    $target = '__PX_TARGET__'
    $root = [System.Windows.Automation.AutomationElement]::FromHandle([IntPtr]::new([long]__PX_HANDLE__))
    if ($null -eq $root) { throw 'window unavailable' }
    $walker = [System.Windows.Automation.TreeWalker]::ControlViewWalker
    $queue = [System.Collections.Generic.Queue[object]]::new()
    $queue.Enqueue(@($root, 0))
    $elements = [System.Collections.Generic.List[object]]::new()
    $scheduled = 1
    $limited = $false
    while ($queue.Count -gt 0) {
        $item = $queue.Dequeue()
        $element = $item[0]
        $depth = [int]$item[1]
        $password = [bool]$element.GetCurrentPropertyValue([System.Windows.Automation.AutomationElement]::IsPasswordProperty)
        $name = '(password element)'
        if (-not $password) {
            $name = [string]$element.GetCurrentPropertyValue([System.Windows.Automation.AutomationElement]::NameProperty)
            if ($name.Length -gt 80) { $name = $name.Substring(0,80) }
        }
        $role = $element.GetCurrentPropertyValue([System.Windows.Automation.AutomationElement]::ControlTypeProperty)
        if ($mode -eq 'invoke' -and (($element.GetRuntimeId() -join ',') -eq $target)) {
            if ($password -or -not [bool]$element.GetCurrentPropertyValue([System.Windows.Automation.AutomationElement]::IsEnabledProperty)) { throw 'protected or disabled element' }
            $pattern = $element.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern)
            if ($null -eq $pattern) { throw 'invoke unsupported' }
            $pattern.Invoke()
            '{"ok":true,"kind":"windows-uia-invoke-v1","application_effect_verified":false,"hint":"Invoke returned; observe again and verify the intended application state."}'
            exit 0
        }
        $patterns = @($element.GetSupportedPatterns() | Select-Object -First 6 | ForEach-Object { $_.ProgrammaticName })
        $elements.Add([ordered]@{name=$name; role=$role.ProgrammaticName; depth=$depth; password=$password; enabled=[bool]$element.GetCurrentPropertyValue([System.Windows.Automation.AutomationElement]::IsEnabledProperty); offscreen=[bool]$element.GetCurrentPropertyValue([System.Windows.Automation.AutomationElement]::IsOffscreenProperty); runtime_id=@($element.GetRuntimeId()); patterns=$patterns})
        if ($depth -ge 6) { $limited = $true; continue }
        $child = $walker.GetFirstChild($element)
        while ($null -ne $child) {
            if ($scheduled -ge 24) { $limited = $true; break }
            $queue.Enqueue(@($child, ($depth+1)))
            $scheduled++
            $child = $walker.GetNextSibling($child)
        }
    }
    if ($mode -eq 'invoke') { throw 'element stale or outside bounded tree' }
    $json = [ordered]@{ok=$true; kind='windows-uia-observation-v1'; task_verified=$false; values_omitted=$true; limited=$limited; elements=@($elements.ToArray())} | ConvertTo-Json -Depth 8 -Compress
    if ([System.Text.Encoding]::UTF8.GetByteCount($json) -gt 12000) { throw 'observation output budget exceeded' }
    $json
} catch {
    # Provider exceptions may contain titles/text: never echo them.
    '{"ok":false,"code":"uia.unavailable","hint":"Use a live accessible window under the same standard-user desktop; retry observation. Protected or blocked providers are not bypassed."}'
    exit 1
}
