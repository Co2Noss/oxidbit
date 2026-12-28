[CmdletBinding()]
param(
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]]$AppArgs = @()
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
    if (-not $env:RUST_BACKTRACE) {
        $env:RUST_BACKTRACE = "1"
    }
    & cargo run --locked -p oxidbit-app -- @AppArgs
    $code = $LASTEXITCODE
}
finally {
    Pop-Location
}
exit $code
