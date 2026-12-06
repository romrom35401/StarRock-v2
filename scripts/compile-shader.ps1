<#
.SYNOPSIS
Compiles replacement shaders (shaders\replace\<hash>.<stage>.hlsl) into the
folder the layer reads them from, while the game runs.

.DESCRIPTION
The build compiles the same files (apps\engine\build.rs), but a cargo build
cannot link starrock-engine.exe while the game runs it. This script does what the
build script does for one file, or for every source newer than its output,
with the same compiler and flags and into the same files:

- dxc: the one DXC names, else the newest of the Windows Kits
  (C:\Program Files (x86)\Windows Kits\10\bin\<version>\x64\dxc.exe, by the
  version folder's name), else dxc on the path.
- dxc -nologo -T <profile> -E main -HV 2021 -O3 -Qstrip_reflect <source>
  -Fo <output>.dxil.part, then the part renamed over <output>.dxil, so that the
  layer never reads half a file; on failure the old output stays.
  Profiles: compute cs_6_6, pixel ps_6_6, vertex vs_6_6, mesh ms_6_6.
- A .views or .interface file beside a source is copied beside the output
  when the output's copy is missing or older (here through a part file too).

KEEP IN STEP: apps\engine\build.rs does the same; a change to the compiler's
choice, the flags, the names or the copies there must be made here, and the
other way round.

With the game reading the output folder (target\shader-replace, or the one
STARROCK_SHADER_REPLACE names), F5 in the game window (or
STARROCK_SHADER_RELOAD=1, by itself within a second) puts the new code in use:
shaders\replace\README.md, "Changing a shader while the game runs".

.PARAMETER Name
The shader to compile: <16 hex digits>.<compute|pixel|vertex|mesh>, with or
without .hlsl. Compiled whatever the times say.

.PARAMETER All
Every source whose output is missing or older than it or than an include
(*.hlsli, *.h under shaders\), as the build does; and the views and
interface files (.views, .interface) to copy.

.PARAMETER Out
The output folder; target\shader-replace of this repository unless given.

.EXAMPLE
scripts\compile-shader.ps1 02737aba304c298a.compute

.EXAMPLE
scripts\compile-shader.ps1 -All
#>
[CmdletBinding(DefaultParameterSetName = 'One')]
param(
    [Parameter(ParameterSetName = 'One', Mandatory = $true, Position = 0)]
    [string] $Name,
    [Parameter(ParameterSetName = 'All', Mandatory = $true)]
    [switch] $All,
    [string] $Out
)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
$shaders = Join-Path $repo 'shaders'
$sources = Join-Path $shaders 'replace'
if (-not $Out) {
    $Out = Join-Path (Join-Path $repo 'target') 'shader-replace'
}
$Out = [IO.Path]::GetFullPath($Out)
New-Item -ItemType Directory -Force -Path $Out | Out-Null

# A replacement's stage names and dxc's target profiles (build.rs `STAGES`).
$Profiles = @{ compute = 'cs_6_6'; pixel = 'ps_6_6'; vertex = 'vs_6_6'; mesh = 'ms_6_6' }

# The target profile of a file named <16 hex>.<stage> (without its
# extension); $null for any other name (build.rs `profile`).
function Get-ShaderProfile([string] $stem) {
    if ($stem -cmatch '^[0-9a-f]{16}\.(compute|pixel|vertex|mesh)$') {
        return $Profiles[$Matches[1]]
    }
    return $null
}

# The time a file was last written; $null if it does not exist.
function Get-Written([string] $path) {
    $item = Get-Item -LiteralPath $path -ErrorAction SilentlyContinue
    if ($item) { return $item.LastWriteTimeUtc }
    return $null
}

# The newest include under shaders\, by the time it was last written.
function Get-NewestInclude {
    $newest = $null
    Get-ChildItem -LiteralPath $shaders -Recurse -File -Include '*.hlsli', '*.h' -ErrorAction SilentlyContinue |
        ForEach-Object { if ($null -eq $newest -or $_.LastWriteTimeUtc -gt $newest) { $newest = $_.LastWriteTimeUtc } }
    return $newest
}

# dxc: DXC, else the newest of the Windows Kits, else dxc on the path
# (build.rs `dxc`).
function Find-Dxc {
    if ($env:DXC) { return $env:DXC }
    $kits = 'C:\Program Files (x86)\Windows Kits\10\bin'
    if (Test-Path -LiteralPath $kits) {
        $found = @(Get-ChildItem -LiteralPath $kits |
            Where-Object { Test-Path -LiteralPath (Join-Path $_.FullName 'x64\dxc.exe') -PathType Leaf } |
            ForEach-Object { $_.Name })
        if ($found.Count -gt 0) {
            [Array]::Sort($found, [StringComparer]::Ordinal)
            return Join-Path (Join-Path $kits $found[-1]) 'x64\dxc.exe'
        }
    }
    return 'dxc'
}

# Puts $part in the place of $to in one rename, so that a reader sees the old
# file or the new one whole.
function Move-Over([string] $part, [string] $to) {
    if (Test-Path -LiteralPath $to) {
        [IO.File]::Replace($part, $to, [NullString]::Value)
    } else {
        [IO.File]::Move($part, $to)
    }
}

# One file compiled; written beside the output and renamed, and on failure
# the old output stays (build.rs `compile`). Whether it compiled.
function Invoke-Dxc([string] $dxc, [string] $from, [string] $to, [string] $target) {
    $part = "$to.part"
    if (Test-Path -LiteralPath $part) { Remove-Item -LiteralPath $part -Force }
    # (dxc's warnings on its error stream are not this script's errors)
    $ErrorActionPreference = 'Continue'
    try {
        $said = & $dxc -nologo -T $target -E main -HV 2021 -O3 -Qstrip_reflect $from -Fo $part 2>&1
        $code = $LASTEXITCODE
    } catch {
        Write-Host "FAILED: dxc ($dxc) did not start: $_; name the compiler in DXC" -ForegroundColor Red
        return $false
    } finally {
        $ErrorActionPreference = 'Stop'
    }
    if ($code -ne 0) {
        Write-Host "FAILED $from (dxc exit $code):" -ForegroundColor Red
        $said | ForEach-Object { Write-Host "  $_" }
        if (Test-Path -LiteralPath $part) { Remove-Item -LiteralPath $part -Force }
        return $false
    }
    if ($said) { $said | ForEach-Object { Write-Host "  $_" } }
    Move-Over $part $to
    $size = (Get-Item -LiteralPath $to).Length
    Write-Host "compiled $(Split-Path -Leaf $from) -> $to ($size bytes)"
    return $true
}

# A .views or .interface file copied beside the output when the copy there is
# missing or older (build.rs: `modified(&to) < from`). Whether it went well.
function Copy-Beside([string] $from, [string] $to) {
    $made = Get-Written $to
    if ($null -ne $made -and $made -ge (Get-Written $from)) { return $true }
    $part = "$to.part"
    Copy-Item -LiteralPath $from -Destination $part -Force
    Move-Over $part $to
    Write-Host "copied $(Split-Path -Leaf $from) -> $to"
    return $true
}

$dxc = $null
$failed = 0
if ($PSCmdlet.ParameterSetName -eq 'One') {
    $stem = $Name -replace '\.hlsl$', ''
    $target = Get-ShaderProfile $stem
    if (-not $target) {
        Write-Host "not a replacement's name: $Name (<16 lower-case hex digits>.<compute|pixel|vertex|mesh>)" -ForegroundColor Red
        exit 2
    }
    $from = Join-Path $sources "$stem.hlsl"
    if (-not (Test-Path -LiteralPath $from -PathType Leaf)) {
        Write-Host "no source $from" -ForegroundColor Red
        exit 2
    }
    $dxc = Find-Dxc
    Write-Host "dxc: $dxc"
    if (-not (Invoke-Dxc $dxc $from (Join-Path $Out "$stem.dxil") $target)) { $failed++ }
    foreach ($kind in 'views', 'interface') {
        $beside = Join-Path $sources "$stem.$kind"
        if (Test-Path -LiteralPath $beside -PathType Leaf) {
            if (-not (Copy-Beside $beside (Join-Path $Out "$stem.$kind"))) { $failed++ }
        }
    }
} else {
    $include = Get-NewestInclude
    $files = @(Get-ChildItem -LiteralPath $sources -File | ForEach-Object { $_.FullName })
    [Array]::Sort($files, [StringComparer]::Ordinal)
    $compiled = 0
    foreach ($path in $files) {
        $kind = [IO.Path]::GetExtension($path).TrimStart('.')
        if ($kind -cnotin 'hlsl', 'views', 'interface') { continue }
        $stem = [IO.Path]::GetFileNameWithoutExtension($path)
        $target = Get-ShaderProfile $stem
        if (-not $target) {
            Write-Host "FAILED ${path}: not named <16 hex digits>.<compute|pixel|vertex|mesh>.$kind" -ForegroundColor Red
            $failed++
            continue
        }
        $from = Get-Written $path
        if ($kind -ne 'hlsl') {
            if (-not (Copy-Beside $path (Join-Path $Out "$stem.$kind"))) { $failed++ }
            continue
        }
        $to = Join-Path $Out "$stem.dxil"
        $made = Get-Written $to
        if ($null -ne $made -and $made -ge $from -and ($null -eq $include -or $made -ge $include)) { continue }
        if (-not $dxc) {
            $dxc = Find-Dxc
            Write-Host "dxc: $dxc"
        }
        if (Invoke-Dxc $dxc $path $to $target) { $compiled++ } else { $failed++ }
    }
    Write-Host "$compiled compiled, $failed failed, the rest up to date"
}
if ($failed -gt 0) { exit 1 }
exit 0
