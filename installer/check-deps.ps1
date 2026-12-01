# Fails if the exe imports the Visual C++ runtime (vcruntime/msvcp/UCRT DLLs), which would make
# Windows ask users to install the Visual C++ Redistributable. The CRT must be linked statically
# (see .cargo/config.toml).
param([string]$Exe = "target/release/wield.exe")
$ErrorActionPreference = 'Stop'

$vswhere = "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe"
$vs = & $vswhere -latest -products * -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
$dumpbin = Get-ChildItem "$vs\VC\Tools\MSVC\*\bin\Hostx64\x64\dumpbin.exe" | Select-Object -Last 1
if (-not $dumpbin) { throw 'dumpbin.exe not found' }

$imports = & $dumpbin.FullName /nologo /dependents $Exe |
    Where-Object { $_ -match '^\s+\S+\.dll\s*$' } | ForEach-Object { $_.Trim() }
Write-Host "Imports of ${Exe}:"; $imports | ForEach-Object { Write-Host "  $_" }

$bad = $imports | Where-Object { $_ -match '^(vcruntime|msvcp|concrt|vccorlib|ucrtbase|api-ms-win-crt-)' }
if ($bad) {
    $bad | ForEach-Object { Write-Host "::error::$Exe depends on $_ (VC++ runtime); link the CRT statically" }
    exit 1
}
Write-Host 'OK: no VC++ runtime dependency.'
