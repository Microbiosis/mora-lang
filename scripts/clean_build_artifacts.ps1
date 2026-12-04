[CmdletBinding()]
param(
    [string[]]$Worktree = @('.'),
    [string]$LogPath = '.superpowers/sdd/cleanup.log',
    [switch]$WhatIf
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$RepositoryRoot = [System.IO.Path]::GetFullPath((Split-Path -Parent $PSScriptRoot))
$Utf8NoBom = New-Object System.Text.UTF8Encoding($false)
$UseCurrentDirectoryForDefaultWorktree = -not $PSBoundParameters.ContainsKey('Worktree')

if (-not ('MoraCleanupNativePaths' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;

public static class MoraCleanupNativePaths {
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    public static extern uint GetShortPathName(
        string longPath,
        StringBuilder shortPath,
        uint shortPathCapacity);
}
'@ -ErrorAction Stop
}

function Resolve-RepositoryPath {
    param([string]$Path)

    if ([System.IO.Path]::IsPathRooted($Path)) {
        return [System.IO.Path]::GetFullPath($Path)
    }
    return [System.IO.Path]::GetFullPath((Join-Path $RepositoryRoot $Path))
}

function Resolve-WorktreePath {
    param([string]$Path)

    if ($UseCurrentDirectoryForDefaultWorktree -and -not [System.IO.Path]::IsPathRooted($Path)) {
        return [System.IO.Path]::GetFullPath((Join-Path (Get-Location).Path $Path))
    }
    return Resolve-RepositoryPath $Path
}

function Get-MainCheckoutRoot {
    $gitPath = Join-Path $RepositoryRoot '.git'
    if (Test-Path -LiteralPath $gitPath -PathType Leaf) {
        $gitDirectoryLine = (Get-Content -LiteralPath $gitPath -TotalCount 1).Trim()
        if ($gitDirectoryLine.StartsWith('gitdir: ', [System.StringComparison]::OrdinalIgnoreCase)) {
            $gitDirectory = $gitDirectoryLine.Substring(8).Trim()
            if (-not [System.IO.Path]::IsPathRooted($gitDirectory)) {
                $gitDirectory = Join-Path $RepositoryRoot $gitDirectory
            }
            $gitDirectory = [System.IO.Path]::GetFullPath($gitDirectory)
            $commonDirectoryFile = Join-Path $gitDirectory 'commondir'
            if (Test-Path -LiteralPath $commonDirectoryFile -PathType Leaf) {
                $commonDirectory = (Get-Content -LiteralPath $commonDirectoryFile -Raw).Trim()
                if (-not [System.IO.Path]::IsPathRooted($commonDirectory)) {
                    $commonDirectory = Join-Path $gitDirectory $commonDirectory
                }
                $commonDirectory = [System.IO.Path]::GetFullPath($commonDirectory)
                return Split-Path -Parent $commonDirectory
            }
            return Split-Path -Parent $gitDirectory
        }
    }

    $directory = $RepositoryRoot
    while ($true) {
        if (Test-Path -LiteralPath (Join-Path $directory '.git') -PathType Container) {
            return $directory
        }
        $parent = [System.IO.Path]::GetDirectoryName($directory)
        if ([string]::IsNullOrEmpty($parent) -or $parent -eq $directory) {
            break
        }
        $directory = $parent
    }
    return $RepositoryRoot
}

function Remove-ExtendedPathPrefix {
    param([string]$Path)

    if ($Path.StartsWith('\\?\UNC\', [System.StringComparison]::OrdinalIgnoreCase)) {
        return '\\' + $Path.Substring(8)
    }
    if ($Path.StartsWith('\\?\\', [System.StringComparison]::OrdinalIgnoreCase)) {
        return $Path.Substring(4)
    }
    return $Path
}

function Add-ExtendedPathPrefix {
    param([string]$Path)

    if ($Path.StartsWith('\\', [System.StringComparison]::Ordinal)) {
        return '\\?\UNC\' + $Path.Substring(2)
    }
    return '\\?\' + $Path
}

function Normalize-PathText {
    param([string]$Path)

    $normalized = [System.IO.Path]::GetFullPath($Path.Replace('/', '\'))
    $normalized = Remove-ExtendedPathPrefix $normalized
    $trimmed = $normalized.TrimEnd('\')
    if ([string]::IsNullOrEmpty($trimmed)) {
        return $normalized
    }
    if ($trimmed -match '^[A-Za-z]:$') {
        return $trimmed + '\'
    }
    return $trimmed
}

function Get-ShortPathName {
    param([string]$Path)

    $capacity = 32768
    $builder = New-Object System.Text.StringBuilder($capacity)
    $length = [MoraCleanupNativePaths]::GetShortPathName($Path, $builder, $capacity)
    if ($length -eq 0) {
        return $null
    }
    if ($length -ge $capacity) {
        $capacity = [int]$length + 1
        $builder = New-Object System.Text.StringBuilder($capacity)
        $length = [MoraCleanupNativePaths]::GetShortPathName($Path, $builder, $capacity)
        if ($length -eq 0) {
            return $null
        }
    }
    return $builder.ToString()
}

function Get-CanonicalPathVariants {
    param([string]$Path)

    $normalized = Normalize-PathText $Path
    $variants = @($normalized, (Add-ExtendedPathPrefix $normalized))
    $shortPath = Get-ShortPathName $normalized
    if (-not [string]::IsNullOrWhiteSpace($shortPath)) {
        $shortPath = Normalize-PathText $shortPath
        $variants += @($shortPath, (Add-ExtendedPathPrefix $shortPath))
    }
    return @($variants | Sort-Object -Unique)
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

function Get-CommandLineTokens {
    param([string]$CommandLine)

    $tokens = @()
    foreach ($match in [regex]::Matches($CommandLine, '(?:"[^"]*"|\S)+')) {
        $tokens += $match.Value.Replace('"', '')
    }
    return $tokens
}

function Get-CommandLinePathReferences {
    param([string[]]$Tokens)

    $references = New-Object 'System.Collections.Generic.List[string]'
    $ambiguous = $false
    for ($index = 0; $index -lt $Tokens.Count; $index++) {
        $token = $Tokens[$index]
        if ($token -match '^--(?:manifest-path|target-dir)=(.*)$') {
            $value = $Matches[1]
            if ([string]::IsNullOrWhiteSpace($value)) {
                $ambiguous = $true
            }
            else {
                [void]$references.Add($value)
            }
            continue
        }
        if ($token -eq '--manifest-path' -or $token -eq '--target-dir') {
            if ($index + 1 -ge $Tokens.Count -or $Tokens[$index + 1].StartsWith('--')) {
                $ambiguous = $true
                continue
            }
            [void]$references.Add($Tokens[$index + 1])
            $index++
            continue
        }
        if ($index -eq 0) {
            continue
        }

        $candidate = $token
        $isRooted = [System.IO.Path]::IsPathRooted($candidate) -or
            $candidate -match '^(?:[A-Za-z]:[\\/]|\\\\)'
        $looksRelative = $candidate -eq '.' -or $candidate -eq '..' -or
            $candidate.Contains('\') -or $candidate.Contains('/') -or
            $candidate.EndsWith('.toml', [System.StringComparison]::OrdinalIgnoreCase)
        if ($isRooted -or $looksRelative) {
            [void]$references.Add($candidate)
        }
    }
    return [pscustomobject]@{
        References = @($references.ToArray())
        Ambiguous = $ambiguous
    }
}

function Test-PathReferencesWorktree {
    param(
        [string]$ReferencePath,
        [string]$WorktreePath
    )

    $referenceVariants = @(Get-CanonicalPathVariants $ReferencePath)
    $worktreeVariants = @(Get-CanonicalPathVariants $WorktreePath)
    foreach ($referenceVariant in $referenceVariants) {
        foreach ($worktreeVariant in $worktreeVariants) {
            $pattern = '(?i)(?<![A-Za-z0-9_])' + [regex]::Escape($worktreeVariant) +
                '(?=$|[\\"\s])'
            if ($referenceVariant -match $pattern) {
                return $true
            }
        }
    }
    return $false
}

function Get-ProcessWorktreeRelation {
    param(
        [string]$CommandLine,
        [string]$WorktreePath,
        [string]$MainCheckoutRoot,
        [string]$CurrentWorktreeRoot
    )

    if ([string]::IsNullOrWhiteSpace($CommandLine)) {
        return 'unknown'
    }
    $tokens = @(Get-CommandLineTokens $CommandLine)
    if ($tokens.Count -eq 0) {
        return 'unknown'
    }
    $pathReferences = Get-CommandLinePathReferences $tokens
    if ($pathReferences.Ambiguous -or $pathReferences.References.Count -eq 0) {
        return 'unknown'
    }

    $roots = @($MainCheckoutRoot, $CurrentWorktreeRoot, $WorktreePath) |
        Sort-Object -Unique
    foreach ($reference in $pathReferences.References) {
        $candidates = @()
        if ([System.IO.Path]::IsPathRooted($reference) -or
            $reference -match '^(?:[A-Za-z]:[\\/]|\\\\)') {
            $candidates = @($reference)
        }
        else {
            foreach ($root in $roots) {
                $candidates += [System.IO.Path]::GetFullPath((Join-Path $root $reference))
            }
        }

        foreach ($candidate in $candidates) {
            try {
                if (Test-PathReferencesWorktree $candidate $WorktreePath) {
                    return 'matched'
                }
            }
            catch {
                return 'unknown'
            }
        }
    }
    return 'unrelated'
}

$MainCheckoutRoot = Get-MainCheckoutRoot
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
        $resolvedWorktree = Resolve-WorktreePath $worktreePath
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
            $commandLineProperty = $process.PSObject.Properties['CommandLine']
            $commandLine = if ($null -eq $commandLineProperty) { $null } else { $process.CommandLine }
            $processNameProperty = $process.PSObject.Properties['Name']
            $processName = if ($null -eq $processNameProperty) { 'build' } else { [string]$process.Name }
            $processIdProperty = $process.PSObject.Properties['ProcessId']
            $processId = if ($null -eq $processIdProperty) { 'unknown' } else { [string]$process.ProcessId }
            $relation = Get-ProcessWorktreeRelation $commandLine $target.Worktree `
                $MainCheckoutRoot $RepositoryRoot
            if ($relation -eq 'matched') {
                throw ("Refusing to clean {0}: {1} process {2} references this worktree." -f `
                    $target.Worktree, $processName, $processId)
            }
            if ($relation -eq 'unknown') {
                throw (("Refusing to clean {0}: cannot prove {1} process {2} is unrelated " +
                    "(missing or ambiguous command line).") -f `
                    $target.Worktree, $processName, $processId)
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
