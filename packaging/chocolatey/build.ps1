#Requires -Version 7
param(
  [Parameter(Mandatory)][string]$Version,
  [Parameter(Mandatory)][string]$SumsFile,
  [string]$OutDir = '.'
)
$ErrorActionPreference = 'Stop'

# The tag carries a leading v, the nuspec version must not.
$Version = $Version -replace '^v', ''
if ($Version -notmatch '^\d+\.\d+\.\d+(-[0-9A-Za-z.-]+)?$') {
  throw "Version '$Version' is not a valid SemVer string."
}

$zip = "tokendealer-v$Version-x86_64-pc-windows-msvc.zip"
$line = Get-Content -LiteralPath $SumsFile |
  Where-Object { ($_ -split '\s+', 2)[1] -replace '^\*', '' -eq $zip } |
  Select-Object -First 1
if (-not $line) {
  throw "No entry for $zip in $SumsFile."
}
$hash = ($line -split '\s+')[0].ToLowerInvariant()
if ($hash -notmatch '^[0-9a-f]{64}$') {
  throw "Entry for $zip in $SumsFile has no valid SHA-256 hash: '$line'."
}

# Work on a temp copy so the templates in git stay untouched.
$work = Join-Path ([IO.Path]::GetTempPath()) "tokendealer-choco-$([guid]::NewGuid().ToString('N'))"
New-Item -ItemType Directory -Path $work | Out-Null
try {
  Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'tokendealer.nuspec') -Destination $work
  Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'tools') -Destination $work -Recurse

  $files = @(Join-Path $work 'tokendealer.nuspec') +
    (Get-ChildItem -Path (Join-Path $work 'tools') -File -Recurse | ForEach-Object FullName)
  foreach ($f in $files) {
    $text = Get-Content -LiteralPath $f -Raw
    $text = $text.Replace('@VERSION@', $Version).Replace('@CHECKSUM64@', $hash)
    Set-Content -LiteralPath $f -Value $text -NoNewline -Encoding utf8NoBOM
  }

  New-Item -ItemType Directory -Path $OutDir -Force | Out-Null
  $out = (Resolve-Path -LiteralPath $OutDir).Path
  choco pack (Join-Path $work 'tokendealer.nuspec') --outputdirectory $out
  if ($LASTEXITCODE -ne 0) { throw "choco pack failed with exit code $LASTEXITCODE." }
}
finally {
  Remove-Item -LiteralPath $work -Recurse -Force -ErrorAction SilentlyContinue
}
