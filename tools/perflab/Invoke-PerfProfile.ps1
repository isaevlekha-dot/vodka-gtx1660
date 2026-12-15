# SPDX-License-Identifier: GPL-3.0-or-later
[CmdletBinding()]
param(
    [ValidateSet('Prepare','Check','Launch')][string]$Mode = 'Check',
    [Parameter(Mandatory)][string]$ProfileRoot,
    [string]$RunnerPath,
    [string]$RunnerSha256,
    [string[]]$RunnerArguments = @(),
    [string]$SettingsTemplate,
    [string]$TitleKey,
    [string]$ModsDirectory,
    [string]$ModsManifest,
    [switch]$TraceTitleIntervals,
    [switch]$IsolateNativeState
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
if ($PSVersionTable.PSVersion.Major -lt 7 -or !$IsWindows) {
    throw 'Run this helper on Windows with PowerShell 7 or newer.'
}
function LocalPath([string]$Value) {
    if (!$Value -or ![IO.Path]::IsPathFullyQualified($Value)) { throw 'Use an absolute local path.' }
    $path = [IO.Path]::GetFullPath($Value)
    if ($path -notmatch '^[A-Za-z]:\\' -or
        [IO.DriveInfo]::new([IO.Path]::GetPathRoot($path)).DriveType -notin
        @([IO.DriveType]::Fixed,[IO.DriveType]::Removable)) {
        throw 'Only local filesystem paths are accepted.'
    }
    $path
}
function Within([string]$Path,[string]$Tree) {
    $Path -eq $Tree -or $Path.StartsWith($Tree.TrimEnd('\')+'\',[StringComparison]::OrdinalIgnoreCase)
}
function NoLinks([string]$Path) {
    for ($part = $Path; $part; $part = Split-Path -Parent $part) {
        $item = Get-Item -LiteralPath $part -Force -ErrorAction SilentlyContinue
        if ($null -ne $item -and ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
            throw 'A junction or symlink is not accepted.'
        }
        if ($part -eq [IO.Path]::GetPathRoot($part)) { break }
    }
}
function Folder([string]$Path) {
    NoLinks $Path
    if (!(Test-Path -LiteralPath $Path -PathType Container)) { throw 'Required folder is missing.' }
}
function File([string]$Path) {
    NoLinks $Path
    if (!(Test-Path -LiteralPath $Path -PathType Leaf)) { throw 'Required file is missing.' }
}
function FileHash([string]$Path,[string]$Expected) {
    File $Path
    if ($Expected -notmatch '^[0-9A-Fa-f]{64}$' -or
        (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash -ne $Expected) {
        throw 'A local file did not match its caller-supplied SHA-256.'
    }
}

$profile = LocalPath $ProfileRoot
$checkout = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..\..'))
if ((Within $profile $checkout) -or (Within $checkout $profile) -or
    $profile -eq [IO.Path]::GetPathRoot($profile)) {
    throw 'Use a dedicated profile directory outside the checkout.'
}
foreach ($system in @($env:SystemRoot,$env:ProgramFiles,
    [Environment]::GetFolderPath([Environment+SpecialFolder]::ProgramFilesX86))) {
    if ($system -and (Within $profile $system)) { throw 'Do not put a profile in a system directory.' }
}
NoLinks $profile
$data = Join-Path $profile 'data'
$cache = Join-Path $profile 'cache'
$local = Join-Path $profile 'local'
$logs = Join-Path $profile 'logs'
if ($Mode -eq 'Prepare') {
    if (Test-Path -LiteralPath $profile) { throw 'Profile already exists; it will not be changed.' }
    Folder (Split-Path -Parent $profile)
    $template = $null
    if ($SettingsTemplate) {
        if ($TitleKey -notmatch '^[A-Za-z0-9_-]{1,32}$') { throw 'Provide a normal title key with the settings template.' }
        $template = LocalPath $SettingsTemplate
        File $template
    } elseif ($TitleKey) { throw 'A title key by itself does not copy settings.' }
    foreach ($dir in @($profile,$data,$cache,$local,$logs)) { $null = [IO.Directory]::CreateDirectory($dir) }
    if ($template) {
        $title = Join-Path $data $TitleKey
        $null = [IO.Directory]::CreateDirectory($title)
        [IO.File]::Copy($template,(Join-Path $title 'settings.ini'),$false)
    }
    'Prepared new profile directories. No process or network service was started; no saves were copied.'
    return
}
if ($SettingsTemplate -or $TitleKey) { throw 'Templates are used only for fresh Prepare operations.' }

foreach ($dir in @($profile,$data,$cache,$local,$logs)) { Folder $dir }
$exe = LocalPath $RunnerPath
if ([IO.Path]::GetExtension($exe) -ne '.exe') { throw 'The runner must be a verified local Windows executable.' }
FileHash $exe $RunnerSha256
$exeDir = Split-Path -Parent $exe
$allowed = [Collections.Generic.Dictionary[string,string]]::new([StringComparer]::OrdinalIgnoreCase)
$mods = $null
if ($ModsDirectory -or $ModsManifest) {
    $mods = LocalPath $ModsDirectory
    $manifest = LocalPath $ModsManifest
    Folder $mods
    File $manifest
    $obj = Get-Content -LiteralPath $manifest -Raw | ConvertFrom-Json -AsHashtable
    if ($obj -isnot [Collections.IDictionary] -or $obj.Count -eq 0) {
        throw 'The local mod manifest must contain explicit file names and hashes.'
    }
    foreach ($key in $obj.Keys) {
        $sum = $obj[$key]
        if ($key -notmatch '^[A-Za-z0-9][A-Za-z0-9_. -]{0,126}\.(?:dll|asi)$' -or
            $sum -isnot [string] -or $sum -notmatch '^[0-9A-Fa-f]{64}$' -or
            !$allowed.TryAdd($key,$sum)) { throw 'Invalid or duplicate mod manifest entry.' }
        FileHash (Join-Path $mods $key) $sum
    }
    $native = @(Get-ChildItem -LiteralPath $mods -Force -File | Where-Object Extension -in '.dll','.asi')
    if ($native.Count -ne $allowed.Count -or @($native | Where-Object { !$allowed.ContainsKey($_.Name) }).Count) {
        throw 'The directory contains an unlisted native module.'
    }
    $fallback = Join-Path $exeDir 'mods'
    if ((Test-Path -LiteralPath $fallback) -and $fallback -ne $mods) {
        throw 'The runner also has another mods folder; use a dedicated runner.'
    }
}
foreach ($flag in @('LARP_CAPTURE','LARP_CAPTURE_WORLD','LARP_CAPTURE_FRAMES',
    'LARP_CAPTURE_FULLRES','LARP_REPLAY_CAPTURE','LARP_TABLE_REPLAY_CAPTURE')) {
    if ([Environment]::GetEnvironmentVariable($flag,'Process')) {
        throw 'Turn off inherited screen or replay capture for this text-log workflow.'
    }
}
"Verified a runner and $($allowed.Count) explicitly listed native modules. Graphics settings were not changed."
if ($Mode -eq 'Check') {
    'Check only: no files or process created.'
    return
}

$stem = [IO.Path]::GetFileNameWithoutExtension($exe)
function NoOtherRunner {
    $active = @(Get-Process -Name @($stem,'vodka','vodka-*','larp') -ErrorAction SilentlyContinue)
    if ($active.Count) { throw 'A runner is already open. No process was stopped.' }
}
NoOtherRunner
$logName = 'trace-{0}-{1}.log' -f [DateTimeOffset]::UtcNow.ToString('yyyyMMdd-HHmmss-fff'),
    [Guid]::NewGuid().ToString('N').Substring(0,8)
$log = Join-Path $logs $logName
if (Test-Path -LiteralPath $log) { throw 'Choose a fresh log file.' }
$info = [Diagnostics.ProcessStartInfo]::new()
$info.FileName = $exe
$info.WorkingDirectory = $exeDir
$info.UseShellExecute = $false
$info.CreateNoWindow = $false
$info.EnvironmentVariables['LARP_DATA_DIR'] = $data
$info.EnvironmentVariables['LARP_CACHE_DIR'] = $cache
$info.EnvironmentVariables['LARP_LOG_FILE'] = $log
$info.EnvironmentVariables['LARP_LOG'] = 'info'
if ($TraceTitleIntervals) { $info.EnvironmentVariables['LARP_TRACE_TITLE_INTERVALS'] = '1' }
if ($IsolateNativeState) { $info.EnvironmentVariables['LOCALAPPDATA'] = $local }
foreach ($n in @('LARP_MODS','LARP_MODS_DIR','LARP_NO_MODS')) { $info.EnvironmentVariables.Remove($n) }
if ($mods) { $info.EnvironmentVariables['LARP_MODS_DIR'] = $mods }
else { $info.EnvironmentVariables['LARP_NO_MODS'] = '1' }
foreach ($arg in $RunnerArguments) { $info.ArgumentList.Add($arg) }
NoOtherRunner
$started = [Diagnostics.Process]::Start($info)
"Started runner PID $($started.Id); text log $logName in the profile's logs directory."
