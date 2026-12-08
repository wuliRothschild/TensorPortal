#Requires -RunAsAdministrator
param(
    [Parameter(Mandatory=$true)]
    [ValidateSet('enable', 'disable')]
    [string]$Action,

    [Parameter(Mandatory=$true)]
    [string]$ExePath,

    [string]$TaskFolder = 'TensorPortal',
    [string]$TaskName = 'autostart',
    [string]$UserId = ''
)
$ErrorActionPreference = 'Stop'

$folderNorm = $TaskFolder.Trim('\')
$fullTaskName = "$folderNorm\$TaskName"
$taskPath = "\$folderNorm\"
$workDir = Split-Path -Path $ExePath -Parent

if ($Action -eq 'enable') {
    if (-not (Test-Path -LiteralPath $ExePath)) {
        throw "未找到程序文件: $ExePath"
    }
    $targetUser = if ([string]::IsNullOrWhiteSpace($UserId)) {
        [System.Security.Principal.WindowsIdentity]::GetCurrent().Name
    } else {
        $UserId
    }

    $taskAction = New-ScheduledTaskAction -Execute $ExePath -WorkingDirectory $workDir
    $trigger = New-ScheduledTaskTrigger -AtLogOn -User $targetUser
    $settings = New-ScheduledTaskSettingsSet -ExecutionTimeLimit ([TimeSpan]::Zero) -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -MultipleInstances IgnoreNew
    $principal = New-ScheduledTaskPrincipal -UserId $targetUser -LogonType Interactive -RunLevel Limited

    Register-ScheduledTask -TaskPath $taskPath -TaskName $TaskName -Action $taskAction -Trigger $trigger -Settings $settings -Principal $principal -Force | Out-Null

    # Grant built-in local users read access so non-elevated TensorPortal can inspect task status cleanly
    $svc = New-Object -ComObject Schedule.Service
    $svc.Connect()
    $folderObj = $svc.GetFolder($taskPath.TrimEnd('\'))
    $comTask = $folderObj.GetTask($TaskName)
    $sd = $comTask.GetSecurityDescriptor(7)
    $ace = '(A;;GR;;;BU)'
    if ($sd -notmatch [regex]::Escape($ace)) {
        $comTask.SetSecurityDescriptor($sd + $ace, 0)
    }

    # Remove legacy llama-swap tray task if still registered
    $legacy = Get-ScheduledTask -TaskPath '\llama-swap\' -TaskName 'tray' -ErrorAction SilentlyContinue
    if ($null -ne $legacy) {
        Unregister-ScheduledTask -TaskPath '\llama-swap\' -TaskName 'tray' -Confirm:$false -ErrorAction SilentlyContinue
    }

    schtasks /Query /TN "$fullTaskName" /XML | Out-Null
    if ($LASTEXITCODE -ne 0) {
        throw "计划任务校验失败: $fullTaskName (exit $LASTEXITCODE)"
    }
}
elseif ($Action -eq 'disable') {
    $existing = Get-ScheduledTask -TaskPath $taskPath -TaskName $TaskName -ErrorAction SilentlyContinue
    if ($null -ne $existing) {
        Unregister-ScheduledTask -TaskPath $taskPath -TaskName $TaskName -Confirm:$false
    }
}
exit 0
