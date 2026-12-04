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

function Test-AbsolutePathText {
    param([string]$Path)

    if ([string]::IsNullOrWhiteSpace($Path)) {
        return $false
    }
    $normalized = $Path.Replace('/', '\')
    return $normalized -match '^(?:[A-Za-z]:\\|\\\\)'
}

function Add-PathReference {
    param(
        [System.Collections.Generic.List[string]]$References,
        [string]$Value
    )

    if (-not [string]::IsNullOrWhiteSpace($Value)) {
        [void]$References.Add($Value)
    }
}

function Get-PathOptionReferences {
    param(
        [string]$Option,
        [string]$Value
    )

    $references = @()
    $ambiguous = $false
    if ($Option -eq '-L') {
        if ($Value.StartsWith('=')) {
            $Value = $Value.Substring(1)
        }
        if ($Value -match '^(?:dependency|crate|native|framework|all)=(.*)$') {
            $Value = $Matches[1]
        }
        if ([string]::IsNullOrWhiteSpace($Value)) {
            $ambiguous = $true
        }
        else {
            $references += $Value
        }
    }
    elseif ($Option -eq '--emit') {
        if ([string]::IsNullOrWhiteSpace($Value)) {
            $ambiguous = $true
        }
        else {
            foreach ($specification in $Value.Split(',')) {
                $separator = $specification.IndexOf('=')
                if ($separator -ge 0) {
                    $path = $specification.Substring($separator + 1)
                    if ($path -eq '-') {
                        continue
                    }
                    if ([string]::IsNullOrWhiteSpace($path)) {
                        $ambiguous = $true
                    }
                    else {
                        $references += $path
                    }
                }
            }
        }
    }
    elseif ($Option -eq '--extern') {
        $separator = $Value.IndexOf('=')
        if ($separator -ge 0) {
            $path = $Value.Substring($separator + 1)
            if ([string]::IsNullOrWhiteSpace($path)) {
                $ambiguous = $true
            }
            else {
                $references += $path
            }
        }
    }
    elseif ($Option -eq '--remap-path-prefix') {
        $separator = $Value.IndexOf('=')
        if ($separator -le 0 -or $separator -eq $Value.Length - 1) {
            $ambiguous = $true
        }
        else {
            $references += @(
                $Value.Substring(0, $separator),
                $Value.Substring($separator + 1)
            )
        }
    }
    elseif ($Option -eq '--print') {
        $separator = $Value.IndexOf('=')
        if ($separator -ge 0) {
            $path = $Value.Substring($separator + 1)
            if ($path -ne '-') {
                if ([string]::IsNullOrWhiteSpace($path)) {
                    $ambiguous = $true
                }
                else {
                    $references += $path
                }
            }
        }
    }
    elseif ($Option -eq '--target') {
        if ([string]::IsNullOrWhiteSpace($Value)) {
            $ambiguous = $true
        }
        elseif ($Value -eq '.' -or $Value -eq '..' -or
            $Value.Contains('\') -or $Value.Contains('/') -or
            $Value.EndsWith('.json', [System.StringComparison]::OrdinalIgnoreCase)) {
            $references += $Value
        }
    }
    elseif ($Option -eq '--config') {
        $separator = $Value.IndexOf('=')
        if ($separator -ge 0) {
            $Value = $Value.Substring($separator + 1)
        }
        if ([string]::IsNullOrWhiteSpace($Value)) {
            $ambiguous = $true
        }
        else {
            $references += $Value
        }
    }
    elseif ($Option -eq '-C' -or $Option -eq '--codegen') {
        if ([string]::IsNullOrWhiteSpace($Value)) {
            $ambiguous = $true
            return [pscustomobject]@{
                References = @()
                Ambiguous = $ambiguous
            }
        }
        $separator = $Value.IndexOf('=')
        if ($separator -gt 0) {
            $name = $Value.Substring(0, $separator)
            $path = $Value.Substring($separator + 1)
            if ($name -in @(
                    'incremental',
                    'linker',
                    'dlltool',
                    'profile-generate',
                    'profile-sample-use',
                    'link-arg',
                    'link-args'
                )) {
                if ([string]::IsNullOrWhiteSpace($path)) {
                    $ambiguous = $true
                }
                else {
                    $references += $path
                }
            }
        }
    }
    elseif ([string]::IsNullOrWhiteSpace($Value)) {
        $ambiguous = $true
    }
    else {
        $references += $Value
    }

    return [pscustomobject]@{
        References = @($references)
        Ambiguous = $ambiguous
    }
}

function Get-CommandLinePathReferences {
    param([string[]]$Tokens)

    $pathOptions = @(
        '--manifest-path',
        '-m',
        '--target-dir',
        '--artifact-dir',
        '--config',
        '--out-dir',
        '--emit',
        '-o',
        '-L',
        '--extern',
        '--sysroot',
        '--incremental',
        '--remap-path-prefix',
        '--print',
        '--target',
        '-C',
        '--codegen'
    )
    $commonValueOptions = @(
        '--color',
        '-A',
        '--allow',
        '-W',
        '--warn',
        '--force-warn',
        '-D',
        '--deny',
        '--forbid',
        '--cap-lints',
        '--json'
    )
    $cargoValueOptions = @(
        '--message-format',
        '--package',
        '-p',
        '--exclude',
        '--bin',
        '--example',
        '--test',
        '--bench',
        '--features',
        '-F',
        '--profile',
        '--jobs',
        '-j'
    )
    $rustcValueOptions = @(
        '-Z',
        '--cfg',
        '--check-cfg',
        '-l',
        '--crate-type',
        '--crate-name',
        '--edition',
        '--explain',
        '--error-format',
        '--diagnostic-width',
        '--remap-path-scope'
    )
    $isCargo = [System.IO.Path]::GetFileNameWithoutExtension($Tokens[0]) -eq 'cargo'
    $valueOptions = if ($isCargo) {
        @($commonValueOptions + $cargoValueOptions)
    }
    else {
        @($commonValueOptions + $rustcValueOptions)
    }
    $cargoSubcommands = @(
        'build',
        'clean',
        'run',
        'test',
        'bench',
        'check',
        'doc',
        'new',
        'init',
        'add',
        'remove',
        'update',
        'metadata',
        'pkgid',
        'search',
        'publish',
        'login',
        'logout',
        'owner',
        'yank',
        'uninstall',
        'vendor',
        'install',
        'tree',
        'fetch',
        'locate-project',
        'read-manifest',
        'generate-lockfile'
    )
    $references = New-Object 'System.Collections.Generic.List[string]'
    $ambiguous = $false
    $endOfOptions = $false
    for ($index = 0; $index -lt $Tokens.Count; $index++) {
        $token = $Tokens[$index]
        if ($index -eq 0) {
            continue
        }
        if ($endOfOptions) {
            Add-PathReference $references $token
            continue
        }
        if ($token -eq '--') {
            $endOfOptions = $true
            continue
        }
        if ($isCargo -and $cargoSubcommands -contains $token) {
            continue
        }

        if ($token.StartsWith('--') -and $token.Contains('=')) {
            $separator = $token.IndexOf('=')
            $option = $token.Substring(0, $separator)
            $value = $token.Substring($separator + 1)
            if ($pathOptions -contains $option) {
                $parsed = Get-PathOptionReferences $option $value
                foreach ($reference in $parsed.References) {
                    Add-PathReference $references $reference
                }
                if ($parsed.Ambiguous) {
                    $ambiguous = $true
                }
            }
            elseif ($valueOptions -notcontains $option) {
                $ambiguous = $true
            }
            continue
        }

        if ($token -match '^-(L|o|m|C)(.+)$') {
            $option = '-' + $Matches[1]
            $value = $Matches[2]
            if ($value.StartsWith('=')) {
                $value = $value.Substring(1)
            }
            $parsed = Get-PathOptionReferences $option $value
            foreach ($reference in $parsed.References) {
                Add-PathReference $references $reference
            }
            if ($parsed.Ambiguous) {
                $ambiguous = $true
            }
            continue
        }

        if ($token.StartsWith('@') -and $token.Length -gt 1) {
            Add-PathReference $references $token.Substring(1)
            continue
        }

        if ($pathOptions -contains $token) {
            if ($index + 1 -ge $Tokens.Count -or $Tokens[$index + 1].StartsWith('-')) {
                $ambiguous = $true
                continue
            }
            $parsed = Get-PathOptionReferences $token $Tokens[$index + 1]
            foreach ($reference in $parsed.References) {
                Add-PathReference $references $reference
            }
            if ($parsed.Ambiguous) {
                $ambiguous = $true
            }
            $index++
            continue
        }

        if ($valueOptions -contains $token) {
            if ($index + 1 -ge $Tokens.Count -or $Tokens[$index + 1].StartsWith('-')) {
                $ambiguous = $true
                continue
            }
            $index++
            continue
        }

        if ($token.StartsWith('-')) {
            continue
        }

        Add-PathReference $references $token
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
        [string]$WorktreePath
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

    foreach ($reference in $pathReferences.References) {
        if (-not (Test-AbsolutePathText $reference)) {
            return 'unknown'
        }
        try {
            if (Test-PathReferencesWorktree $reference $WorktreePath) {
                return 'matched'
            }
        }
        catch {
            return 'unknown'
        }
    }
    return 'unrelated'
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
            $relation = Get-ProcessWorktreeRelation $commandLine $target.Worktree
            if ($relation -eq 'matched') {
                throw ("Refusing to clean {0}: {1} process {2} references this worktree." -f `
                    $target.Worktree, $processName, $processId)
            }
            if ($relation -eq 'unknown') {
                throw (("Refusing to clean {0}: cannot prove {1} process {2} is unrelated " +
                    "(missing, ambiguous, or relative path reference).") -f `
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
