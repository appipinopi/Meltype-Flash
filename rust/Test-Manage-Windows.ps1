# SPDX-License-Identifier: GPL-3.0-or-later
# Copyright (C) 2026 appipinopi
# 実物の meltype-flash.exe --manage-windows で Inspect と WhatIf、改竄した
# 配布の拒否を確かめる。IME の登録はしない。ロック・状態・寿命の単体検査は
# rust/settings-app/src/windows_manage.rs の Rust テストにある。
[CmdletBinding()]
param([string]$Binary = '')
$ErrorActionPreference = 'Stop'
if (-not $Binary) {
    $repo = Split-Path $PSScriptRoot
    $candidates = @(
        (Join-Path $repo 'target/release/meltype-flash.exe'),
        (Join-Path $repo 'target/x86_64-pc-windows-msvc/release/meltype-flash.exe'),
        (Join-Path $repo 'target/debug/meltype-flash.exe')
    ) | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf }
    if (-not $candidates) { throw 'meltype-flash.exe not found; build it or pass -Binary.' }
    # 古いビルドを掴まないよう、一番新しいものを使う。
    $Binary = ($candidates | Sort-Object { (Get-Item -LiteralPath $_).LastWriteTime } -Descending | Select-Object -First 1)
}
$Binary = (Resolve-Path -LiteralPath $Binary).Path
function Invoke-Manager([string[]]$Arguments) {
    $stdoutPath = Join-Path ([IO.Path]::GetTempPath()) ('meltype-manage-test-' + [Guid]::NewGuid().ToString('N') + '.out')
    $stderrPath = Join-Path ([IO.Path]::GetTempPath()) ('meltype-manage-test-' + [Guid]::NewGuid().ToString('N') + '.err')
    try {
        # GUI サブシステムのため Start-Process -Wait で終了を待ち、出力を受け取る。
        $process = Start-Process -FilePath $Binary -ArgumentList $Arguments -Wait -PassThru -WindowStyle Hidden -RedirectStandardOutput $stdoutPath -RedirectStandardError $stderrPath
        $output = ''
        foreach ($path in @($stdoutPath, $stderrPath)) {
            if (Test-Path -LiteralPath $path) { $output += (Get-Content -LiteralPath $path -Raw -Encoding UTF8) }
        }
        return @{ ExitCode = $process.ExitCode; Output = $output }
    } finally {
        Remove-Item -LiteralPath $stdoutPath, $stderrPath -Force -ErrorAction SilentlyContinue
    }
}
$fixture = Join-Path ([IO.Path]::GetTempPath()) ('meltype-package-test-' + [Guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $fixture | Out-Null
$manifest = @{}
foreach ($name in @('meltype-flash.exe','meltype-rs.exe','tip/x64/MeltypeTip.dll','tip/x86/MeltypeTip.dll',
    'tip/x64/meltype-tip-worker.exe','tip/x86/meltype-tip-worker.exe')) {
    $path = Join-Path $fixture $name
    New-Item -ItemType Directory -Path (Split-Path -Parent $path) -Force | Out-Null
    [IO.File]::WriteAllText($path, 'controlled fixture: '+$name)
    if ($name.EndsWith('MeltypeTip.dll')) {
        $identityBytes = [IO.File]::ReadAllBytes($path) + ([Guid]'C540BAF6-88B1-5B30-B524-2C8702B034FC').ToByteArray() + ([Guid]'6D01DE9C-8AB3-5CFC-A5C6-10893CDF8762').ToByteArray()
        [IO.File]::WriteAllBytes($path, [byte[]]$identityBytes)
    }
    $manifest[$name] = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant()
}
$manifestPath = Join-Path $fixture 'SHA256SUMS.json'
$manifest | ConvertTo-Json | Set-Content -LiteralPath $manifestPath -Encoding UTF8
$result = Invoke-Manager @('--manage-windows','Inspect','--package',('"' + $fixture + '"'))
if ($result.ExitCode -ne 0 -or $result.Output -notlike '*Package hashes verified*') {
    throw "Inspect failed: $($result.ExitCode) $($result.Output)"
}
$result = Invoke-Manager @('--manage-windows','Install','--package',('"' + $fixture + '"'),'--replace-existing','--what-if')
if ($result.ExitCode -ne 0 -or $result.Output -notlike '*What if:*') {
    throw "Install --what-if failed: $($result.ExitCode) $($result.Output)"
}
function Expect-Rejection([string]$Pattern) {
    $result = Invoke-Manager @('--manage-windows','Inspect','--package',('"' + $fixture + '"'))
    if ($result.ExitCode -eq 0) { throw "Expected rejection: $Pattern" }
    if ($result.Output -notlike $Pattern) { throw "Expected '$Pattern', got: $($result.Output)" }
}
[IO.File]::WriteAllText((Join-Path $fixture 'meltype-rs.exe'), 'tampered')
Expect-Rejection '*SHA256 mismatch*'
$manifest.Remove('meltype-rs.exe')
$manifest | ConvertTo-Json | Set-Content -LiteralPath $manifestPath -Encoding UTF8
Expect-Rejection '*Missing manifest entry*'
$manifest['meltype-rs.exe'] = (Get-FileHash -LiteralPath (Join-Path $fixture 'meltype-rs.exe') -Algorithm SHA256).Hash.ToLowerInvariant()
$manifest['../outside.txt'] = 'bad'
$manifest | ConvertTo-Json | Set-Content -LiteralPath $manifestPath -Encoding UTF8
Expect-Rejection '*Path leaves root*'
Write-Host "PASS: valid hashes, WhatIf, tampering, missing required files, traversal. Binary: $Binary Fixture: $fixture"
