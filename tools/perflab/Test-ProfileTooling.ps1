# SPDX-License-Identifier: GPL-3.0-or-later
# Exercises the user-facing entry point with inert synthetic files only.
$ErrorActionPreference = 'Stop'
$helper = Join-Path $PSScriptRoot 'Invoke-PerfProfile.ps1'
$temp = (Resolve-Path -LiteralPath ([IO.Path]::GetTempPath())).Path.TrimEnd('\')
$leaf = 'perflab-synthetic-' + [Guid]::NewGuid().ToString('N')
$scratch = Join-Path $temp $leaf
if (Test-Path -LiteralPath $scratch) { throw 'Unexpected scratch collision' }
$null = New-Item -ItemType Directory -Path $scratch
function Require-Failure([scriptblock]$Run,[string]$Fragment) {
    try { & $Run | Out-Null } catch {
        if ($_.Exception.Message -like "*$Fragment*") { return }
        throw
    }
    throw "Expected a preflight error: $Fragment"
}
try {
    $profile = Join-Path $scratch 'profile'
    $template = Join-Path $scratch 'template.ini'
    $candidate = Join-Path $scratch 'synthetic.exe'
    [IO.File]::WriteAllText($template,"[picture]"+[Environment]::NewLine+"detail = default")
    [IO.File]::WriteAllText($candidate,'Inert synthetic file; Check never runs it.')
    $hash = (Get-FileHash -LiteralPath $candidate -Algorithm SHA256).Hash
    & $helper -Mode Prepare -ProfileRoot $profile -SettingsTemplate $template -TitleKey 'example'
    $ini = Join-Path $profile 'data\example\settings.ini'
    if ((Get-FileHash -LiteralPath $ini).Hash -ne (Get-FileHash -LiteralPath $template).Hash) { throw 'Template differs.' }
    [IO.File]::AppendAllText($ini,[Environment]::NewLine+'detail_override = user-edit')
    $edited = (Get-FileHash -LiteralPath $ini).Hash
    Require-Failure { & $helper -Mode Prepare -ProfileRoot $profile } 'Profile already exists'
    $plain = @(& $helper -ProfileRoot $profile -RunnerPath $candidate -RunnerSha256 $hash)
    if (!$plain.Contains('Check only: no files or process created.')) { throw 'Check did not complete.' }
    if ((Get-FileHash -LiteralPath $ini).Hash -ne $edited) { throw 'Check rewrote editable settings.' }
    if (@(Get-ChildItem -LiteralPath $profile -Recurse -File -Force).Count -ne 1) { throw 'Check created unexpected files.' }

    $mods = Join-Path $scratch 'mods-fixture'
    $null = New-Item -ItemType Directory -Path $mods
    $module = Join-Path $mods 'fixture.dll'
    [IO.File]::WriteAllText($module,'Inert fixture, not a DLL.')
    $manifest = Join-Path $scratch 'local-manifest.json'
    @{ 'fixture.dll' = (Get-FileHash -LiteralPath $module).Hash } |
        ConvertTo-Json | Set-Content -LiteralPath $manifest -Encoding utf8
    $runParams = @{ProfileRoot=$profile;RunnerPath=$candidate;RunnerSha256=$hash;ModsDirectory=$mods;ModsManifest=$manifest}
    $positive = @(& $helper @runParams)
    if (!$positive[0].Contains('1 explicitly listed')) { throw 'Expected one explicitly verified synthetic module.' }
    [IO.File]::WriteAllText((Join-Path $mods 'unlisted.asi'),'Wrong file')
    Require-Failure { & $helper @runParams } 'unlisted native module'
    [IO.File]::WriteAllText($module,'Modified fixture')
    Require-Failure { & $helper @runParams } 'caller-supplied SHA-256'
    Require-Failure { & $helper -ProfileRoot (Join-Path $PSScriptRoot 'not-a-profile') } 'outside the checkout'
    'Synthetic checks passed; no executable was run.'
} finally {
    $resolved = (Resolve-Path -LiteralPath $scratch).Path
    if ((Split-Path -Parent $resolved) -eq $temp -and (Split-Path -Leaf $resolved) -eq $leaf -and
        !((Get-Item -LiteralPath $resolved).Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        Remove-Item -LiteralPath $resolved -Recurse
    } else { throw 'Refusing to clean anything outside the dedicated scratch directory.' }
}
