[CmdletBinding()]
param()

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

function Get-OwnedValue {
    param([string]$KeyPath)
    if (-not (Test-Path -LiteralPath $KeyPath)) {
        return $null
    }
    try {
        $item = Get-ItemProperty -LiteralPath $KeyPath -Name "OxidBitOwned" -ErrorAction Stop
        return $item.OxidBitOwned
    }
    catch {
        return $null
    }
}

# Current-user registration only (HKCU). Never removes handlers owned by other apps.
$magnetKey = "HKCU:\Software\Classes\magnet"
if (Test-Path -LiteralPath $magnetKey) {
    $owned = Get-OwnedValue -KeyPath $magnetKey
    if ($owned -eq "1") {
        Remove-Item -LiteralPath $magnetKey -Recurse -Force
        Write-Host "Removed the OxidBit magnet handler."
    }
    else {
        Write-Host "Left the magnet handler in place (it is not owned by OxidBit)."
    }
}
else {
    Write-Host "No magnet handler is registered."
}

$progId = "OxidBit.torrent"
$progKey = "HKCU:\Software\Classes\$progId"
$extKey = "HKCU:\Software\Classes\.torrent"

if (Test-Path -LiteralPath $extKey) {
    $current = $null
    $extReg = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey("Software\Classes\.torrent", $false)
    if ($null -ne $extReg) {
        $current = $extReg.GetValue("")
        $extReg.Close()
    }
    if ($current -eq $progId) {
        $extWrite = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey("Software\Classes\.torrent", $true)
        if ($null -ne $extWrite) {
            $extWrite.SetValue("", "")
            $extWrite.Close()
        }
        Write-Host "Cleared the OxidBit .torrent association."
    }
}

# Remove only our value from the .torrent "Open with" list.
$openWithKey = "$extKey\OpenWithProgids"
if (Test-Path -LiteralPath $openWithKey) {
    $openWithProps = Get-ItemProperty -LiteralPath $openWithKey -ErrorAction SilentlyContinue
    $hasOurValue = $null -ne $openWithProps -and ($openWithProps.PSObject.Properties.Name -contains $progId)
    if ($hasOurValue) {
        Remove-ItemProperty -LiteralPath $openWithKey -Name $progId -Force
        Write-Host "Removed the OxidBit .torrent Open With entry."
    }
}

if (Test-Path -LiteralPath $progKey) {
    $owned = Get-OwnedValue -KeyPath $progKey
    if ($owned -eq "1") {
        Remove-Item -LiteralPath $progKey -Recurse -Force
        Write-Host "Removed the OxidBit .torrent handler."
    }
    else {
        Write-Host "Left the .torrent handler in place (it is not owned by OxidBit)."
    }
}
