<#
.SYNOPSIS
  Reads the private bytes and working set of some processes every few milliseconds until a file
  appears, for measure-window.mjs. Prints "ready" once sampling and then one line of JSON: a list of
  samples, each with [private bytes, working set] per process in the order of -Ids.
#>
param(
  [Parameter(Mandatory)][string]$Ids,
  [Parameter(Mandatory)][string]$StopFile
)
$ErrorActionPreference = 'Stop'
Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class BudgetMemory {
  [StructLayout(LayoutKind.Sequential)]
  struct Counters {
    public uint cb, PageFaultCount;
    public UIntPtr PeakWorkingSetSize, WorkingSetSize, QuotaPeakPagedPoolUsage, QuotaPagedPoolUsage,
      QuotaPeakNonPagedPoolUsage, QuotaNonPagedPoolUsage, PagefileUsage, PeakPagefileUsage, PrivateUsage;
  }
  [DllImport("kernel32.dll", SetLastError = true)]
  public static extern IntPtr OpenProcess(uint access, bool inherit, int pid);
  [DllImport("psapi.dll", SetLastError = true)]
  static extern bool GetProcessMemoryInfo(IntPtr process, out Counters counters, uint size);
  public static long[] Read(IntPtr process) {
    Counters c;
    if (!GetProcessMemoryInfo(process, out c, (uint)Marshal.SizeOf(typeof(Counters))))
      return new long[] { 0, 0 };
    return new long[] { (long)c.PrivateUsage.ToUInt64(), (long)c.WorkingSetSize.ToUInt64() };
  }
}
'@
# PROCESS_QUERY_LIMITED_INFORMATION is enough to read the counters.
$handles = foreach ($id in $Ids.Split(',')) {
  $handle = [BudgetMemory]::OpenProcess(0x1000, $false, [int]$id)
  if ($handle -eq [IntPtr]::Zero) { throw "cannot open process $id" }
  $handle
}
$samples = New-Object System.Collections.Generic.List[string]
Write-Output 'ready'
do {
  $stop = Test-Path -LiteralPath $StopFile
  $one = foreach ($handle in $handles) { '[{0}]' -f ([BudgetMemory]::Read($handle) -join ',') }
  $samples.Add('[' + ($one -join ',') + ']')
  Start-Sleep -Milliseconds 5
} until ($stop)
Write-Output ('[' + ($samples -join ',') + ']')
