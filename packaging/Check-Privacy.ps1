#requires -Version 7.0
param([Parameter(Mandatory)][string]$File)
$ErrorActionPreference = 'Stop'
$data = [IO.File]::ReadAllBytes((Resolve-Path $File).Path)
$raw = [Text.Encoding]::ASCII.GetString($data).Replace([string][char]0,'').Replace('\','/')
foreach ($path in @($env:USERPROFILE,$env:GITHUB_WORKSPACE)) {
    if ($path -and $raw.Contains($path.Replace('\','/'), [StringComparison]::OrdinalIgnoreCase)) { throw 'Chemin de compilation détecté.' }
}
if ($raw -match '(?i)[a-z]:/+users/+[^/]+/') { throw 'Chemin de profil détecté.' }
'Contrôle des chemins privés réussi.'
