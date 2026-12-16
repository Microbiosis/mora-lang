[CmdletBinding()]
param(
    [string]$OutputDirectory = '',
    [switch]$SelfCheckOnly
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$RepositoryRoot = [System.IO.Path]::GetFullPath((Split-Path -Parent $PSScriptRoot))
$Utf8NoBom = New-Object System.Text.UTF8Encoding($false)
$Examples = @(
    'examples/llm_train_and_serve_e2e.mora',
    'examples/ai_compute_dag_and_autograd.mora',
    'examples/cloud_http_https_mcp.mora',
    'examples/ml_weights_safetensors_gguf.mora',
    'examples/hm_basic_demo.mora',
    'examples/lean_fbip_symbolic_ad_and_omega.mora'
)

function Write-Utf8File {
    param([string]$Path, [string]$Text)
    [System.IO.File]::WriteAllText($Path, $Text, $Utf8NoBom)
}

function Write-JsonFile {
    param([string]$Path, [object]$Value)
    Write-Utf8File $Path (($Value | ConvertTo-Json -Depth 8) + [Environment]::NewLine)
}

function Invoke-MeasuredProcess {
    param(
        [string]$FileName,
        [string]$Arguments,
        [string]$WorkingDirectory,
        [string]$StdoutPath = '',
        [string]$StderrPath = ''
    )

    $startInfo = New-Object System.Diagnostics.ProcessStartInfo
    $startInfo.FileName = $FileName
    $startInfo.Arguments = $Arguments
    $startInfo.WorkingDirectory = $WorkingDirectory
    $startInfo.UseShellExecute = $false
    $startInfo.CreateNoWindow = $true
    $startInfo.RedirectStandardOutput = $true
    $startInfo.RedirectStandardError = $true
    $startInfo.StandardOutputEncoding = [System.Text.Encoding]::UTF8
    $startInfo.StandardErrorEncoding = [System.Text.Encoding]::UTF8

    $process = New-Object System.Diagnostics.Process
    $process.StartInfo = $startInfo
    $stdoutStream = $null
    $stderrStream = $null
    $stdoutTask = $null
    $stderrTask = $null
    $stdout = ''
    $stderr = ''
    $stopwatch = [System.Diagnostics.Stopwatch]::StartNew()
    try {
        if (-not $process.Start()) {
            throw "Failed to start $FileName"
        }

        # Retain the native handle and follow the Process.PeakWorkingSet64 usage
        # pattern: refresh while the child is alive, then read the cached peak
        # after WaitForExit. Refreshing after exit discards the usable value.
        $null = $process.Handle
        if ($StdoutPath) {
            $stdoutStream = [System.IO.File]::Create($StdoutPath)
            $stdoutTask = $process.StandardOutput.BaseStream.CopyToAsync($stdoutStream)
        }
        else {
            $stdoutTask = $process.StandardOutput.ReadToEndAsync()
        }
        if ($StderrPath) {
            $stderrStream = [System.IO.File]::Create($StderrPath)
            $stderrTask = $process.StandardError.BaseStream.CopyToAsync($stderrStream)
        }
        else {
            $stderrTask = $process.StandardError.ReadToEndAsync()
        }

        $observedPeak = [int64]0
        # Sample once immediately after launch so short-lived examples do not
        # finish before the first WaitForExit slice and read zero after exit.
        $process.Refresh()
        $initialSample = [int64]$process.PeakWorkingSet64
        if ($initialSample -gt $observedPeak) {
            $observedPeak = $initialSample
        }
        while (-not $process.WaitForExit(10)) {
            $process.Refresh()
            $sample = [int64]$process.PeakWorkingSet64
            if ($sample -gt $observedPeak) {
                $observedPeak = $sample
            }
        }
        $stopwatch.Stop()
        $stdout = $stdoutTask.GetAwaiter().GetResult()
        $stderr = $stderrTask.GetAwaiter().GetResult()
        $exitCode = [int]$process.ExitCode
        $peakAfterExit = [int64]$process.PeakWorkingSet64
        $peakWorkingSet = $peakAfterExit
        if ($observedPeak -gt $peakWorkingSet) {
            $peakWorkingSet = $observedPeak
        }
        if ($peakWorkingSet -le 0) {
            throw "Process $FileName recorded zero PeakWorkingSet64 both while alive and after exit."
        }

        return [pscustomobject]@{
            FileName = $FileName
            Arguments = $Arguments
            ExitCode = $exitCode
            ElapsedSeconds = $stopwatch.Elapsed.TotalSeconds
            PeakWorkingSet64 = $peakWorkingSet
            PeakWorkingSet64AfterExit = $peakAfterExit
            ObservedPeakWorkingSet64 = $observedPeak
            StdoutPath = $StdoutPath
            StderrPath = $StderrPath
            Stdout = $stdout
            Stderr = $stderr
        }
    }
    finally {
        if ($null -ne $stdoutStream) { $stdoutStream.Dispose() }
        if ($null -ne $stderrStream) { $stderrStream.Dispose() }
        $process.Dispose()
    }
}

function Format-ElapsedSeconds {
    param([double]$Seconds)
    return $Seconds.ToString('0.0000000', [System.Globalization.CultureInfo]::InvariantCulture)
}

function Format-Mebibytes {
    param([int64]$Bytes)
    return ($Bytes / 1048576.0).ToString('0.000', [System.Globalization.CultureInfo]::InvariantCulture)
}

function Invoke-SelfCheck {
    $powerShellPath = (Get-Process -Id $PID).Path
    $arguments = '-NoProfile -NonInteractive -Command "Start-Sleep -Milliseconds 250"'
    $measurement = Invoke-MeasuredProcess $powerShellPath $arguments $RepositoryRoot
    if ($measurement.ExitCode -ne 0) {
        throw "Self-check child exited with code $($measurement.ExitCode)."
    }
    if ($measurement.PeakWorkingSet64 -le 0) {
        throw 'Self-check child recorded zero peak working set.'
    }
    return $measurement
}

$selfCheck = Invoke-SelfCheck
Write-Output "SELF_CHECK_EXIT_CODE=$($selfCheck.ExitCode)"
Write-Output "SELF_CHECK_PEAK_WORKING_SET_BYTES=$($selfCheck.PeakWorkingSet64)"
Write-Output 'SELF_CHECK_PASS'
if ($SelfCheckOnly) {
    return
}

if ([string]::IsNullOrWhiteSpace($OutputDirectory)) {
    $runName = [DateTimeOffset]::UtcNow.ToString('yyyyMMddTHHmmssfffZ')
    $OutputDirectory = Join-Path $RepositoryRoot ('target/example-memory-measurement/' + $runName)
}
elseif (-not [System.IO.Path]::IsPathRooted($OutputDirectory)) {
    $OutputDirectory = Join-Path $RepositoryRoot $OutputDirectory
}
$OutputDirectory = [System.IO.Path]::GetFullPath($OutputDirectory)
[System.IO.Directory]::CreateDirectory($OutputDirectory) | Out-Null

$gitHead = (& git -C $RepositoryRoot rev-parse HEAD).Trim()
if ($LASTEXITCODE -ne 0) {
    throw 'git rev-parse HEAD failed.'
}
$gitStatus = (& git -C $RepositoryRoot status --porcelain)
if ($LASTEXITCODE -ne 0) {
    throw 'git status --porcelain failed.'
}
$gitDirty = -not [string]::IsNullOrWhiteSpace(($gitStatus -join [Environment]::NewLine))

$cargoPath = (Get-Command cargo -CommandType Application -ErrorAction Stop).Source
$buildStdout = Join-Path $OutputDirectory 'build.stdout.log'
$buildStderr = Join-Path $OutputDirectory 'build.stderr.log'
$build = Invoke-MeasuredProcess $cargoPath 'build --release --bin mora' $RepositoryRoot $buildStdout $buildStderr
Write-JsonFile (Join-Path $OutputDirectory 'build.measurement.json') $build
if ($build.ExitCode -ne 0) {
    throw "cargo build --release --bin mora exited with code $($build.ExitCode). Raw logs: $OutputDirectory"
}

$binaryPath = Join-Path $RepositoryRoot 'target/release/mora.exe'
if (-not (Test-Path -LiteralPath $binaryPath -PathType Leaf)) {
    throw "Release binary does not exist: $binaryPath"
}
$binaryHash = (Get-FileHash -LiteralPath $binaryPath -Algorithm SHA256).Hash
Write-JsonFile (Join-Path $OutputDirectory 'self-check.measurement.json') $selfCheck

$exampleRecords = New-Object 'System.Collections.Generic.List[object]'
foreach ($example in $Examples) {
    $stem = [System.IO.Path]::GetFileNameWithoutExtension($example)
    $stdoutPath = Join-Path $OutputDirectory ($stem + '.stdout.log')
    $stderrPath = Join-Path $OutputDirectory ($stem + '.stderr.log')
    $measurement = Invoke-MeasuredProcess $binaryPath ('"' + $example + '"') $RepositoryRoot $stdoutPath $stderrPath
    $record = [pscustomobject]@{
        Example = $example
        ExitCode = $measurement.ExitCode
        ElapsedSeconds = $measurement.ElapsedSeconds
        PeakWorkingSet64 = $measurement.PeakWorkingSet64
        PeakWorkingSet64AfterExit = $measurement.PeakWorkingSet64AfterExit
        ObservedPeakWorkingSet64 = $measurement.ObservedPeakWorkingSet64
        StdoutPath = [System.IO.Path]::GetFileName($stdoutPath)
        StderrPath = [System.IO.Path]::GetFileName($stderrPath)
    }
    Write-JsonFile (Join-Path $OutputDirectory ($stem + '.measurement.json')) $record
    $exampleRecords.Add($record)
    Write-Output "MEASUREMENT $example exit=$($record.ExitCode) wall=$(Format-ElapsedSeconds $record.ElapsedSeconds)s peak=$($record.PeakWorkingSet64)"
    if ($measurement.ExitCode -ne 0) {
        throw "$example exited with code $($measurement.ExitCode). Raw logs: $OutputDirectory"
    }
}

$generatedAt = [DateTimeOffset]::UtcNow.ToString('o')
$aggregate = [pscustomobject]@{
    GeneratedAtUtc = $generatedAt
    Worktree = $RepositoryRoot
    GitHead = $gitHead
    GitDirty = $gitDirty
    BinaryPath = $binaryPath
    BinarySha256 = $binaryHash
    BuildCommand = 'cargo build --release --bin mora'
    Build = $build
    SelfCheck = $selfCheck
    Examples = @($exampleRecords.ToArray())
    Result = 'PASS'
}
Write-JsonFile (Join-Path $OutputDirectory 'measurements.json') $aggregate

$summaryLines = New-Object 'System.Collections.Generic.List[string]'
$summaryLines.Add('# Example peak-memory measurement')
$summaryLines.Add('')
$summaryLines.Add("- Generated at UTC: $generatedAt")
$summaryLines.Add("- Worktree: $RepositoryRoot")
$summaryLines.Add("- HEAD: $gitHead")
$summaryLines.Add("- Worktree dirty at measurement: $gitDirty")
$summaryLines.Add("- Binary: $binaryPath")
$summaryLines.Add("- Binary SHA-256: $binaryHash")
$summaryLines.Add('- Build command: `cargo build --release --bin mora`')
$summaryLines.Add("- Build: exit $($build.ExitCode); wall $(Format-ElapsedSeconds $build.ElapsedSeconds)s; PeakWorkingSet64 $($build.PeakWorkingSet64) bytes")
$summaryLines.Add("- Self-check: exit $($selfCheck.ExitCode); PeakWorkingSet64 $($selfCheck.PeakWorkingSet64) bytes")
$summaryLines.Add("- Result: PASS; all $($exampleRecords.Count) examples exited 0 and recorded non-zero PeakWorkingSet64.")
$summaryLines.Add('')
$summaryLines.Add('| Example | Exit | Wall (s) | PeakWorkingSet64 (bytes) | Peak (MiB) | Raw stdout | Raw stderr |')
$summaryLines.Add('|---|---:|---:|---:|---:|---|---|')
foreach ($record in $exampleRecords) {
    $summaryLines.Add("| ``$($record.Example)`` | $($record.ExitCode) | $(Format-ElapsedSeconds $record.ElapsedSeconds) | $($record.PeakWorkingSet64) | $(Format-Mebibytes $record.PeakWorkingSet64) | ``$($record.StdoutPath)`` | ``$($record.StderrPath)`` |")
}
$summaryLines.Add('')
$summaryLines.Add('`PeakWorkingSet64` is sampled from the direct `System.Diagnostics.Process` child while it is alive and read again after `WaitForExit`. The reported value is the maximum non-zero property sample; the raw after-exit property value is preserved in each JSON record and is never presented as a zero measurement.')
$summaryPath = Join-Path $OutputDirectory 'summary.md'
Write-Utf8File $summaryPath ($summaryLines -join [Environment]::NewLine)
Write-Output "SUMMARY_PATH=$summaryPath"
Write-Output 'MEASUREMENT_PASS'
