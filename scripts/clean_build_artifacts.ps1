[CmdletBinding()]
param(
    [string[]]$Worktree = @('.worktrees/frontend-type-system-rewrite'),
    [string]$LogPath = '.superpowers/sdd/cleanup.log',
    [switch]$WhatIf
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$RepositoryRoot = Split-Path -Parent $PSScriptRoot
$Utf8NoBom = New-Object System.Text.UTF8Encoding($false)

function Resolve-RepositoryPath {
    param([string]$Path)

    if ([System.IO.Path]::IsPathRooted($Path)) {
        return [System.IO.Path]::GetFullPath($Path)
    }
    return [System.IO.Path]::GetFullPath((Join-Path $RepositoryRoot $Path))
}

function Test-FilesystemRoot {
    param([string]$Path)

    $root = [System.IO.Path]::GetPathRoot($Path)
    if ([string]::IsNullOrEmpty($root)) {
        return $false
    }
    $separators = [char[]]@('\', '/')
    $trimmedPath = $Path.TrimEnd($separators)
    $trimmedRoot = $root.TrimEnd($separators)
    return [string]::Equals(
        $trimmedPath,
        $trimmedRoot,
        [System.StringComparison]::OrdinalIgnoreCase
    )
}

function Write-CleanupLog {
    param(
        [string]$WorktreePath,
        [string]$CommandText,
        [string]$ExitCode,
        [string]$CargoOutput
    )

    $timestamp = [DateTimeOffset]::UtcNow.ToString('o')
    $record = @(
        "[$timestamp]"
        "Worktree: $WorktreePath"
        "Command: $CommandText"
        "ExitCode: $ExitCode"
        'CargoOutput:'
        $CargoOutput
        ''
    ) -join [Environment]::NewLine
    [System.IO.File]::AppendAllText($ResolvedLogPath, $record, $Utf8NoBom)
}

function Test-ProcessReferencesWorktree {
    param(
        [string]$CommandLine,
        [string]$WorktreePath
    )

    if ([string]::IsNullOrWhiteSpace($CommandLine)) {
        return $false
    }
    $normalizedCommandLine = $CommandLine.Replace('/', '\')
    $normalizedWorktree = $WorktreePath.Replace('/', '\').TrimEnd('\')
    $pattern = [regex]::Escape($normalizedWorktree) + '(?=$|[\\"\s])'
    return $normalizedCommandLine -match $pattern
}

$ResolvedLogPath = Resolve-RepositoryPath $LogPath
$logDirectory = [System.IO.Path]::GetDirectoryName($ResolvedLogPath)
if (-not [string]::IsNullOrEmpty($logDirectory)) {
    [System.IO.Directory]::CreateDirectory($logDirectory) | Out-Null
}

$null = Get-Command cargo -CommandType Application -ErrorAction Stop
if ($null -eq $Worktree -or $Worktree.Count -eq 0) {
    throw 'At least one worktree must be supplied.'
}

$targets = @()
$activeWorktree = ''
try {
    foreach ($worktreePath in $Worktree) {
        $activeWorktree = $worktreePath
        if ([string]::IsNullOrWhiteSpace($worktreePath)) {
            throw 'Worktree paths must not be empty.'
        }
        $resolvedWorktree = Resolve-RepositoryPath $worktreePath
        if (Test-FilesystemRoot $resolvedWorktree) {
            throw "Refusing to clean filesystem root: $resolvedWorktree"
        }
        $manifestPath = Join-Path $resolvedWorktree 'Cargo.toml'
        if (-not (Test-Path -LiteralPath $manifestPath -PathType Leaf)) {
            throw "Missing required Cargo.toml: $manifestPath"
        }
        $targets += [pscustomobject]@{
            Worktree = $resolvedWorktree
            TargetDir = Join-Path $resolvedWorktree 'target'
        }
    }

    $buildProcesses = @(Get-CimInstance -ClassName Win32_Process `
        -Filter "Name = 'cargo.exe' OR Name = 'rustc.exe'" -ErrorAction Stop)
    foreach ($target in $targets) {
        $activeWorktree = $target.Worktree
        foreach ($process in $buildProcesses) {
            if (Test-ProcessReferencesWorktree $process.CommandLine $target.Worktree) {
                throw ("Refusing to clean {0}: {1} process {2} references this worktree." -f `
                    $target.Worktree, $process.Name, $process.ProcessId)
            }
        }
    }
}
catch {
    Write-CleanupLog -WorktreePath $activeWorktree -CommandText '(not run)' `
        -ExitCode 'validation-error' -CargoOutput $_.Exception.Message
    throw
}

foreach ($target in $targets) {
    $commandText = 'cargo clean --target-dir "{0}"' -f $target.TargetDir
    if ($WhatIf.IsPresent) {
        Write-CleanupLog -WorktreePath $target.Worktree -CommandText $commandText `
            -ExitCode 'not-run (WhatIf)' -CargoOutput '<not executed>'
        continue
    }

    $previousErrorActionPreference = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $outputLines = & cargo clean --target-dir $target.TargetDir 2>&1
        $exitCode = if ($null -eq $LASTEXITCODE) { -1 } else { [int]$LASTEXITCODE }
    }
    finally {
        $ErrorActionPreference = $previousErrorActionPreference
    }
    $cargoOutput = ($outputLines | ForEach-Object { $_.ToString() }) `
        -join [Environment]::NewLine
    if ([string]::IsNullOrWhiteSpace($cargoOutput)) {
        $cargoOutput = '<empty>'
    }
    Write-CleanupLog -WorktreePath $target.Worktree -CommandText $commandText `
        -ExitCode $exitCode -CargoOutput $cargoOutput
    if ($exitCode -ne 0) {
        throw "cargo clean failed for $($target.Worktree) with exit code $exitCode."
    }
}
