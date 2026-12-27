[CmdletBinding()]
param(
    [string]$ExePath = "",
    # Kept for compatibility: .torrent files are now registered by default.
    [switch]$IncludeTorrent,
    # Register only magnet: links and leave .torrent files unchanged.
    [switch]$SkipTorrent
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot

if ([string]::IsNullOrWhiteSpace($ExePath)) {
    $candidates = @(
        (Join-Path $repoRoot "target\release\oxidbit.exe"),
        (Join-Path $repoRoot "target\debug\oxidbit.exe")
    )
    $found = $candidates | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
    if (-not $found) {
        throw "oxidbit.exe was not found. Run .\scripts\build-release.ps1 first, or pass -ExePath."
    }
    $ExePath = $found
}

if (-not (Test-Path -LiteralPath $ExePath -PathType Leaf)) {
    throw "Executable not found: $ExePath"
}

$resolved = (Resolve-Path -LiteralPath $ExePath).Path
if ($resolved.Contains('"')) {
    throw "Executable path must not contain quotes."
}

$command = '"{0}" "%1"' -f $resolved
$icon = '"{0}",0' -f $resolved

# Current-user registration only (HKCU). No administrator rights are needed.
$magnetKey = "HKCU:\Software\Classes\magnet"
New-Item -Path $magnetKey -Force | Out-Null
Set-ItemProperty -Path $magnetKey -Name "(default)" -Value "URL:Magnet link"
Set-ItemProperty -Path $magnetKey -Name "URL Protocol" -Value ""
Set-ItemProperty -Path $magnetKey -Name "OxidBitOwned" -Value "1"
New-Item -Path "$magnetKey\DefaultIcon" -Force | Out-Null
Set-ItemProperty -Path "$magnetKey\DefaultIcon" -Name "(default)" -Value $icon
New-Item -Path "$magnetKey\shell\open\command" -Force | Out-Null
Set-ItemProperty -Path "$magnetKey\shell\open\command" -Name "(default)" -Value $command
Write-Host "Registered magnet links for: $resolved"

if (-not $SkipTorrent) {
    $progId = "OxidBit.torrent"
    $extKey = "HKCU:\Software\Classes\.torrent"
    New-Item -Path $extKey -Force | Out-Null
    Set-ItemProperty -Path $extKey -Name "(default)" -Value $progId

    # Also list OxidBit in the "Open with" menu for .torrent files.
    # Windows expects an empty REG_NONE value here.
    $openWithKey = "$extKey\OpenWithProgids"
    New-Item -Path $openWithKey -Force | Out-Null
    $openWith = [Microsoft.Win32.Registry]::CurrentUser.CreateSubKey("Software\Classes\.torrent\OpenWithProgids")
    $openWith.SetValue($progId, [byte[]]@(), [Microsoft.Win32.RegistryValueKind]::None)
    $openWith.Close()

    $progKey = "HKCU:\Software\Classes\$progId"
    New-Item -Path $progKey -Force | Out-Null
    Set-ItemProperty -Path $progKey -Name "(default)" -Value "BitTorrent File"
    Set-ItemProperty -Path $progKey -Name "OxidBitOwned" -Value "1"
    New-Item -Path "$progKey\DefaultIcon" -Force | Out-Null
    Set-ItemProperty -Path "$progKey\DefaultIcon" -Name "(default)" -Value $icon
    New-Item -Path "$progKey\shell\open\command" -Force | Out-Null
    Set-ItemProperty -Path "$progKey\shell\open\command" -Name "(default)" -Value $command
    Write-Host "Registered .torrent files for: $resolved"
}
else {
    Write-Host "Skipped .torrent registration (-SkipTorrent)."
}
