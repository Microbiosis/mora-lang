[CmdletBinding()]
param(
    [string]$PlanPath = (Join-Path (Split-Path -Parent $PSScriptRoot) 'docs/superpowers/plans/2026-12-04-frontend-type-system-rewrite.md'),
    [string]$TaskId,
    [string]$ReportPath,
    [string]$ReviewVerdict = 'clean',
    [string]$Worktree = (Get-Location).Path,
    [string]$LogPath = 'target/plan-task-gate.log',
    [switch]$ValidateOnly
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$RepositoryRoot = [System.IO.Path]::GetFullPath((Split-Path -Parent $PSScriptRoot))
$Utf8NoBom = New-Object System.Text.UTF8Encoding($false)
$ResolvedWorktree = ''
$ResolvedPlanPath = ''
$ResolvedReportPath = ''
$ResolvedLogPath = ''
$GateProfile = ''
$CommandRecords = New-Object 'System.Collections.Generic.List[object]'
$LogWriteAllowed = $false
$LogWriteFailed = $false

function Resolve-GatePath {
    param([string]$Path)

    if ([string]::IsNullOrWhiteSpace($Path)) {
        throw 'A required path is empty.'
    }
    if ([System.IO.Path]::IsPathRooted($Path)) {
        return [System.IO.Path]::GetFullPath($Path)
    }
    return [System.IO.Path]::GetFullPath((Join-Path $ResolvedWorktree $Path))
}

function Test-PathInsideWorktree {
    param([string]$Path)

    $worktreePrefix = $ResolvedWorktree.TrimEnd([char[]]@('\', '/')) + '\'
    return $Path.Equals($ResolvedWorktree, [System.StringComparison]::OrdinalIgnoreCase) -or
        $Path.StartsWith($worktreePrefix, [System.StringComparison]::OrdinalIgnoreCase)
}

function Split-TopLevelCommas {
    param([string]$Text)

    $parts = New-Object 'System.Collections.Generic.List[string]'
    $start = 0
    $depth = 0
    for ($index = 0; $index -lt $Text.Length; $index++) {
        $character = $Text[$index]
        if ($character -eq '{') {
            $depth++
        }
        elseif ($character -eq '}') {
            $depth--
            if ($depth -lt 0) {
                throw "Unbalanced brace pattern: $Text"
            }
        }
        elseif ($character -eq ',' -and $depth -eq 0) {
            $parts.Add($Text.Substring($start, $index - $start).Trim())
            $start = $index + 1
        }
    }
    if ($depth -ne 0) {
        throw "Unbalanced brace pattern: $Text"
    }
    $parts.Add($Text.Substring($start).Trim())
    foreach ($part in $parts) {
        if ([string]::IsNullOrWhiteSpace($part)) {
            throw "Empty path in pattern: $Text"
        }
    }
    return $parts.ToArray()
}

function Expand-BracePattern {
    param([string]$Pattern)

    $open = $Pattern.IndexOf('{')
    if ($open -lt 0) {
        if ($Pattern.Contains('}')) {
            throw "Unbalanced brace pattern: $Pattern"
        }
        return @($Pattern)
    }

    $depth = 0
    $close = -1
    for ($index = $open; $index -lt $Pattern.Length; $index++) {
        if ($Pattern[$index] -eq '{') {
            $depth++
        }
        elseif ($Pattern[$index] -eq '}') {
            $depth--
            if ($depth -eq 0) {
                $close = $index
                break
            }
        }
    }
    if ($close -lt 0) {
        throw "Unbalanced brace pattern: $Pattern"
    }

    $prefix = $Pattern.Substring(0, $open)
    $inner = $Pattern.Substring($open + 1, $close - $open - 1)
    $suffix = $Pattern.Substring($close + 1)
    $expanded = New-Object 'System.Collections.Generic.List[string]'
    foreach ($alternative in (Split-TopLevelCommas $inner)) {
        foreach ($expandedAlternative in (Expand-BracePattern $alternative)) {
            foreach ($expandedSuffix in (Expand-BracePattern $suffix)) {
                $expanded.Add($prefix + $expandedAlternative + $expandedSuffix)
            }
        }
    }
    return $expanded.ToArray()
}

function Get-TaskSection {
    param([string]$PlanText)

    $lines = $PlanText -split "`r?`n"
    $headerPattern = '^###\s+Task\s+' + [regex]::Escape($TaskId) + '\s*:'
    $start = -1
    for ($index = 0; $index -lt $lines.Count; $index++) {
        if ($lines[$index] -match $headerPattern) {
            $start = $index
            break
        }
    }
    if ($start -lt 0) {
        throw "Task $TaskId was not found in the implementation plan."
    }

    $section = New-Object 'System.Collections.Generic.List[string]'
    for ($index = $start + 1; $index -lt $lines.Count; $index++) {
        if ($lines[$index] -match '^#{1,3}\s+') {
            break
        }
        $section.Add($lines[$index])
    }
    return ($section -join [Environment]::NewLine)
}

function Get-TaskGateProfile {
    param([string]$PlanText, [string]$Section)

    if ($Section -match '(?im)^\*\*Gate Profile:\*\*\s*(.*?)\s*$') {
        $profile = $Matches[1].Trim()
        if ($profile -ieq 'pre-R4-4') {
            return 'pre-R4-4'
        }
        if ($profile -ieq 'post-R4-4') {
            return 'post-R4-4'
        }
        throw "Task $TaskId has an invalid Gate Profile: $profile"
    }

    $taskIds = New-Object 'System.Collections.Generic.List[string]'
    foreach ($line in ($PlanText -split "`r?`n")) {
        if ($line -match '^###\s+Task\s+([^:\r\n]+)\s*:') {
            $taskIds.Add($Matches[1].Trim())
        }
    }

    $requestedIndex = -1
    $boundaryIndex = -1
    for ($index = 0; $index -lt $taskIds.Count; $index++) {
        if ($taskIds[$index] -ieq $TaskId) {
            $requestedIndex = $index
        }
        if ($taskIds[$index] -ieq 'R4-4') {
            $boundaryIndex = $index
        }
    }
    if ($boundaryIndex -lt 0) {
        throw 'The implementation plan has no Task R4-4 gate-profile boundary.'
    }
    if ($requestedIndex -lt $boundaryIndex) {
        return 'pre-R4-4'
    }
    return 'post-R4-4'
}

function Get-PathSpecs {
    param([string]$Payload)

    $pathSpecs = New-Object 'System.Collections.Generic.List[string]'
    $current = New-Object System.Text.StringBuilder
    $inBacktick = $false
    $parenthesisDepth = 0
    $braceDepth = 0
    $sawAnnotation = $false
    for ($index = 0; $index -lt $Payload.Length; $index++) {
        $character = $Payload[$index]
        if ($inBacktick) {
            if ($character -eq '`') {
                $inBacktick = $false
                continue
            }
            if ($parenthesisDepth -eq 0) {
                [void]$current.Append($character)
                if ($character -eq '{') {
                    $braceDepth++
                }
                elseif ($character -eq '}') {
                    $braceDepth--
                    if ($braceDepth -lt 0) {
                        throw "Unbalanced brace pattern: $Payload"
                    }
                }
            }
            continue
        }

        if ($parenthesisDepth -gt 0) {
            if ($character -eq '`') {
                $inBacktick = $true
            }
            elseif ($character -eq '(') {
                $parenthesisDepth++
            }
            elseif ($character -eq ')') {
                $parenthesisDepth--
            }
            continue
        }

        if ($character -eq '`') {
            $inBacktick = $true
        }
        elseif ($character -eq '(') {
            $parenthesisDepth = 1
            $sawAnnotation = $true
        }
        elseif ($character -eq ')') {
            throw "Unbalanced parenthetical annotation in Files entry: $Payload"
        }
        elseif ($character -eq ',' -and $braceDepth -eq 0) {
            $pathSpec = $current.ToString().Trim()
            if ([string]::IsNullOrWhiteSpace($pathSpec)) {
                throw "Empty path in pattern: $Payload"
            }
            $pathSpecs.Add($pathSpec)
            [void]$current.Clear()
        }
        else {
            [void]$current.Append($character)
            if ($character -eq '{') {
                $braceDepth++
            }
            elseif ($character -eq '}') {
                $braceDepth--
                if ($braceDepth -lt 0) {
                    throw "Unbalanced brace pattern: $Payload"
                }
            }
        }
    }

    if ($inBacktick) {
        throw "Unbalanced backtick in Files entry: $Payload"
    }
    if ($parenthesisDepth -ne 0) {
        throw "Unbalanced parenthetical annotation in Files entry: $Payload"
    }
    if ($braceDepth -ne 0) {
        throw "Unbalanced brace pattern: $Payload"
    }

    $pathSpec = $current.ToString().Trim()
    if ([string]::IsNullOrWhiteSpace($pathSpec)) {
        if ($sawAnnotation -and $pathSpecs.Count -eq 0) {
            throw "Files entry has no path outside parenthetical annotations: $Payload"
        }
        throw "Empty path in pattern: $Payload"
    }
    $pathSpecs.Add($pathSpec)
    return $pathSpecs.ToArray()
}

function Get-FileEntries {
    param([string]$Section)

    $entries = New-Object 'System.Collections.Generic.List[object]'
    $inFiles = $false
    foreach ($line in ($Section -split "`r?`n")) {
        if ($line -match '^\*\*Files:\*\*\s*$') {
            $inFiles = $true
            continue
        }
        if (-not $inFiles) {
            continue
        }
        if ($line -match '^\*\*' -or $line -match '^#{1,3}\s+') {
            break
        }
        if ($line -notmatch '^-\s+(Create|Modify|Test|Delete)\s*:\s*(.*)$') {
            continue
        }

        $action = $Matches[1]
        $payload = $Matches[2].Trim()
        $pathSpecs = @(Get-PathSpecs $payload)
        foreach ($pathSpec in $pathSpecs) {
            $entries.Add([pscustomobject]@{ Action = $action; Path = $pathSpec })
        }
    }
    if (-not $inFiles) {
        throw "Task $TaskId has no **Files:** section."
    }
    return $entries.ToArray()
}

function Get-RequiredPaths {
    param([object[]]$Entries)

    $required = New-Object 'System.Collections.Generic.List[object]'
    foreach ($entry in $Entries) {
        if ($entry.Action -eq 'Delete') {
            continue
        }
        $path = $entry.Path.Trim()
        if ($path -ieq 'none' -or $path -ieq 'all targets') {
            continue
        }
        $path = $path -replace '::.*$', ''
        foreach ($expanded in (Expand-BracePattern $path)) {
            if ($expanded -ieq 'none' -or $expanded -ieq 'all targets') {
                continue
            }
            $required.Add([pscustomobject]@{ Action = $entry.Action; Path = $expanded })
        }
    }
    return $required.ToArray()
}

function Convert-GlobToRegex {
    param([string]$Pattern)

    $pattern = $Pattern.Replace('\', '/')
    $builder = New-Object System.Text.StringBuilder
    [void]$builder.Append('^')
    for ($index = 0; $index -lt $pattern.Length; $index++) {
        $character = $pattern[$index]
        if ($character -eq '*' -and $index + 1 -lt $pattern.Length -and $pattern[$index + 1] -eq '*') {
            if ($index + 2 -lt $pattern.Length -and $pattern[$index + 2] -eq '/') {
                [void]$builder.Append('(?:.*/)?')
                $index += 2
            }
            else {
                [void]$builder.Append('.*')
                $index++
            }
        }
        elseif ($character -eq '*') {
            [void]$builder.Append('[^/]*')
        }
        elseif ($character -eq '?') {
            [void]$builder.Append('[^/]')
        }
        else {
            [void]$builder.Append([regex]::Escape($character.ToString()))
        }
    }
    [void]$builder.Append('$')
    return $builder.ToString()
}

function Test-GlobPath {
    param([string]$Pattern)

    $normalized = $Pattern.Replace('\', '/')
    $wildcard = $normalized.IndexOfAny([char[]]@('*', '?'))
    if ($wildcard -lt 0) {
        return Test-Path -LiteralPath (Join-Path $ResolvedWorktree $Pattern)
    }

    $prefix = $normalized.Substring(0, $wildcard)
    $lastSlash = $prefix.LastIndexOf('/')
    $baseRelative = if ($lastSlash -ge 0) { $prefix.Substring(0, $lastSlash) } else { '' }
    $basePath = if ([string]::IsNullOrEmpty($baseRelative)) {
        $ResolvedWorktree
    }
    else {
        Join-Path $ResolvedWorktree $baseRelative
    }
    if (-not (Test-Path -LiteralPath $basePath -PathType Container)) {
        return $false
    }

    $regex = [regex]::new((Convert-GlobToRegex $normalized), [System.Text.RegularExpressions.RegexOptions]::IgnoreCase)
    foreach ($entry in [System.IO.Directory]::EnumerateFileSystemEntries(
            $basePath,
            '*',
            [System.IO.SearchOption]::AllDirectories)) {
        $relative = $entry.Substring($ResolvedWorktree.Length).TrimStart([char[]]@('\', '/')).Replace('\', '/')
        if ($regex.IsMatch($relative)) {
            return $true
        }
    }
    return $false
}

function Test-RequiredPath {
    param([string]$Pattern)

    if ([System.IO.Path]::IsPathRooted($Pattern)) {
        throw "Plan path must be worktree-relative: $Pattern"
    }
    $normalized = $Pattern.Replace('/', '\')
    $directoryPattern = '^(.*)[\\/]\*\*$'
    $isDirectoryGlob = $normalized -match $directoryPattern
    $hasWildcard = $normalized.Contains('*') -or $normalized.Contains('?')
    $pathToResolve = $normalized
    if ($isDirectoryGlob) {
        $pathToResolve = $Matches[1]
    }
    elseif ($hasWildcard) {
        $wildcard = $normalized.IndexOfAny([char[]]@('*', '?'))
        $prefix = $normalized.Substring(0, $wildcard)
        $lastSeparator = $prefix.LastIndexOfAny([char[]]@('\', '/'))
        $pathToResolve = if ($lastSeparator -ge 0) { $prefix.Substring(0, $lastSeparator) } else { '.' }
    }

    $fullPath = [System.IO.Path]::GetFullPath((Join-Path $ResolvedWorktree $pathToResolve))
    $worktreePrefix = $ResolvedWorktree.TrimEnd([char[]]@('\', '/')) + '\'
    if (-not $fullPath.Equals($ResolvedWorktree, [System.StringComparison]::OrdinalIgnoreCase) -and
        -not $fullPath.StartsWith($worktreePrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
        throw "Plan path escapes the worktree: $Pattern"
    }

    if ($isDirectoryGlob) {
        return Test-Path -LiteralPath $fullPath -PathType Container
    }
    if ($hasWildcard) {
        return Test-GlobPath $normalized
    }
    return Test-Path -LiteralPath $fullPath
}

function Add-CommandRecord {
    param([string]$CommandText, [string]$ExitCode, [string]$OutputText)

    $CommandRecords.Add([pscustomobject]@{
        Command = $CommandText
        ExitCode = $ExitCode
        Output = $OutputText
    })
}

function Invoke-GateCommand {
    param([string]$File, [string[]]$Arguments, [string]$CommandText)

    $outputLines = @()
    $exitCode = -1
    $previousErrorActionPreference = $ErrorActionPreference
    $ErrorActionPreference = 'Continue'
    try {
        $null = Get-Command $File -ErrorAction Stop
        Push-Location -LiteralPath $ResolvedWorktree
        try {
            $global:LASTEXITCODE = $null
            $outputLines = @(& $File @Arguments 2>&1)
            $exitCode = if ($null -eq $LASTEXITCODE) { -1 } else { [int]$LASTEXITCODE }
        }
        finally {
            Pop-Location
        }
    }
    catch {
        $outputLines = @($_.Exception.Message)
        $exitCode = -1
    }
    finally {
        $ErrorActionPreference = $previousErrorActionPreference
    }

    $outputText = (($outputLines | ForEach-Object { $_.ToString() }) -join [Environment]::NewLine).Trim()
    Add-CommandRecord $CommandText ([string]$exitCode) $outputText
    return [pscustomobject]@{ ExitCode = $exitCode; Output = $outputText }
}

function Write-GateLog {
    param([string]$Result, [string]$ErrorText)

    if (-not $LogWriteAllowed) {
        return
    }
    $logDirectory = [System.IO.Path]::GetDirectoryName($ResolvedLogPath)
    if (-not [string]::IsNullOrEmpty($logDirectory)) {
        [System.IO.Directory]::CreateDirectory($logDirectory) | Out-Null
    }

    $lines = New-Object 'System.Collections.Generic.List[string]'
    $lines.Add('[' + [DateTimeOffset]::UtcNow.ToString('o') + ']')
    $lines.Add("TaskId: $TaskId")
    $lines.Add("PlanPath: $ResolvedPlanPath")
    $lines.Add("ReportPath: $ResolvedReportPath")
    $lines.Add("ReviewVerdict: $ReviewVerdict")
    $lines.Add("Worktree: $ResolvedWorktree")
    $lines.Add("GateProfile: $GateProfile")
    $lines.Add("ValidateOnly: $ValidateOnly")
    foreach ($record in $CommandRecords) {
        $lines.Add("Command: $($record.Command)")
        $lines.Add("ExitCode: $($record.ExitCode)")
        if (-not [string]::IsNullOrWhiteSpace($record.Output)) {
            $lines.Add('Output:')
            $lines.Add($record.Output)
        }
    }
    $lines.Add("Result: $Result")
    if (-not [string]::IsNullOrWhiteSpace($ErrorText)) {
        $lines.Add("Error: $ErrorText")
    }
    $lines.Add('')
    [System.IO.File]::AppendAllText($ResolvedLogPath, ($lines -join [Environment]::NewLine), $Utf8NoBom)
}

try {
    if ([string]::IsNullOrWhiteSpace($Worktree)) {
        throw 'Worktree must not be empty.'
    }
    $ResolvedWorktree = [System.IO.Path]::GetFullPath($Worktree)
    if (-not (Test-Path -LiteralPath $ResolvedWorktree -PathType Container)) {
        throw "Worktree directory does not exist: $ResolvedWorktree"
    }

    $ResolvedPlanPath = Resolve-GatePath $PlanPath
    $ResolvedReportPath = if ([string]::IsNullOrWhiteSpace($ReportPath)) { '' } else { Resolve-GatePath $ReportPath }
    $ResolvedLogPath = Resolve-GatePath $LogPath
    if ($ValidateOnly) {
        $LogWriteAllowed = $true
    }
    elseif (Test-PathInsideWorktree $ResolvedLogPath) {
        $trimmedWorktree = $ResolvedWorktree.TrimEnd([char[]]@('\', '/'))
        $relativeLogPath = if ($ResolvedLogPath.Equals($ResolvedWorktree, [System.StringComparison]::OrdinalIgnoreCase)) {
            '.'
        }
        else {
            $ResolvedLogPath.Substring($trimmedWorktree.Length).TrimStart([char[]]@('\', '/'))
        }
        $relativeLogPath = $relativeLogPath.Replace('\', '/')
        $ignoreResult = Invoke-GateCommand 'git' @('check-ignore', '-q', '--', $relativeLogPath) "git check-ignore -q -- $relativeLogPath"
        if ($ignoreResult.ExitCode -ne 0) {
            throw "Gate log path inside the worktree is not ignored: $ResolvedLogPath"
        }
        $LogWriteAllowed = $true
    }
    else {
        $LogWriteAllowed = $true
    }

    if ([string]::IsNullOrWhiteSpace($TaskId)) {
        throw 'TaskId must not be empty.'
    }
    if ([string]::IsNullOrWhiteSpace($ReportPath)) {
        throw 'ReportPath must not be empty.'
    }
    if (-not (Test-Path -LiteralPath $ResolvedPlanPath -PathType Leaf)) {
        throw "Implementation plan does not exist: $ResolvedPlanPath"
    }

    $planText = [System.IO.File]::ReadAllText($ResolvedPlanPath)
    $section = Get-TaskSection $planText
    $GateProfile = Get-TaskGateProfile $planText $section
    if ($GateProfile -eq 'post-R4-4') {
        $docLinkHygienePath = Join-Path $ResolvedWorktree 'tests/doc_link_hygiene.rs'
        if (-not (Test-Path -LiteralPath $docLinkHygienePath -PathType Leaf)) {
            throw "Post-R4-4 gate requires tests/doc_link_hygiene.rs: $docLinkHygienePath"
        }
    }
    $entries = @(Get-FileEntries $section)
    $requiredPaths = @(Get-RequiredPaths $entries)
    $missingPaths = New-Object 'System.Collections.Generic.List[string]'
    foreach ($required in $requiredPaths) {
        if (-not (Test-RequiredPath $required.Path)) {
            $missingPaths.Add($required.Path)
        }
    }
    if ($missingPaths.Count -gt 0) {
        throw ('Missing required plan paths: ' + ($missingPaths -join ', '))
    }

    if (-not (Test-Path -LiteralPath $ResolvedReportPath -PathType Leaf)) {
        throw "Task report does not exist: $ResolvedReportPath"
    }
    $reportText = [System.IO.File]::ReadAllText($ResolvedReportPath)
    if ($reportText.IndexOf($TaskId, [System.StringComparison]::OrdinalIgnoreCase) -lt 0) {
        throw "Task report does not mention task ID ${TaskId}: $ResolvedReportPath"
    }
    $completionStatusPattern = '(?im)^\s*(?:[-*]\s*)?(?:Status\s*:\s*)?(INCOMPLETE|NOT\s+COMPLETE|COMPLETE)\b.*$'
    $completionStatuses = [regex]::Matches($reportText, $completionStatusPattern)
    $hasCompleteStatus = $false
    foreach ($statusMatch in $completionStatuses) {
        $status = $statusMatch.Groups[1].Value
        if ($status -match '^(?:INCOMPLETE|NOT\s+COMPLETE)$') {
            throw "Task report is marked INCOMPLETE or NOT COMPLETE: $ResolvedReportPath"
        }
        $hasCompleteStatus = $true
    }
    if (-not $hasCompleteStatus) {
        if ($reportText -match '(?i)\bINCOMPLETE\b|\bNOT\s+COMPLETE\b') {
            throw "Task report is marked INCOMPLETE or NOT COMPLETE: $ResolvedReportPath"
        }
        if ($reportText -notmatch '(?i)\bCOMPLETE\b') {
            throw "Task report is not marked COMPLETE: $ResolvedReportPath"
        }
    }
    if (-not [string]::Equals($ReviewVerdict.Trim(), 'clean', [System.StringComparison]::OrdinalIgnoreCase)) {
        throw "Review verdict must be clean; got '$ReviewVerdict'."
    }

    if ($ValidateOnly) {
        Add-CommandRecord '(not run; ValidateOnly)' 'not-run (ValidateOnly)' '<structural validation only>'
        Write-GateLog 'PASS' ''
    }
    else {
        $gitResult = Invoke-GateCommand 'git' @('status', '--porcelain') 'git status --porcelain'
        if ($gitResult.ExitCode -ne 0) {
            throw "git status failed with exit code $($gitResult.ExitCode): $($gitResult.Output)"
        }
        if (-not [string]::IsNullOrWhiteSpace($gitResult.Output)) {
            throw "Git worktree is not clean: $($gitResult.Output)"
        }

        if ($GateProfile -eq 'post-R4-4') {
            $architectureTests = @('core_architecture_guard', 'doc_link_hygiene', 'agent_context_authority')
        }
        else {
            $architectureTests = @('core_architecture_guard', 'agent_context_authority')
        }
        $architectureArguments = @('test')
        foreach ($test in $architectureTests) {
            $architectureArguments += @('--test', $test)
        }
        $architectureText = 'cargo ' + ($architectureArguments -join ' ')

        $commands = @(
            [pscustomobject]@{
                File = 'cargo'
                Arguments = @('fmt', '--all', '--', '--check')
                Text = 'cargo fmt --all -- --check'
            },
            [pscustomobject]@{
                File = 'cargo'
                Arguments = @('clippy', '--all-targets', '--all-features', '--', '-D', 'warnings')
                Text = 'cargo clippy --all-targets --all-features -- -D warnings'
            },
            [pscustomobject]@{
                File = 'cargo'
                Arguments = @('test', '--all-targets', '-j', '1', '--no-fail-fast')
                Text = 'cargo test --all-targets -j 1 --no-fail-fast'
            },
            [pscustomobject]@{
                File = 'cargo'
                Arguments = $architectureArguments
                Text = $architectureText
            }
        )
        $failures = New-Object 'System.Collections.Generic.List[string]'
        foreach ($command in $commands) {
            $result = Invoke-GateCommand $command.File $command.Arguments $command.Text
            if ($result.ExitCode -ne 0) {
                $failures.Add("$($command.Text) (exit code $($result.ExitCode))")
            }
        }
        if ($failures.Count -gt 0) {
            throw ('Gate commands failed: ' + ($failures -join '; '))
        }

        Write-GateLog 'PASS' ''
        $recordsBeforePostCheck = $CommandRecords.Count
        $postLogStatus = Invoke-GateCommand 'git' @('status', '--porcelain') 'git status --porcelain'
        if ($postLogStatus.ExitCode -ne 0) {
            throw "git status after writing the PASS log failed with exit code $($postLogStatus.ExitCode): $($postLogStatus.Output)"
        }
        if (-not [string]::IsNullOrWhiteSpace($postLogStatus.Output)) {
            throw "Git worktree became dirty after writing the PASS log: $($postLogStatus.Output)"
        }

        $postLogRecord = $CommandRecords[$recordsBeforePostCheck]
        $allRecords = $CommandRecords
        $CommandRecords = New-Object 'System.Collections.Generic.List[object]'
        $CommandRecords.Add($postLogRecord)
        try {
            Write-GateLog 'PASS' ''
        }
        finally {
            $CommandRecords = $allRecords
        }
    }
}
catch {
    $message = $_.Exception.Message
    if (-not $LogWriteFailed -and $LogWriteAllowed -and -not [string]::IsNullOrWhiteSpace($ResolvedLogPath)) {
        try {
            Write-GateLog 'FAIL' $message
        }
        catch {
            $LogWriteFailed = $true
        }
    }
    throw
}
