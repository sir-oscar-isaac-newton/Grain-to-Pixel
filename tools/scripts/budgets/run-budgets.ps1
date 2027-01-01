<#
.SYNOPSIS
  Runs the budget measurements of crates/gtp-app/tests/budgets.rs, optionally on fewer cores, and
  measures the peak memory of an export from outside its process.
.DESCRIPTION
  Builds the test in release and runs its binary. The inputs are the environment variables the test
  names: GTP_BUDGET_SCANS (folder of scans with infrared), GTP_BUDGET_TRIPLETS (folder of NEFs),
  optionally GTP_BUDGET_SCAN and GTP_BUDGET_RUNS.

  -Cores 4 pins this process, and so every process it starts, to the first 4 cores, and sets
  RAYON_NUM_THREADS to their threads, since rayon does not look at the affinity on Windows.

  -ExportMemory measures the peak working set and the peak private bytes (the operating system's
  own peak counters) of a process that only exports one frame.
.EXAMPLE
  tools/scripts/budgets/run-budgets.ps1 -Cores 4 -Filter develop_a_scan
.EXAMPLE
  tools/scripts/budgets/run-budgets.ps1 -ExportMemory
#>
[CmdletBinding()]
param(
  # 0 is all of them.
  [ValidateRange(0, 64)][int]$Cores = 0,
  # Part of a test name; empty runs every measurement.
  [string]$Filter = '',
  [switch]$ExportMemory,
  [int]$MemoryRuns = 3
)
$ErrorActionPreference = 'Stop'
$root = (Resolve-Path (Join-Path $PSScriptRoot '../../..')).Path

Push-Location $root
try {
  # cargo reports progress on stderr; only its JSON on stdout is read.
  $ErrorActionPreference = 'Continue'
  $messages = cargo test -p gtp-app --release --test budgets --no-run -j 5 --message-format=json
  $ErrorActionPreference = 'Stop'
  if ($LASTEXITCODE -ne 0) { throw 'the build failed' }
} finally {
  Pop-Location
}
$exe = $messages |
  ForEach-Object { $_ | ConvertFrom-Json } |
  Where-Object { $_.reason -eq 'compiler-artifact' -and $_.target.name -eq 'budgets' -and $_.executable } |
  Select-Object -Last 1 -ExpandProperty executable
if (-not $exe) { throw 'the test binary was not found' }

$processors = @(Get-CimInstance Win32_Processor)
$physical = ($processors | Measure-Object NumberOfCores -Sum).Sum
$perCore = ($processors | Measure-Object NumberOfLogicalProcessors -Sum).Sum / $physical
if ($Cores -gt $physical) { throw "this machine has $physical cores" }
$limited = $Cores -gt 0 -and $Cores -lt $physical
if ($limited -and $perCore -ne [math]::Floor($perCore)) { throw 'the cores have different numbers of threads' }

$self = Get-Process -Id $PID
$before = $self.ProcessorAffinity
$threads = $env:RAYON_NUM_THREADS
if ($limited) {
  # The threads of a core are logical processors next to each other.
  if ($perCore * $Cores -gt 63) { throw 'more than 63 threads cannot be pinned' }
  $self.ProcessorAffinity = [IntPtr]([int64]::MaxValue -shr [int](63 - $perCore * $Cores))
  $env:RAYON_NUM_THREADS = [string]($perCore * $Cores)
}

# Starts the test binary on one test and returns the process.
function Start-Budget([string[]]$Arguments, [string]$Log) {
  $options = @{ FilePath = $exe; ArgumentList = $Arguments; PassThru = $true; NoNewWindow = $true }
  if ($Log) { $options.RedirectStandardError = $Log; $options.RedirectStandardOutput = "$Log.out" }
  $process = Start-Process @options
  $null = $process.Handle  # Keeps the exit code readable.
  Write-Host ('budget | process affinity mask 0x{0:X}' -f [int64]$process.ProcessorAffinity)
  return $process
}

function Get-Median([double[]]$Values) {
  $sorted = @($Values | Sort-Object)
  $n = $sorted.Count
  return ($sorted[[math]::Floor(($n - 1) / 2)] + $sorted[[math]::Floor($n / 2)]) / 2
}

function Measure-ExportMemory {
  $dir = Join-Path ([IO.Path]::GetTempPath()) ('gtp-budget-memory-' + [guid]::NewGuid().ToString('N'))
  New-Item -ItemType Directory $dir | Out-Null
  $env:GTP_BUDGET_LIBRARY = $dir
  try {
    foreach ($recipe in 'auto', 'every_tool') {
      $env:GTP_BUDGET_RECIPE = $recipe
      Remove-Item (Join-Path $dir 'library') -Recurse -Force -ErrorAction SilentlyContinue
      $prepare = Start-Budget @('--ignored', '--nocapture', '--exact', 'prepare_the_export_memory_library')
      $prepare.WaitForExit()
      if ($prepare.ExitCode -ne 0) { throw 'preparing the library failed' }
      foreach ($format in 'tiff16', 'jpeg') {
        $env:GTP_BUDGET_FORMAT = $format
        $working = @()
        $private = @()
        for ($run = 0; $run -lt $MemoryRuns; $run++) {
          $log = Join-Path $dir 'run.log'
          $process = Start-Budget @('--ignored', '--nocapture', '--exact', 'export_for_peak_memory') $log
          $peakWorking = 0
          $peakPrivate = 0
          while (-not $process.HasExited) {
            $process.Refresh()
            # The counters are peaks the system keeps, so the last reading holds them; the test
            # waits after the export so that one is made.
            try {
              $peakWorking = [math]::Max($peakWorking, $process.PeakWorkingSet64)
              $peakPrivate = [math]::Max($peakPrivate, $process.PeakPagedMemorySize64)
            } catch { }
            Start-Sleep -Milliseconds 50
          }
          $process.WaitForExit()
          if ($process.ExitCode -ne 0) { Get-Content $log; throw 'the export failed' }
          Get-Content $log | Where-Object { $_ -like '*memory run export*' } | Write-Host
          $working += $peakWorking
          $private += $peakPrivate
        }
        foreach ($figure in @(@('peak working set', $working), @('peak private bytes', $private))) {
          $median = Get-Median $figure[1]
          $worst = ($figure[1] | Measure-Object -Maximum).Maximum
          Write-Host ('budget | export memory, {0}, {1}: {2}: median {3:N0} MB ({4:N2} GiB), worst {5:N0} MB ({6:N2} GiB), n={7}' -f `
              $format, $recipe, $figure[0], ($median / 1e6), ($median / 1GB), ($worst / 1e6), ($worst / 1GB), $MemoryRuns)
        }
      }
    }
  } finally {
    Remove-Item $dir -Recurse -Force -ErrorAction SilentlyContinue
    Remove-Item Env:GTP_BUDGET_LIBRARY, Env:GTP_BUDGET_RECIPE, Env:GTP_BUDGET_FORMAT -ErrorAction SilentlyContinue
  }
}

try {
  if ($ExportMemory) {
    Measure-ExportMemory
  } else {
    $arguments = @('--ignored', '--nocapture', '--test-threads=1')
    if ($Filter) { $arguments += $Filter }
    $process = Start-Budget $arguments
    $process.WaitForExit()
    if ($process.ExitCode -ne 0) { throw "the measurements failed with code $($process.ExitCode)" }
  }
} finally {
  if ($limited) {
    $self.ProcessorAffinity = $before
    $env:RAYON_NUM_THREADS = $threads
  }
}
