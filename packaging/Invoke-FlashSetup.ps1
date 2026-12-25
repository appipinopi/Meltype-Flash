# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 appipinopi
[CmdletBinding()]
param([Parameter(Mandatory=$true)][ValidateSet('Install','Uninstall')][string]$Action)
$ErrorActionPreference = 'Stop'
# 導入・登録解除の本体は設定アプリの隠しコマンド。GUI サブシステムのため
# PowerShell はそのままでは終了を待たないので、Start-Process -Wait で待ち、
# 出力は一時ファイル経由で受け取ってセットアップのログへ流す。
$stdoutPath = Join-Path ([IO.Path]::GetTempPath()) ('meltype-setup-' + [Guid]::NewGuid().ToString('N') + '.out')
$stderrPath = Join-Path ([IO.Path]::GetTempPath()) ('meltype-setup-' + [Guid]::NewGuid().ToString('N') + '.err')
try {
    # A launcher running under PowerShell 7 can pass its module path to 5.1.
    # Load the Windows PowerShell utility module from that host's own directory.
    Import-Module (Join-Path $PSHOME 'Modules/Microsoft.PowerShell.Utility/Microsoft.PowerShell.Utility.psd1') -Force -ErrorAction Stop
    $exe = Join-Path $PSScriptRoot 'meltype-flash.exe'
    $process = Start-Process -FilePath $exe -ArgumentList @('--manage-windows', $Action, '--package', ('"' + $PSScriptRoot + '"')) -Wait -PassThru -WindowStyle Hidden -RedirectStandardOutput $stdoutPath -RedirectStandardError $stderrPath
    foreach ($path in @($stdoutPath, $stderrPath)) {
        if (Test-Path -LiteralPath $path) {
            Get-Content -LiteralPath $path -Encoding UTF8 | ForEach-Object { Write-Host $_ }
        }
    }
    exit $process.ExitCode
} catch {
    Write-Error $_ -ErrorAction Continue
    exit 1
} finally {
    Remove-Item -LiteralPath $stdoutPath, $stderrPath -Force -ErrorAction SilentlyContinue
}
