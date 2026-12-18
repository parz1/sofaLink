param([int]$PanelPid,[ValidateSet('read','renew','hide','stop','exit','check','updates','updates-live')][string]$Action)
# The harness only addresses the exact packaged window started by check_panel.py.
$ErrorActionPreference='Stop'
[Console]::OutputEncoding=[Text.UTF8Encoding]::new($false)
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
$element=[Windows.Automation.AutomationElement]
$p=Get-Process -Id $PanelPid
if($p.ProcessName -ne 'sofaLink'){throw 'Unexpected process'}
$window=$element::FromHandle($p.MainWindowHandle)
if($window.Current.ProcessId -ne $PanelPid){throw 'Unexpected panel owner'}
function Find-PanelElement([string]$Id) {
    $condition=New-Object Windows.Automation.PropertyCondition($element::AutomationIdProperty,$Id)
    $window.FindFirst([Windows.Automation.TreeScope]::Descendants,$condition)
}
if($Action -in 'updates','updates-live'){
    (Find-PanelElement 'Updates').GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
    $condition=New-Object Windows.Automation.PropertyCondition($element::ProcessIdProperty,$PanelPid)
    $deadline=[DateTime]::UtcNow.AddSeconds(4)
    do {
        Start-Sleep -Milliseconds 100
        $windows=$element::RootElement.FindAll([Windows.Automation.TreeScope]::Children,$condition)
        foreach($window in $windows){
            $version=Find-PanelElement 'Version'
            if($version){break}
        }
    } until ($version -or [DateTime]::UtcNow -ge $deadline)
    if(!$version){throw 'Update window did not open'}
    $query=Find-PanelElement 'Query'
    if(!$query.Current.IsEnabled){throw 'Update check unavailable'}
    $status=Find-PanelElement 'Result'
    if($status.Current.Name){throw 'Unexpected initial query'}
    if($Action -eq 'updates-live'){
        $query.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
        $deadline=[DateTime]::UtcNow.AddSeconds(15)
        do {
            Start-Sleep -Milliseconds 150
        } until (($status.Current.Name -and $query.Current.IsEnabled) -or [DateTime]::UtcNow -ge $deadline)
    }
    @{version=$version.Current.Name;result=$status.Current.Name}|ConvertTo-Json -Compress
    $window.GetCurrentPattern([Windows.Automation.WindowPattern]::Pattern).Close()
    return
}
if($Action -eq 'read'){
    $values=@{}
    foreach($id in 'Headline','Intro','Address','Code','MainAction','Resolution','Fps','Delay','GpuMark','Status'){
        $control=Find-PanelElement $id
        if ($control) {$values[$id]=$control.Current.Name}
    }
    $values|ConvertTo-Json -Compress
} else {
    $id=@{renew='MainAction';hide='Hide';exit='Exit';stop='MainAction';check='Check'}[$Action]
    $control=Find-PanelElement $id
    if(!$control -or !$control.Current.IsEnabled){throw "Unavailable action $Action"}
    $control.GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
}
