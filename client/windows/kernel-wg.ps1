# LossLessGaming - Windows kernel WireGuard helper (WireGuard for Windows / WireGuardNT).
#
# The tunnel named "llg-wg" is provided by the WireGuard for Windows kernel driver
# (wireguard.sys). It is configured with "Table = off" so it never installs a default
# route on its own; Ensure-KernelWireGuardTunnel adds a low-priority default route on
# the llg-wg adapter, and Throne's "llg-wg" profile is a direct outbound bound to
# that adapter (bind_interface = llg-wg). Only rule-matched traffic takes the tunnel.

$script:KernelWgTunnelName = "llg-wg"
$script:KernelWgAdapterName = "llg-wg"
$script:KernelWgServiceName = 'WireGuardTunnel$llg-wg'
$script:KernelWgExe = "C:\Program Files\WireGuard\wireguard.exe"
$script:KernelWgRouteMetric = 5000

function Test-IsAdministrator {
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent()
    $principal = New-Object Security.Principal.WindowsPrincipal($identity)
    return $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
}

function Read-WireGuardConfigFile {
    param([string]$Path)
    $values = @{}
    $section = ""
    foreach ($line in Get-Content -LiteralPath $Path) {
        $text = $line.Trim()
        if ([string]::IsNullOrWhiteSpace($text)) { continue }
        if ($text.StartsWith("#") -or $text.StartsWith(";")) { continue }
        if ($text -match '^\[(.+)\]$') {
            $section = $Matches[1].Trim().ToLowerInvariant()
            continue
        }
        $eq = $text.IndexOf("=")
        if ($eq -lt 0) { continue }
        $key = $text.Substring(0, $eq).Trim().ToLowerInvariant()
        $value = $text.Substring($eq + 1).Trim()
        $values[$section + "." + $key] = $value
    }
    return $values
}

function Get-LLGLanIPv4 {
    # Default-route interface IPv4, skipping tunnel/virtual adapters (llg-wg, throne-tun, wg0, ...).
    $tunnelPattern = 'WireGuard|sing-tun|Wintun|TAP-Windows|OpenVPN|utun|^llg-wg$|^throne-tun$|^wg\d*$'
    try {
        $routes = Get-NetRoute -DestinationPrefix "0.0.0.0/0" -AddressFamily IPv4 -ErrorAction Stop |
            Sort-Object @{ Expression = { [int]$_.RouteMetric + [int]$_.InterfaceMetric } }
        foreach ($route in $routes) {
            $adapter = Get-NetAdapter -InterfaceIndex $route.ifIndex -ErrorAction SilentlyContinue
            if (-not $adapter) { continue }
            $desc = [string]$adapter.InterfaceDescription
            $alias = [string]$adapter.InterfaceAlias
            if ($desc -match $tunnelPattern -or $alias -match $tunnelPattern) { continue }
            $candidateIp = Get-NetIPAddress -InterfaceIndex $route.ifIndex -AddressFamily IPv4 -ErrorAction SilentlyContinue |
                Where-Object { $_.IPAddress -notlike "169.254.*" -and $_.IPAddress -ne "127.0.0.1" } |
                Select-Object -First 1 -ExpandProperty IPAddress
            if ($candidateIp) { return [string]$candidateIp }
        }
    }
    catch {
    }
    try {
        $hostIp = [System.Net.Dns]::GetHostAddresses([System.Net.Dns]::GetHostName()) |
            Where-Object {
                $_.AddressFamily -eq [System.Net.Sockets.AddressFamily]::InterNetwork -and
                $_.IPAddressToString -notlike "169.254.*" -and
                $_.IPAddressToString -ne "127.0.0.1"
            } |
            Select-Object -First 1 -ExpandProperty IPAddressToString
        if ($hostIp) { return [string]$hostIp }
    }
    catch {
    }
    return "127.0.0.1"
}

function New-KernelWireGuardConfig {
    param(
        [Parameter(Mandatory = $true)][string]$WgConfigPath,
        [string]$PeerAddress = "",
        [string]$OutputPath = (Join-Path $PSScriptRoot "llg-wg.conf")
    )
    $raw = Read-WireGuardConfigFile -Path $WgConfigPath
    $privateKey = [string]$raw["interface.privatekey"]
    $addresses = @(([string]$raw["interface.address"]) -split "," |
        ForEach-Object { $_.Trim() } |
        Where-Object { $_ -match '^\d{1,3}(\.\d{1,3}){3}/\d{1,2}$' })
    $publicKey = [string]$raw["peer.publickey"]
    $presharedKey = [string]$raw["peer.presharedkey"]

    $mtu = 1420
    if ($raw.ContainsKey("interface.mtu") -and [string]$raw["interface.mtu"] -match '^\d+$') {
        $mtu = [int]$raw["interface.mtu"]
    }
    # UDPspeeder adds encapsulation overhead; cap WireGuard MTU for path-MTU safety.
    if ($mtu -gt 1400) { $mtu = 1400 }

    $keepalive = 30
    if ($raw.ContainsKey("peer.persistentkeepalive") -and [string]$raw["peer.persistentkeepalive"] -match '^\d+$') {
        $keepalive = [int]$raw["peer.persistentkeepalive"]
        if ($keepalive -le 0) { $keepalive = 30 }
    }

    if ([string]::IsNullOrWhiteSpace($privateKey) -or [string]::IsNullOrWhiteSpace($publicKey) -or $addresses.Count -eq 0) {
        throw "WireGuard config is missing required fields (PrivateKey, Address or PublicKey)."
    }
    if ([string]::IsNullOrWhiteSpace($PeerAddress)) {
        $PeerAddress = Get-LLGLanIPv4
    }
    if ([string]::IsNullOrWhiteSpace($PeerAddress) -or $PeerAddress -eq "127.0.0.1") {
        throw "Could not detect this PC's LAN IPv4 address for the local speederv2 endpoint."
    }

    $lines = New-Object System.Collections.Generic.List[string]
    $lines.Add("[Interface]")
    $lines.Add("PrivateKey = " + $privateKey)
    $lines.Add("Address = " + ($addresses -join ", "))
    $lines.Add("MTU = " + $mtu)
    $lines.Add("Table = off")
    $lines.Add("")
    $lines.Add("[Peer]")
    $lines.Add("PublicKey = " + $publicKey)
    if (-not [string]::IsNullOrWhiteSpace($presharedKey)) {
        $lines.Add("PresharedKey = " + $presharedKey)
    }
    $lines.Add("AllowedIPs = 0.0.0.0/0")
    $lines.Add("Endpoint = " + $PeerAddress + ":3333")
    $lines.Add("PersistentKeepalive = " + $keepalive)

    $text = ($lines -join "`n") + "`n"
    $dir = Split-Path -Parent $OutputPath
    if ($dir -and -not (Test-Path -LiteralPath $dir)) {
        New-Item -ItemType Directory -Force -Path $dir | Out-Null
    }
    $changed = $true
    if (Test-Path -LiteralPath $OutputPath) {
        try {
            if ([System.IO.File]::ReadAllText($OutputPath) -eq $text) { $changed = $false }
        }
        catch {
        }
    }
    if ($changed) {
        [System.IO.File]::WriteAllText($OutputPath, $text, (New-Object System.Text.UTF8Encoding($false)))
    }

    return [pscustomobject]@{
        Path = $OutputPath
        Changed = $changed
        PeerAddress = $PeerAddress
        Mtu = $mtu
        Keepalive = $keepalive
        Addresses = $addresses
    }
}

function Ensure-KernelWireGuardTunnel {
    param([Parameter(Mandatory = $true)][string]$ConfPath)
    if (-not (Test-IsAdministrator)) {
        throw "Administrator rights are required to start the kernel WireGuard tunnel."
    }
    if (-not (Test-Path -LiteralPath $ConfPath)) {
        throw "Kernel WireGuard config not found: $ConfPath. Run setup-windows.cmd first."
    }
    if (-not (Test-Path -LiteralPath $script:KernelWgExe)) {
        throw "WireGuard for Windows is not installed ($($script:KernelWgExe) missing). Install it from https://www.wireguard.com/install/ and run run-throne-admin.cmd again."
    }

    $wmi = Get-CimInstance Win32_Service -Filter ("Name='" + $script:KernelWgServiceName.Replace("'", "''") + "'") -ErrorAction SilentlyContinue
    if ($wmi) {
        $registered = ([string]$wmi.PathName).Replace('"', '').Replace('/', '\')
        $wanted = $ConfPath.Replace('/', '\')
        if ($registered.IndexOf($wanted, [System.StringComparison]::OrdinalIgnoreCase) -lt 0) {
            # Stale registration (for example a tunnel service installed earlier from another
            # bundle path). wireguard.exe stores the config path when the service is installed,
            # so the old service must be uninstalled and reinstalled with the current path.
            & $script:KernelWgExe /uninstalltunnelservice $script:KernelWgTunnelName 2>&1 | Out-Null
            $deadline = (Get-Date).AddSeconds(15)
            while ((Get-Date) -lt $deadline -and (Get-Service -Name $script:KernelWgServiceName -ErrorAction SilentlyContinue)) {
                Start-Sleep -Milliseconds 400
            }
            Start-Sleep -Milliseconds 500
            $wmi = $null
        }
    }
    $svc = Get-Service -Name $script:KernelWgServiceName -ErrorAction SilentlyContinue
    if (-not $svc) {
        & $script:KernelWgExe /installtunnelservice $ConfPath | Out-Null
        Start-Sleep -Milliseconds 800
        $svc = Get-Service -Name $script:KernelWgServiceName -ErrorAction SilentlyContinue
        if (-not $svc) {
            throw "wireguard.exe /installtunnelservice did not create the tunnel service '$($script:KernelWgServiceName)'."
        }
        $deadline = (Get-Date).AddSeconds(5)
        while ((Get-Date) -lt $deadline -and $svc.Status -ne "Running") {
            Start-Sleep -Milliseconds 200
            $svc.Refresh()
        }
        if ($svc.Status -ne "Running") {
            throw "WireGuard tunnel service '$($script:KernelWgServiceName)' did not start (status: $($svc.Status))."
        }
    }
    else {
        # Restart when the config file changed since the tunnel service started.
        $needRestart = $false
        if ($wmi -and [int]$wmi.ProcessId -gt 0) {
            $proc = Get-Process -Id ([int]$wmi.ProcessId) -ErrorAction SilentlyContinue
            if ($proc -and (Get-Item -LiteralPath $ConfPath).LastWriteTime -gt $proc.StartTime.AddSeconds(1)) {
                $needRestart = $true
            }
        }
        if ($needRestart) {
            Restart-Service -Name $script:KernelWgServiceName -Force -ErrorAction SilentlyContinue
            Start-Sleep -Milliseconds 800
        }
        elseif ($svc.Status -ne "Running") {
            Start-Service -Name $script:KernelWgServiceName
        }
    }

    # Wait for the kernel WireGuard adapter and its IPv4 address.
    $adapter = $null
    $deadline = (Get-Date).AddSeconds(20)
    while ((Get-Date) -lt $deadline) {
        $adapter = Get-NetAdapter -Name $script:KernelWgAdapterName -ErrorAction SilentlyContinue
        if ($adapter -and $adapter.Status -eq "Up") { break }
        Start-Sleep -Milliseconds 500
    }
    if (-not $adapter) {
        throw "Kernel WireGuard adapter '$($script:KernelWgAdapterName)' did not come up."
    }
    $idx = [int]$adapter.ifIndex

    $ip = $null
    $deadline = (Get-Date).AddSeconds(10)
    while ((Get-Date) -lt $deadline) {
        $ip = Get-NetIPAddress -InterfaceIndex $idx -AddressFamily IPv4 -ErrorAction SilentlyContinue | Select-Object -First 1
        if ($ip) { break }
        Start-Sleep -Milliseconds 400
    }
    if (-not $ip) {
        throw "Kernel WireGuard adapter '$($script:KernelWgAdapterName)' has no IPv4 address."
    }

    # Low-priority default route on the tunnel adapter: only sockets bound to llg-wg
    # (Throne's llg-wg direct outbound) use it; other traffic keeps the normal route.
    $route = Get-NetRoute -InterfaceIndex $idx -DestinationPrefix "0.0.0.0/0" -AddressFamily IPv4 -PolicyStore ActiveStore -ErrorAction SilentlyContinue
    if (-not $route) {
        New-NetRoute -DestinationPrefix "0.0.0.0/0" -InterfaceIndex $idx -NextHop "0.0.0.0" -RouteMetric $script:KernelWgRouteMetric -PolicyStore ActiveStore -ErrorAction Stop | Out-Null
    }
    elseif ([int]$route.RouteMetric -ne $script:KernelWgRouteMetric) {
        Set-NetRoute -InterfaceIndex $idx -DestinationPrefix "0.0.0.0/0" -RouteMetric $script:KernelWgRouteMetric -PolicyStore ActiveStore -ErrorAction SilentlyContinue
    }

    return [pscustomobject]@{
        Adapter = $script:KernelWgAdapterName
        InterfaceIndex = $idx
        Address = $ip.IPAddress
        RouteMetric = $script:KernelWgRouteMetric
        Service = $script:KernelWgServiceName
    }
}
