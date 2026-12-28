#requires -Version 7.0
param(
    [string]$NsisZip,
    [string]$Dist = (Join-Path $PSScriptRoot '..\src-tauri\target\release'),
    [string]$Output = (Join-Path $PSScriptRoot '..\dist')
)
$ErrorActionPreference = 'Stop'
$Version = (Get-Content -Raw -LiteralPath "$PSScriptRoot\..\src-tauri\tauri.conf.json" | ConvertFrom-Json).version
if ($Version -notmatch '^\d+\.\d+\.\d+$') { throw 'Version invalide.' }
$binary = Get-Item -LiteralPath (Join-Path $Dist 'RustCord.exe')
if ($binary.VersionInfo.ProductName -cne 'RustCord' -or $binary.VersionInfo.FileDescription -cne 'RustCord' -or
    $binary.VersionInfo.ProductVersion -cne $Version -or $binary.VersionInfo.CompanyName -cne 'devnsanchez') {
    throw 'Identité ou version du programme incorrecte.'
}
$null = [IO.Directory]::CreateDirectory($Output)
$Output = (Resolve-Path $Output).Path
$Dist = (Resolve-Path $Dist).Path
$work = Join-Path ([IO.Path]::GetTempPath()) ('rustcord-build-' + [guid]::NewGuid().ToString('N'))
$null = [IO.Directory]::CreateDirectory($work)
$hash = 'ba63dffc4410ee89193e1cb5a41989991bd77c61068da17e3156d136b7b0b3d8'
if (!$NsisZip) {
    $NsisZip = Join-Path $work 'nsis.zip'
    foreach ($mirror in 'downloads','phoenixnap.dl','netix.dl','master.dl','pilotfiber.dl') {
        & curl.exe --proto '=https' --proto-redir '=https' -fsSL --max-time 40 -o $NsisZip "https://$mirror.sourceforge.net/project/nsis/NSIS%203/3.13/nsis-3.13.zip"
        if (!$LASTEXITCODE -and (Get-FileHash -LiteralPath $NsisZip).Hash -eq $hash) { break }
    }
}
if ((Get-FileHash -LiteralPath $NsisZip).Hash -ne $hash) { throw 'Archive NSIS incorrecte.' }
[IO.Compression.ZipFile]::ExtractToDirectory($NsisZip, $work)
$setup = Join-Path $Output "RustPilot-dorion-$Version-windows-x64-setup.exe"
& "$work\nsis-3.13\makensis.exe" /V2 /WX /INPUTCHARSET UTF8 "/DVERSION=$Version" "/DOUTPUT=$setup" "/DDIST=$Dist" "$PSScriptRoot\RustCord.nsi"
if ($LASTEXITCODE) { throw "Compilation de l’installateur impossible." }
Get-FileHash -LiteralPath $setup
