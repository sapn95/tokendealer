$ErrorActionPreference = 'Stop'

$toolsDir = Split-Path -Parent $MyInvocation.MyCommand.Definition

# Chocolatey has no separate ARM64 URL field. The x64 build runs on Windows on
# ARM through the system's x64 emulation, so one URL serves both.
# The @...@ tokens are filled in by build.ps1 at pack time.
$packageArgs = @{
  packageName   = $env:ChocolateyPackageName
  unzipLocation = $toolsDir
  url64bit      = 'https://github.com/sapn95/tokendealer/releases/download/v@VERSION@/tokendealer-v@VERSION@-x86_64-pc-windows-msvc.zip'
  checksum64    = '@CHECKSUM64@'
  checksumType64 = 'sha256'
}

Install-ChocolateyZipPackage @packageArgs

# Chocolatey shims every .exe it finds under the package folder. The zip holds
# only tokendealer.exe (plus LICENSE and README.md), so exactly one shim is
# created. If a second exe ever ships in the zip, add a '<name>.exe.ignore'
# file next to it here so it does not land on PATH.
