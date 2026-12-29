@echo off
setlocal
set "AGY_BAT_SELF=%~f0"
set "AGY_BAT_MODE=%~1"
powershell.exe -NoProfile -ExecutionPolicy Bypass -Command "$raw = [System.IO.File]::ReadAllText($env:AGY_BAT_SELF, [System.Text.Encoding]::UTF8); $m = '# === ' + 'PS_START ==='; $idx = $raw.IndexOf($m); if ($idx -lt 0) { Write-Error 'Missing PS marker'; exit 1 }; $code = $raw.Substring($idx + $m.Length); & ([scriptblock]::Create($code)) $env:AGY_BAT_MODE"
exit /b %ERRORLEVEL%
# === PS_START ===
param([string]$Mode = '')

[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
[Console]::InputEncoding = [System.Text.Encoding]::UTF8

[Windows.UI.Notifications.ToastNotificationManager, Windows.UI.Notifications, ContentType = WindowsRuntime] | Out-Null
[Windows.Data.Xml.Dom.XmlDocument, Windows.Data.Xml.Dom.XmlDocument, ContentType = WindowsRuntime] | Out-Null

$Approvals = @(
    'cargo test --manifest-path D:\antigravity\agy-notif-bar\Cargo.toml',
    'Stop-Process -Name agy-notif-bar -Force; cargo build --release',
    'Get-ChildItem -Path docs -Filter *.html | Select-Object Name'
)

$Finished = @(
    'Agent finished: 四向贴边 AK/UI 原生落地验收',
    'Agent finished: Direct2D 分层窗口性能优化',
    'Agent finished: 多屏 DPI 自适应与热插拔检查'
)

function Send-AgyToast {
    param(
        [string]$Title,
        [string]$Body,
        [string]$Prefix,
        [switch]$DryRun
    )
    $t1 = [System.Security.SecurityElement]::Escape($Title)
    $t2 = [System.Security.SecurityElement]::Escape($Body)
    $xml = "<toast><visual><binding template='ToastGeneric'><text>$t1</text><text>$t2</text></binding></visual><audio silent='true'/></toast>"
    $doc = New-Object Windows.Data.Xml.Dom.XmlDocument
    $doc.LoadXml($xml)
    $ts = [DateTimeOffset]::UtcNow.ToUnixTimeSeconds()
    $rnd = Get-Random -Minimum 10000 -Maximum 99999
    $tag = "$Prefix-$rnd-$ts"

    if ($DryRun) {
        Write-Host "[DRYRUN OK] $tag | $Title | $Body" -ForegroundColor Cyan
        return $true
    }

    try {
        $n = New-Object Windows.UI.Notifications.ToastNotification $doc
        $n.Tag = $tag
        $mgr = [Windows.UI.Notifications.ToastNotificationManager]::CreateToastNotifier('electron.app.Antigravity')
        $mgr.Show($n)
        Write-Host "[已发送] $tag | $Body" -ForegroundColor Green
        return $true
    } catch {
        Write-Host "[发送失败] $($_.Exception.Message)" -ForegroundColor Red
        return $false
    }
}

function Send-OneApproval([switch]$DryRun) {
    $body = $Approvals | Get-Random
    return (Send-AgyToast -Title '请求您授权：' -Body $body -Prefix 'sim-appr' -DryRun:$DryRun)
}

function Send-OneFinished([switch]$DryRun) {
    $body = $Finished | Get-Random
    return (Send-AgyToast -Title 'Antigravity' -Body $body -Prefix 'sim-fin' -DryRun:$DryRun)
}

function Send-Batch {
    $ok = $true
    $ok = (Send-OneFinished) -and $ok
    Start-Sleep -Milliseconds 700
    $ok = (Send-OneFinished) -and $ok
    Start-Sleep -Milliseconds 700
    $ok = (Send-OneApproval) -and $ok
    return $ok
}

switch ($Mode.ToLowerInvariant()) {
    'approval' { if (Send-OneApproval) { exit 0 } else { exit 1 } }
    'finished' { if (Send-OneFinished) { exit 0 } else { exit 1 } }
    'batch'    { if (Send-Batch)       { exit 0 } else { exit 1 } }
    'dryrun'   {
        [void](Send-OneFinished -DryRun)
        [void](Send-OneApproval -DryRun)
        exit 0
    }
}

while ($true) {
    Write-Host ''
    Write-Host '============================================' -ForegroundColor Yellow
    Write-Host '  agy-notif-bar 测试通知发送工具' -ForegroundColor White
    Write-Host '============================================' -ForegroundColor Yellow
    Write-Host '  [1] 发送 1 条 待审批通知 (CAUTION)'
    Write-Host '  [2] 发送 1 条 已完成通知 (RI)'
    Write-Host '  [3] 连续发送 3 条混合通知 (2 完成 + 1 待审批)'
    Write-Host '  [0] 退出'
    Write-Host ''
    $choice = Read-Host '请选择 [1/2/3/0]'
    switch ($choice.Trim()) {
        '1' { [void](Send-OneApproval) }
        '2' { [void](Send-OneFinished) }
        '3' { [void](Send-Batch) }
        '0' { exit 0 }
        default { Write-Host '无效选项，请输入 1 / 2 / 3 / 0' -ForegroundColor DarkYellow }
    }
}
