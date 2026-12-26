# LossLessGaming - start the Windows kernel WireGuard tunnel (llg-wg) and Throne as Administrator.
$ErrorActionPreference = "Stop"
$root = $PSScriptRoot

function Test-Elevated {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    $principal = New-Object Security.Principal.WindowsPrincipal($identity)
    return $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

if (-not (Test-Elevated)) {
    $psExe = Join-Path $env:SystemRoot "System32\WindowsPowerShell\v1.0\powershell.exe"
    $argLine = "-NoProfile -ExecutionPolicy Bypass -File `"$PSCommandPath`""
    Start-Process -FilePath $psExe -ArgumentList $argLine -Verb RunAs
    exit 0
}

try {
    . (Join-Path $root "kernel-wg.ps1")
    $confPath = Join-Path $root "llg-wg.conf"
    $wgSource = Join-Path (Split-Path $root -Parent) "config\wireguard.conf"
    $clientDir = Split-Path $root -Parent

    # Refresh llg-wg.conf from wireguard.conf on every launch: picks up a changed LAN IP
    # and changes the file only when its content actually differs.
    if (Test-Path -LiteralPath $wgSource) {
        $info = New-KernelWireGuardConfig -WgConfigPath $wgSource -OutputPath $confPath
        Write-Host ("Kernel WireGuard config: " + $info.Path + " (peer " + $info.PeerAddress + ":3333, MTU " + $info.Mtu + ")")
    }
    elseif (-not (Test-Path -LiteralPath $confPath)) {
        throw "Missing llg-wg.conf and wireguard.conf. Run setup-windows.cmd first."
    }

    $tunnel = Ensure-KernelWireGuardTunnel -ConfPath $confPath
    Write-Host ("Kernel WireGuard tunnel ready: " + $tunnel.Adapter + " (" + $tunnel.Address + ", interface " + $tunnel.InterfaceIndex + ", route metric " + $tunnel.RouteMetric + ")") -ForegroundColor Green
}
catch {
    Write-Host ("Kernel WireGuard setup failed: " + $_.Exception.Message) -ForegroundColor Red
    $log = Join-Path $root "run-throne-admin-error.log"
    try { Add-Content -LiteralPath $log -Value ((Get-Date -Format "yyyy-MM-dd HH:mm:ss") + " " + $_.Exception.Message) } catch {}
    Write-Host "Throne was not started. Fix the issue above (or see run-throne-admin-error.log) and run run-throne-admin.cmd again."
    Start-Sleep -Seconds 6
    exit 1
}

Start-Process -FilePath (Join-Path $root "Throne\Throne.exe") -WorkingDirectory (Join-Path $root "Throne")
exit 0
