# Generates OxidBit's own PeerBlock P2P list of reserved, private and
# special-purpose IP ranges (IANA special-purpose registries, RFC 6890).
# The generated list ships inside the OxidBit executable and is enabled by
# default. Re-run this script when the registries change.
[CmdletBinding()]
param(
    [string]$OutputPath = ""
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot
if ([string]::IsNullOrWhiteSpace($OutputPath)) {
    $OutputPath = Join-Path $repoRoot "crates\oxidbit-blocklist\lists\oxidbit-reserved.p2p"
}

# PeerBlock P2P format: "name:start-end" (IPv4 and IPv6 ranges).
$lines = @(
    "OxidBit Reserved and Bogon (generated):0.0.0.0-0.255.255.255",
    "OxidBit Reserved Private (RFC 1918):10.0.0.0-10.255.255.255",
    "OxidBit Reserved Shared Address Space (RFC 6598):100.64.0.0-100.127.255.255",
    "OxidBit Reserved Loopback:127.0.0.0-127.255.255.255",
    "OxidBit Reserved Link-Local:169.254.0.0-169.254.255.255",
    "OxidBit Reserved Private (RFC 1918):172.16.0.0-172.31.255.255",
    "OxidBit Reserved IETF Protocol Assignments:192.0.0.0-192.0.0.255",
    "OxidBit Reserved Documentation TEST-NET-1:192.0.2.0-192.0.2.255",
    "OxidBit Reserved AS112-v4:192.31.196.0-192.31.196.255",
    "OxidBit Reserved AMT:192.52.193.0-192.52.193.255",
    "OxidBit Reserved 6to4 Relay Anycast (deprecated):192.88.99.0-192.88.99.255",
    "OxidBit Reserved Private (RFC 1918):192.168.0.0-192.168.255.255",
    "OxidBit Reserved AS112 Direct Delegation:192.175.48.0-192.175.48.255",
    "OxidBit Reserved Benchmarking (RFC 2544):198.18.0.0-198.19.255.255",
    "OxidBit Reserved Documentation TEST-NET-2:198.51.100.0-198.51.100.255",
    "OxidBit Reserved Documentation TEST-NET-3:203.0.113.0-203.0.113.255",
    "OxidBit Reserved Multicast:224.0.0.0-239.255.255.255",
    "OxidBit Reserved Future Use:240.0.0.0-255.255.255.255",
    "OxidBit Reserved v6 Unspecified:0:0:0:0:0:0:0:0-0:0:0:0:0:0:0:0",
    "OxidBit Reserved v6 Loopback:0:0:0:0:0:0:0:1-0:0:0:0:0:0:0:1",
    "OxidBit Reserved v6 IPv4-Mapped:0:0:0:0:0:ffff:0:0-0:0:0:0:0:ffff:ffff:ffff",
    "OxidBit Reserved v6 NAT64 Well-Known:64:ff9b:0:0:0:0:0:0-64:ff9b:0:0:0:0:ffff:ffff",
    "OxidBit Reserved v6 NAT64 Local:64:ff9b:1:0:0:0:0:0-64:ff9b:1:ffff:ffff:ffff:ffff:ffff",
    "OxidBit Reserved v6 Discard-Only:100:0:0:0:0:0:0:0-100:0:0:0:ffff:ffff:ffff:ffff",
    "OxidBit Reserved v6 IETF Protocol Assignments:2001:0:0:0:0:0:0:0-2001:1ff:ffff:ffff:ffff:ffff:ffff:ffff",
    "OxidBit Reserved v6 Documentation:2001:db8:0:0:0:0:0:0-2001:db8:ffff:ffff:ffff:ffff:ffff:ffff",
    "OxidBit Reserved v6 Unique Local:fc00:0:0:0:0:0:0:0-fdff:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
    "OxidBit Reserved v6 Link-Local:fe80:0:0:0:0:0:0:0-febf:ffff:ffff:ffff:ffff:ffff:ffff:ffff",
    "OxidBit Reserved v6 Multicast:ff00:0:0:0:0:0:0:0-ffff:ffff:ffff:ffff:ffff:ffff:ffff:ffff"
)

$dir = Split-Path -Parent $OutputPath
if (-not (Test-Path -LiteralPath $dir)) {
    New-Item -ItemType Directory -Path $dir -Force | Out-Null
}
# ASCII keeps the file portable and avoids a BOM on the first range line.
Set-Content -LiteralPath $OutputPath -Value $lines -Encoding ASCII
Write-Host "Wrote $($lines.Count) generated ranges to $OutputPath"
