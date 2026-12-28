#requires -Version 7.0
$ErrorActionPreference = 'Stop'
$revision = 'fcc9143b026a3d74c6268b1f0f5111aae22af669'
$hash = 'BA858E9CFB83503FDF307369EB62EBD458573D355575441EAC913290DA4809E2'
$path = Join-Path $PSScriptRoot '..\src-tauri\injection\shelter.js'
if ((Test-Path -LiteralPath $path) -and (Get-FileHash -LiteralPath $path).Hash -eq $hash) { return }
$temporary = "$path.$([Guid]::NewGuid().ToString('N')).tmp"
try {
    Invoke-WebRequest -Uri "https://raw.githubusercontent.com/uwu/shelter-builds/$revision/shelter.js" -OutFile $temporary -TimeoutSec 60
    if ((Get-FileHash -LiteralPath $temporary).Hash -ne $hash) { throw 'Version de secours de Shelter non reconnue.' }
    [IO.File]::Move($temporary,$path,$true)
} finally { [IO.File]::Delete($temporary) }
