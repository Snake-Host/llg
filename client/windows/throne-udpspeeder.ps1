param(
    [Parameter(Position = 0)][string]$ClientTier = "",
    [Parameter(Position = 1)][string]$ServerTier = ""
)

$ErrorActionPreference = "Stop"

$ClientFec = @{
    "C0" = "1:0"
    "C1" = "1:1"
    "C2" = "1:5"
    "C3" = "1:10"
    "C4" = "1:20"
    "C5" = "1:50"
    "C6" = "1:100"
    "C7" = "1:200"
}
$ServerPort = @{
    "T0" = "33820"
    "T1" = "33821"
    "T2" = "33822"
    "T3" = "33823"
    "T4" = "33824"
    "T5" = "33825"
    "T6" = "33826"
    "T7" = "33827"
}

function Normalize-ClientTier {
    param([string]$Value)
    if ($ClientFec.ContainsKey($Value)) {
        return $Value
    }
    if ($Value -match '^T([0-7])$' -and $ClientFec.ContainsKey("C" + $Matches[1])) {
        return "C" + $Matches[1]
    }
    return ""
}

if ([string]::IsNullOrWhiteSpace($ServerTier)) {
    $normalized = Normalize-ClientTier $ClientTier
    if ($normalized -ne "") {
        $ClientTier = $normalized
        $ServerTier = "T" + $normalized.Substring(1)
    }
}
else {
    $normalized = Normalize-ClientTier $ClientTier
    if ($normalized -ne "") {
        $ClientTier = $normalized
    }
}
if (-not $ClientFec.ContainsKey($ClientTier) -or -not $ServerPort.ContainsKey($ServerTier)) {
    [Console]::Error.WriteLine("throne-udpspeeder: usage: <client-tier C0..C7> <server-tier T0..T7>")
    exit 2
}

$fec = $ClientFec[$ClientTier]
$vpsPort = $ServerPort[$ServerTier]
$root = $PSScriptRoot
$clientDir = Split-Path $root -Parent
$binDir = Join-Path $root "bin"
$speedExe = Join-Path $binDir "speederv2.exe"
$singExe = Join-Path $binDir "sing-box.exe"
$configPath = Join-Path $clientDir "config\dummy-socks.json"
$endpointPath = Join-Path $clientDir "config\endpoint.json"
$vpsAddr = $env:UDPSPEEDER_VPS_ADDR
if ([string]::IsNullOrWhiteSpace($vpsAddr) -and (Test-Path -LiteralPath $endpointPath)) {
    try {
        $endpointCfg = Get-Content -Raw -LiteralPath $endpointPath | ConvertFrom-Json
        if ($endpointCfg.vps_addr) { $vpsAddr = [string]$endpointCfg.vps_addr }
    }
    catch {
    }
}
if ([string]::IsNullOrWhiteSpace($vpsAddr)) {
    [Console]::Error.WriteLine("throne-udpspeeder: VPS address is not configured; run setup first or set UDPSPEEDER_VPS_ADDR")
    exit 1
}

foreach ($required in @($speedExe, $singExe, $configPath)) {
    if (-not (Test-Path -LiteralPath $required)) {
        [Console]::Error.WriteLine("throne-udpspeeder: missing file: $required")
        exit 1
    }
}

if (-not ("ThroneJob" -as [type])) {
    Add-Type -TypeDefinition @"
using System;
using System.Runtime.InteropServices;

public static class ThroneJob
{
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr CreateJobObject(IntPtr lpJobAttributes, string lpName);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool SetInformationJobObject(IntPtr hJob, int infoClass, IntPtr lpInfo, uint cbInfo);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool AssignProcessToJobObject(IntPtr hJob, IntPtr hProcess);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool CloseHandle(IntPtr hObject);

    [StructLayout(LayoutKind.Sequential)]
    private struct JOBOBJECT_BASIC_LIMIT_INFORMATION
    {
        public long PerProcessUserTimeLimit;
        public long PerJobUserTimeLimit;
        public uint LimitFlags;
        public UIntPtr MinimumWorkingSetSize;
        public UIntPtr MaximumWorkingSetSize;
        public uint ActiveProcessLimit;
        public UIntPtr Affinity;
        public uint PriorityClass;
        public uint SchedulingClass;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct IO_COUNTERS
    {
        public ulong ReadOperationCount;
        public ulong WriteOperationCount;
        public ulong OtherOperationCount;
        public ulong ReadTransferCount;
        public ulong WriteTransferCount;
        public ulong OtherTransferCount;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct JOBOBJECT_EXTENDED_LIMIT_INFORMATION
    {
        public JOBOBJECT_BASIC_LIMIT_INFORMATION BasicLimitInformation;
        public IO_COUNTERS IoInfo;
        public UIntPtr ProcessMemoryLimit;
        public UIntPtr JobMemoryLimit;
        public UIntPtr PeakProcessMemoryUsed;
        public UIntPtr PeakJobMemoryUsed;
    }

    public static IntPtr CreateKillOnClose()
    {
        IntPtr job = CreateJobObject(IntPtr.Zero, null);
        if (job == IntPtr.Zero) return IntPtr.Zero;

        JOBOBJECT_EXTENDED_LIMIT_INFORMATION info = new JOBOBJECT_EXTENDED_LIMIT_INFORMATION();
        info.BasicLimitInformation.LimitFlags = 0x2000; // JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        int length = Marshal.SizeOf(typeof(JOBOBJECT_EXTENDED_LIMIT_INFORMATION));
        IntPtr ptr = Marshal.AllocHGlobal(length);
        try
        {
            Marshal.StructureToPtr(info, ptr, false);
            if (!SetInformationJobObject(job, 9, ptr, (uint)length))
            {
                CloseHandle(job);
                return IntPtr.Zero;
            }
        }
        finally
        {
            Marshal.FreeHGlobal(ptr);
        }
        return job;
    }

    public static bool Assign(IntPtr job, IntPtr processHandle)
    {
        if (job == IntPtr.Zero) return false;
        return AssignProcessToJobObject(job, processHandle);
    }

    public static void Close(IntPtr job)
    {
        if (job != IntPtr.Zero) CloseHandle(job);
    }
}
"@
}

function Start-TierProcess {
    param(
        [string]$FilePath,
        [string]$Arguments,
        [string]$Label
    )
    $psi = New-Object System.Diagnostics.ProcessStartInfo
    $psi.FileName = $FilePath
    $psi.Arguments = $Arguments
    $psi.UseShellExecute = $false
    $psi.CreateNoWindow = $true
    $psi.WorkingDirectory = $root
    $proc = New-Object System.Diagnostics.Process
    $proc.StartInfo = $psi
    if (-not $proc.Start()) {
        throw ("failed to start " + $Label)
    }
    return $proc
}

# Listen on all local IPv4 addresses: the kernel WireGuard tunnel (llg-wg) sends its
# encrypted UDP packets to this PC's LAN address:3333 (see kernel-wg.ps1 / llg-wg.conf).
$speedArgs = "-c -l 0.0.0.0:3333 -r ${vpsAddr}:${vpsPort} --mode 1 -f $fec --disable-obscure --mtu 1480"
$singArgs = "run -c `"$configPath`""

Write-Output "throne-udpspeeder: client=$ClientTier fec=$fec server=$ServerTier -> ${vpsAddr}:${vpsPort}"

$job = [ThroneJob]::CreateKillOnClose()
$procs = @()
$exitCode = 0

try {
    $speed = Start-TierProcess -FilePath $speedExe -Arguments $speedArgs -Label "speederv2"
    $procs += $speed
    [void][ThroneJob]::Assign($job, $speed.Handle)

    $sing = Start-TierProcess -FilePath $singExe -Arguments $singArgs -Label "sing-box"
    $procs += $sing
    [void][ThroneJob]::Assign($job, $sing.Handle)

    while (-not $speed.HasExited -and -not $sing.HasExited) {
        Start-Sleep -Milliseconds 200
    }
}
catch {
    [Console]::Error.WriteLine("throne-udpspeeder: " + $_.Exception.Message)
    $exitCode = 1
}
finally {
    foreach ($proc in $procs) {
        try {
            if (-not $proc.HasExited) {
                $proc.Kill()
            }
        }
        catch {
        }
    }
    [ThroneJob]::Close($job)
}

exit $exitCode
