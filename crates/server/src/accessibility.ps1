# Embedded by the server; only the validated numeric window handle is substituted.
$ErrorActionPreference = 'Stop'
[Console]::OutputEncoding = New-Object System.Text.UTF8Encoding($false)
try {
    $phase = 'assembly'
    Add-Type -AssemblyName UIAutomationClient
    Add-Type -AssemblyName UIAutomationTypes
    $phase = 'providers'
    $registered = $false
    try {
        Add-Type -AssemblyName UIAutomationClientsideProviders
        [System.Windows.Automation.ClientSettings]::RegisterClientSideProviderAssembly([System.Reflection.AssemblyName]::new('UIAutomationClientsideProviders, Version=4.0.0.0, Culture=neutral, PublicKeyToken=31bf3856ad364e35'))
        $registered = $true
    } catch { } # Optional legacy proxies are unavailable on some modern Windows builds; native providers still apply.
    $mode = '__PX_MODE__'
    $target = '__PX_TARGET__'
    $phase = 'root'
    $root = [System.Windows.Automation.AutomationElement]::FromHandle([IntPtr]::new([long]__PX_HANDLE__))
    if ($null -eq $root) { throw 'window unavailable' }
    $walker = [System.Windows.Automation.TreeWalker]::ControlViewWalker
    $queue = [System.Collections.Generic.Queue[object]]::new()
    $queue.Enqueue(@($root, 0, $false))
    $elements = [System.Collections.Generic.List[object]]::new()
    $scheduled = 1
    $limited = $false
    while ($queue.Count -gt 0) {
        $item = $queue.Dequeue()
        $element = $item[0]
        $depth = [int]$item[1]
        $phase = 'properties'
        $passwordValue = $element.GetCurrentPropertyValue([System.Windows.Automation.AutomationElement]::IsPasswordProperty)
        $password = ($passwordValue -is [bool]) -and ($passwordValue -eq $true)
        $enabledValue = $element.GetCurrentPropertyValue([System.Windows.Automation.AutomationElement]::IsEnabledProperty)
        $enabled = $null; if ($enabledValue -is [bool]) { $enabled = $enabledValue }
        $role = $element.GetCurrentPropertyValue([System.Windows.Automation.AutomationElement]::ControlTypeProperty)
        $class = [string]$element.GetCurrentPropertyValue([System.Windows.Automation.AutomationElement]::ClassNameProperty)
        # Legacy providers may expose an edit's contents as its Name while IsPassword is false.
        # Never trust that flag alone: withhold names for every edit/document control.
        $redacted = [bool]$item[2] -or $password -or ($role -eq [System.Windows.Automation.ControlType]::Edit) -or ($role -eq [System.Windows.Automation.ControlType]::Document) -or ($class -match '(?i)(^Edit$|[.]EDIT[.]|RichEdit|Password)')
        $name = '(editable/protected element; name withheld)'
        if (-not $redacted) {
            $name = [string]$element.GetCurrentPropertyValue([System.Windows.Automation.AutomationElement]::NameProperty)
            if ($name.Length -gt 80) { $name = $name.Substring(0,80) }
        }
        if ($mode -eq 'invoke' -and (($element.GetRuntimeId() -join ',') -eq $target)) {
            if ($redacted -or $enabled -ne $true) { throw 'protected or disabled element' }
            $phase = 'invoke-pattern'
            $pattern = $element.GetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern)
            if ($null -eq $pattern) { throw 'invoke unsupported' }
            $phase = 'invoke-call'
            $pattern.Invoke()
            '{"ok":true,"kind":"windows-uia-invoke-v1","application_effect_verified":false,"hint":"Invoke returned; observe again and verify the intended application state."}'
            exit 0
        }
        $phase = 'patterns'
        $patterns = @($element.GetSupportedPatterns() | Select-Object -First 6 | ForEach-Object { $_.ProgrammaticName })
        $elements.Add([ordered]@{name=$name; role=$role.ProgrammaticName; class=$class.Substring(0,[Math]::Min($class.Length,80)); depth=$depth; password=$password; password_property_supported=($passwordValue -is [bool]); redacted=$redacted; enabled=$enabled; offscreen=[bool]$element.GetCurrentPropertyValue([System.Windows.Automation.AutomationElement]::IsOffscreenProperty); runtime_id=@($element.GetRuntimeId()); patterns=$patterns})
        if ($depth -ge 6) { $limited = $true; continue }
        $phase = 'walk'
        $child = $walker.GetFirstChild($element)
        while ($null -ne $child) {
            if ($scheduled -ge 24) { $limited = $true; break }
            $queue.Enqueue(@($child, ($depth+1), $redacted))
            $scheduled++
            $child = $walker.GetNextSibling($child)
        }
    }
    if ($mode -eq 'invoke') { throw 'element stale or outside bounded tree' }
    $json = [ordered]@{ok=$true; kind='windows-uia-observation-v1'; task_verified=$false; values_omitted=$true; legacy_proxies_registered=$registered; limited=$limited; elements=@($elements.ToArray())} | ConvertTo-Json -Depth 8 -Compress
    if ([System.Text.Encoding]::UTF8.GetByteCount($json) -gt 12000) { throw 'observation output budget exceeded' }
    $json
} catch {
    # Provider exceptions may contain titles/text: never echo them.
    $innerType = ''; if ($null -ne $_.Exception.InnerException) { $innerType = $_.Exception.InnerException.GetType().FullName }
    [ordered]@{ok=$false; code='uia.unavailable'; phase=$phase; error_type=$_.Exception.GetType().FullName; inner_type=$innerType; hresult=$_.Exception.HResult; hint='Use a live accessible window; protected or blocked providers are not bypassed. No raw provider error retained.'} | ConvertTo-Json -Compress
    exit 1
}
