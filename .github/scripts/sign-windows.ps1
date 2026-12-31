param(
  [Parameter(Mandatory = $true)]
  [string[]]$Files
)

$ErrorActionPreference = 'Stop'

# Optional code signing. The workflow only calls this script when the two
# repository secrets are present; keep a defensive check here as well so the
# script is safe to run locally without secrets.
$pfxBase64 = $env:WINDOWS_CERT_PFX_BASE64
$pfxPassword = $env:WINDOWS_CERT_PASSWORD
if ([string]::IsNullOrWhiteSpace($pfxBase64) -or [string]::IsNullOrWhiteSpace($pfxPassword)) {
  Write-Host 'Windows code signing secrets are not configured; leaving files unsigned.'
  exit 0
}

$pfxPath = Join-Path $env:RUNNER_TEMP ("oxidbit-sign-" + [guid]::NewGuid().ToString('N') + ".pfx")
try {
  [System.IO.File]::WriteAllBytes($pfxPath, [Convert]::FromBase64String($pfxBase64))

  $signtool = Get-ChildItem 'C:\Program Files (x86)\Windows Kits\10\bin' -Filter 'signtool.exe' -Recurse -ErrorAction SilentlyContinue |
    Where-Object { $_.FullName -match '\\x64\\signtool\.exe$' } |
    Sort-Object FullName -Descending |
    Select-Object -First 1 -ExpandProperty FullName
  if (-not $signtool) {
    throw 'signtool.exe was not found under Windows Kits.'
  }

  foreach ($file in $Files) {
    if (-not (Test-Path -LiteralPath $file)) {
      throw "File to sign was not found: $file"
    }
    # Do not echo the command or the certificate password.
    & $signtool sign /fd SHA256 /f $pfxPath /p $pfxPassword /tr 'http://timestamp.digicert.com' /td SHA256 $file
    if ($LASTEXITCODE -ne 0) {
      throw "signtool sign failed for $file with exit code $LASTEXITCODE"
    }
    & $signtool verify /pa /v $file
    if ($LASTEXITCODE -ne 0) {
      throw "signtool verify failed for $file with exit code $LASTEXITCODE"
    }
    Write-Host "Signed and verified: $file"
  }
}
finally {
  if (Test-Path -LiteralPath $pfxPath) {
    Remove-Item -LiteralPath $pfxPath -Force -ErrorAction SilentlyContinue
  }
}
