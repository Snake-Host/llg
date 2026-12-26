param(
    [Parameter(Position = 0)][string]$WgConfig = ""
)

$ErrorActionPreference = "Stop"

$root = $PSScriptRoot
$clientDir = Split-Path $root -Parent
$configDir = Join-Path $clientDir "config"
$templateDb = Join-Path $configDir "throne-template.db"
$bundleWgConfig = Join-Path $configDir "wireguard.conf"
if ([string]::IsNullOrWhiteSpace($WgConfig)) {
    $WgConfig = $bundleWgConfig
}
$throneDir = Join-Path $root "Throne"
$throneConfig = Join-Path $throneDir "config"
$dbPath = Join-Path $throneConfig "throne.db"
$sqlite = Join-Path $root "bin\sqlite3.exe"
$psExe = Join-Path $env:SystemRoot "System32\WindowsPowerShell\v1.0\powershell.exe"
$psScript = Join-Path $root "throne-udpspeeder.ps1"
$kernelHelper = Join-Path $root "kernel-wg.ps1"
$kernelConfPath = Join-Path $root "llg-wg.conf"

function ConvertTo-SqlLiteral {
    param([string]$Value)
    return $Value.Replace("'", "''")
}

function Read-WireGuardConfig {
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

if (Get-Process -Name "Throne", "ThroneCore" -ErrorAction SilentlyContinue) {
    Write-Host "Throne is running. Close it completely before running this setup script." -ForegroundColor Red
    exit 1
}

foreach ($required in @($templateDb, $sqlite, $psExe, $psScript, $WgConfig, $kernelHelper)) {
    if (-not (Test-Path -LiteralPath $required)) {
        Write-Host "Missing required file: $required" -ForegroundColor Red
        exit 1
    }
}

. $kernelHelper

# Parse the WireGuard client config.
$wgRaw = Read-WireGuardConfig -Path $WgConfig
$wg = @{
    private_key = [string]$wgRaw["interface.privatekey"]
    address = @(([string]$wgRaw["interface.address"]) -split "," | ForEach-Object { $_.Trim() } | Where-Object { $_ })
    mtu = 1420
    dns = @(([string]$wgRaw["interface.dns"]) -split "," | ForEach-Object { $_.Trim() } | Where-Object { $_ })
    public_key = [string]$wgRaw["peer.publickey"]
    preshared_key = [string]$wgRaw["peer.presharedkey"]
    endpoint = [string]$wgRaw["peer.endpoint"]
    keepalive = 30
}

if ($wgRaw.ContainsKey("interface.mtu") -and -not [string]::IsNullOrWhiteSpace($wgRaw["interface.mtu"])) {
    $wg.mtu = [int]$wgRaw["interface.mtu"]
}
$configuredMtu = $wg.mtu
# UDPspeeder adds encapsulation overhead; cap WireGuard MTU for path-MTU safety.
if ($wg.mtu -gt 1400) {
    $wg.mtu = 1400
}
if ($wgRaw.ContainsKey("peer.persistentkeepalive") -and -not [string]::IsNullOrWhiteSpace($wgRaw["peer.persistentkeepalive"])) {
    $wg.keepalive = [int]$wgRaw["peer.persistentkeepalive"]
}
if ($wg.keepalive -le 0) {
    $wg.keepalive = 30
}

if ([string]::IsNullOrWhiteSpace($wg.private_key) -or
    [string]::IsNullOrWhiteSpace($wg.public_key) -or
    [string]::IsNullOrWhiteSpace($wg.endpoint) -or
    $wg.address.Count -eq 0) {
    Write-Host "WireGuard config is missing required fields (PrivateKey, Address, PublicKey or Endpoint)." -ForegroundColor Red
    exit 1
}

$endpoint = $wg.endpoint
if ($endpoint -match '^\[([^\]]+)\]:(\d+)$') {
    $endpointHost = $Matches[1]
    $endpointPort = [int]$Matches[2]
}
elseif ($endpoint -match '^(.+):(\d+)$') {
    $endpointHost = $Matches[1]
    $endpointPort = [int]$Matches[2]
}
else {
    Write-Host "WireGuard Endpoint must be in host:port format." -ForegroundColor Red
    exit 1
}

# Resolve the VPS hostname once for kernel WireGuard / speederv2.
$vpsAddr = $endpointHost
try {
    $resolved = [System.Net.Dns]::GetHostAddresses($endpointHost)
    foreach ($candidate in $resolved) {
        if ($candidate.AddressFamily -eq [System.Net.Sockets.AddressFamily]::InterNetwork) {
            $vpsAddr = $candidate.IPAddressToString
            break
        }
    }
}
catch {
}

# Choose a DoH resolver that works through the tunnel; prefer 1.1.1.1 if listed.
$dnsIp = "1.1.1.1"
$dnsIps = @($wg.dns | Where-Object { $_ -match '^(?:\d{1,3}\.){3}\d{1,3}$' })
if ($dnsIps.Count -gt 0) {
    if ($dnsIps -contains "1.1.1.1") {
        $dnsIp = "1.1.1.1"
    }
    else {
        $dnsIp = $dnsIps[0]
    }
}
$remoteDns = "https://$dnsIp/dns-query"

$addressesEscaped = @($wg.address | ForEach-Object { '"' + $_.Replace('\', '\\').Replace('"', '\"') + '"' })
$addressesJson = "[" + ($addressesEscaped -join ",") + "]"

New-Item -ItemType Directory -Force -Path $throneConfig | Out-Null

if (Test-Path -LiteralPath $dbPath) {
    $stamp = Get-Date -Format "yyyyMMdd-HHmmss"
    Copy-Item -LiteralPath $dbPath -Destination "$dbPath.backup-$stamp" -Force
    foreach ($suffix in @("-wal", "-shm")) {
        if (Test-Path -LiteralPath ($dbPath + $suffix)) {
            Copy-Item -LiteralPath ($dbPath + $suffix) -Destination ("$dbPath.backup-$stamp" + $suffix) -Force
        }
    }
    Write-Host "Backed up existing Throne database."
}

Remove-Item -LiteralPath ($dbPath + "-wal") -ErrorAction SilentlyContinue
Remove-Item -LiteralPath ($dbPath + "-shm") -ErrorAction SilentlyContinue
Copy-Item -LiteralPath $templateDb -Destination $dbPath -Force

# Use forward slashes in stored paths so Throne's argument tokenizer (shlex)
# does not treat backslashes as escape characters.
$psExeF = $psExe.Replace("\", "/")
$psScriptF = $psScript.Replace("\", "/")
$exeQ = ConvertTo-SqlLiteral $psExeF

$rows = & $sqlite $dbPath "SELECT id, json_extract(outbound_json, '$.extra_core_args') FROM profiles WHERE type='extracore' ORDER BY id;"
if ($LASTEXITCODE -ne 0) {
    Write-Host "Failed to read profiles from template database." -ForegroundColor Red
    exit 1
}

$sqlLines = New-Object System.Collections.Generic.List[string]
$sqlLines.Add("BEGIN IMMEDIATE;")

# Kernel WireGuard (WireGuard for Windows / WireGuardNT kernel driver):
# The tunnel "llg-wg" is created from llg-wg.conf. Its peer endpoint is the local
# speederv2 UDPspeeder listener; speederv2 listens on 0.0.0.0:3333 and forwards to the VPS.
# Point the peer at this PC's LAN IPv4 address (not 127.0.0.1) so the kernel driver reaches
# the local listener through the normal network stack.
$wgPeerAddr = Get-LLGLanIPv4
if ([string]::IsNullOrWhiteSpace($wgPeerAddr) -or $wgPeerAddr -eq "127.0.0.1") {
    Write-Host "Could not detect this PC's LAN IPv4 address for the local WireGuard peer." -ForegroundColor Red
    exit 1
}

# Write the kernel WireGuard tunnel config. Table = off keeps the driver from installing
# its own default route; the launcher adds a low-priority route on the llg-wg adapter,
# and Throne's profile 64 is a direct outbound bound to llg-wg (bind_interface).
$kernelWg = New-KernelWireGuardConfig -WgConfigPath $WgConfig -PeerAddress $wgPeerAddr -OutputPath $kernelConfPath

# Profile 64 "llg-wg (kernel backend)" becomes a direct outbound bound to the kernel
# WireGuard adapter. Routing rules still target profile 64; sing-box dials those
# connections through llg-wg, where the WireGuardNT kernel driver encrypts them.
$kernelProfileJson = ConvertTo-SqlLiteral '{"type":"direct","tag":"llg-wg","bind_interface":"llg-wg"}'
$sqlLines.Add("UPDATE profiles SET type = 'direct', name = 'llg-wg (kernel backend)', outbound_json = '$kernelProfileJson' WHERE id = 64;")

foreach ($row in $rows) {
    if ([string]::IsNullOrWhiteSpace($row)) {
        continue
    }
    $parts = $row -split "\|", 2
    $profileId = [int]$parts[0]
    $tierArgs = $parts[1].Trim()
    $newArgs = '-NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File "' + $psScriptF + '" ' + $tierArgs
    $argsQ = ConvertTo-SqlLiteral $newArgs
    $sqlLines.Add("UPDATE profiles SET outbound_json = json_set(outbound_json, '$.extra_core_path', '$exeQ', '$.extra_core_args', '$argsQ') WHERE id = $profileId;")
}

# The template routing rules use Linux-style process names ("cs2", "firefox"). On Windows
# sing-box matches the executable file name (base name of the process path), so append
# ".exe" where it is missing; otherwise those rules never match (e.g. cs2.exe).
$ruleRows = & $sqlite $dbPath "SELECT route_profile_id || '|' || rule_order || '|' || process_name_json FROM route_rules WHERE process_name_json IS NOT NULL AND process_name_json NOT IN ('', '[]', 'null');"
if ($LASTEXITCODE -ne 0) {
    Write-Host "Failed to read route rules from template database." -ForegroundColor Red
    exit 1
}
foreach ($ruleRow in $ruleRows) {
    if ([string]::IsNullOrWhiteSpace($ruleRow)) { continue }
    $ruleParts = $ruleRow -split "\|", 3
    if ($ruleParts.Count -lt 3) { continue }
    $ruleProfileId = [int]$ruleParts[0]
    $ruleOrder = [int]$ruleParts[1]
    $procJson = $ruleParts[2]
    try {
        $procNames = @($procJson | ConvertFrom-Json)
    }
    catch {
        continue
    }
    $fixedNames = @()
    $changed = $false
    foreach ($name in $procNames) {
        $text = [string]$name
        if ($text -ne "" -and $text -notmatch '\.' -and $text -notmatch '\*') {
            $text = $text + ".exe"
            $changed = $true
        }
        $fixedNames += $text
    }
    if ($changed) {
        $fixedJson = ConvertTo-Json -InputObject ([object[]]$fixedNames) -Compress
        $fixedJsonQ = ConvertTo-SqlLiteral $fixedJson
        $sqlLines.Add("UPDATE route_rules SET process_name_json = '$fixedJsonQ' WHERE route_profile_id = $ruleProfileId AND rule_order = $ruleOrder;")
    }
}

$pathsJson = '["' + $psExeF + '"]'
$pathsJsonQ = ConvertTo-SqlLiteral $pathsJson
$remoteDnsQ = ConvertTo-SqlLiteral $remoteDns
$sqlLines.Add("UPDATE settings SET value = '2' WHERE key = 'current_group';")
$sqlLines.Add("UPDATE settings SET value = '15' WHERE key = 'remember_id';")
$sqlLines.Add("UPDATE settings SET value = 'true' WHERE key = 'tun_mode_enabled';")
$sqlLines.Add("UPDATE settings SET value = '$remoteDnsQ' WHERE key = 'remote_dns';")
$sqlLines.Add("UPDATE settings SET value = '$pathsJsonQ' WHERE key = 'extra_core_paths';")
$sqlLines.Add("COMMIT;")

$sqlFile = Join-Path $env:TEMP "llg-setup.sql"
$sqlText = $sqlLines -join "`n"
[System.IO.File]::WriteAllText($sqlFile, $sqlText, (New-Object System.Text.UTF8Encoding($false)))

$readCommand = '.read "' + $sqlFile.Replace("\", "/") + '"'
& $sqlite $dbPath $readCommand | Out-Null
if ($LASTEXITCODE -ne 0) {
    Write-Host "Failed to apply configuration to Throne database." -ForegroundColor Red
    exit 1
}
Remove-Item -LiteralPath $sqlFile -ErrorAction SilentlyContinue

# Save the active config and resolved VPS address for the launcher.
try {
    $srcPath = (Resolve-Path -LiteralPath $WgConfig).Path
    $dstPath = (Resolve-Path -LiteralPath $bundleWgConfig -ErrorAction SilentlyContinue).Path
    if (-not $dstPath -or $srcPath -ne $dstPath) {
        Copy-Item -LiteralPath $WgConfig -Destination $bundleWgConfig -Force
    }
}
catch {
}

$endpointObj = [ordered]@{
    vps_addr = $vpsAddr
    wg_endpoint_host = $endpointHost
    wg_endpoint_port = $endpointPort
}
$endpointText = $endpointObj | ConvertTo-Json -Compress
[System.IO.File]::WriteAllText((Join-Path $configDir "endpoint.json"), $endpointText, (New-Object System.Text.UTF8Encoding($false)))

$verify = & $sqlite $dbPath "SELECT count(*) FROM profiles WHERE type='extracore' AND json_extract(outbound_json, '$.extra_core_path') = '$exeQ';"

$tunnelNote = ""
if (Test-IsAdministrator) {
    try {
        $tunnel = Ensure-KernelWireGuardTunnel -ConfPath $kernelConfPath
        $tunnelNote = "kernel tunnel " + $tunnel.Adapter + " running (" + $tunnel.Address + ", interface " + $tunnel.InterfaceIndex + ")"
    }
    catch {
        $tunnelNote = "not started yet: " + $_.Exception.Message
    }
}

Write-Host ""
Write-Host "Throne portable setup complete." -ForegroundColor Green
Write-Host ("WireGuard config: " + $WgConfig)
Write-Host ("Address(es): " + ($wg.address -join ", "))
Write-Host ("Endpoint: " + $endpointHost + ":" + $endpointPort + " -> VPS address " + $vpsAddr)
Write-Host ("MTU: " + $wg.mtu + "  Keepalive: " + $wg.keepalive + "s")
Write-Host ("Kernel WireGuard tunnel: llg-wg (WireGuardNT) -> local peer " + $wgPeerAddr + ":3333")
Write-Host ("Kernel WireGuard config: " + $kernelConfPath)
if ($tunnelNote -ne "") {
    Write-Host ("Kernel WireGuard status: " + $tunnelNote)
}
if ($configuredMtu -ne $wg.mtu) {
    Write-Host ("  (clamped from " + $configuredMtu + " to " + $wg.mtu + " for UDPspeeder overhead)")
}
Write-Host ("Remote DNS: " + $remoteDns)
Write-Host ("Database: " + $dbPath)
Write-Host ("Configured Extra Core profiles: " + ($verify | Select-Object -First 1) + " / 64")
Write-Host ""
Write-Host "Next steps:"
Write-Host "  1. Run run-throne-admin.cmd. It starts the kernel WireGuard tunnel (llg-wg) and opens Throne as Administrator (accept UAC)."
Write-Host "     (WireGuard for Windows must be installed: C:\Program Files\WireGuard\wireguard.exe)"
Write-Host "  2. Make sure 'Tun mode' is ticked."
Write-Host "  3. Pick a Server T0..T7 tab and a C0-Sx..C7-Sx row, then click Start."
