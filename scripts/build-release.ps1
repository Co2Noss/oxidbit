[CmdletBinding()]
param(
    [ValidateSet("release", "debug")]
    [string]$Configuration = "release",
    [string]$Package = "oxidbit-app"
)

Set-StrictMode -Version Latest
$ErrorActionPreference = "Stop"

$repoRoot = Split-Path -Parent $PSScriptRoot
$cargoBin = Join-Path $env:USERPROFILE ".cargo\bin"
if ((Test-Path -LiteralPath $cargoBin) -and ($env:Path -notlike "*$cargoBin*")) {
    $env:Path = "$cargoBin;$env:Path"
}
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) {
    throw "cargo was not found. Install Rust from https://rustup.rs and run this script again."
}

Push-Location $repoRoot
try {
    $buildArgs = @("build", "--locked", "-p", $Package)
    if ($Configuration -eq "release") {
        $buildArgs += "--release"
    }
    Write-Host ("Running: cargo " + ($buildArgs -join " "))
    & cargo @buildArgs
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build failed with exit code $LASTEXITCODE"
    }

    $exe = Join-Path $repoRoot "target\$Configuration\oxidbit.exe"
    if (Test-Path -LiteralPath $exe) {
        $sizeMb = [math]::Round((Get-Item -LiteralPath $exe).Length / 1MB, 2)
        $sha256 = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLowerInvariant()
        Write-Host "Built: $exe ($sizeMb MB)"
        Write-Host "SHA-256: $sha256"
        Write-Host "Register magnet links with: .\scripts\register-magnet.ps1 -ExePath `"$exe`""
    }
    else {
        Write-Warning "The build finished, but $exe was not found."
    }
}
finally {
    Pop-Location
}
