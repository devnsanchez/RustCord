#requires -Version 5.1
param(
    [Parameter(Mandatory)][ValidateSet('install','uninstall')][string]$Mode,
    [Parameter(Mandatory)][ValidatePattern('^\d+\.\d+\.\d+$')][string]$Version
)
$ErrorActionPreference = 'Stop'
$install = $Mode -eq 'install'
$base = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'Dorion'
$exe = Join-Path $base 'RustCord.exe'
$old = Join-Path $base 'Dorion.exe'
$remove = Join-Path $base 'Uninstall.exe'
$programs = [Environment]::GetFolderPath('Programs','DoNotVerify')
$run = 'Software\Microsoft\Windows\CurrentVersion\Run'
$approved = 'Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run'
$arp = 'Software\Microsoft\Windows\CurrentVersion\Uninstall'
$entry = "$arp\RustCord"
$protocol = 'Software\Classes\discord'
$appId = 'com.spikehd.dorion'
$user = [Microsoft.Win32.Registry]::CurrentUser
$undo = [Collections.Stack]::new()
$token = [Guid]::NewGuid().ToString('N')

function Assert-PlainPath([string]$Path) {
    if ((Test-Path -LiteralPath $Path) -and ([IO.File]::GetAttributes($Path) -band [IO.FileAttributes]::ReparsePoint)) {
        throw "Emplacement redirige. Installation interrompue."
    }
}
function Set-Payload([string]$Path, [string]$Source) {
    Assert-PlainPath $Path
    $present = [IO.File]::Exists($Path)
    if (!$present -and !$Source) { return }
    $backup = "$Path.$token.bak"
    $stage = "$Path.$token.tmp"
    try {
        if ($Source) {
            [IO.File]::Copy($Source, $stage)
            if ($present) { [IO.File]::Replace($stage,$Path,$backup) }
            else { [IO.File]::Move($stage,$Path) }
        } else { [IO.File]::Move($Path,$backup) }
        $undo.Push(@{Path=$Path;Backup=$backup;Previous=$present;Written=[bool]$Source})
    } finally { [IO.File]::Delete($stage) }
}
function Set-Field($Key, $Name, $Value, $Kind = 'String') {
    $sub = $user.CreateSubKey($Key)
    try {
        $prior = $sub.GetValue($Name, $null, 'DoNotExpandEnvironmentNames')
        if ($null -eq $prior -and $null -eq $Value) { return }
        $type = if ($null -ne $prior) { $sub.GetValueKind($Name) }
        if ($null -eq $Value) { $sub.DeleteValue($Name, $false) }
        else { $sub.SetValue($Name, $Value, $Kind) }
        $undo.Push(@{Key=$Key;Name=$Name;Value=$prior;Kind=$type})
    } finally { $sub.Dispose() }
}
function Get-Field($Key, $Name) {
    $sub = $user.OpenSubKey($Key)
    if (!$sub) { return $null }
    try { return ,$sub.GetValue($Name) } finally { $sub.Dispose() }
}
function Undo-Changes {
    while ($undo.Count) {
        $item = $undo.Pop()
        try {
            if ($item.Key) {
                $sub = $user.CreateSubKey($item.Key)
                try {
                    if ($null -eq $item.Value) { $sub.DeleteValue($item.Name, $false) }
                    else { $sub.SetValue($item.Name, $item.Value, $item.Kind) }
                } finally { $sub.Dispose() }
            } elseif (!$item.Previous) { [IO.File]::Delete($item.Path) }
            elseif (!$item.Written) { [IO.File]::Move($item.Backup,$item.Path) }
            else { [IO.File]::Replace($item.Backup,$item.Path,[NullString]::Value) }
        } catch { Write-Warning 'Restauration manuelle necessaire. Sauvegardes .bak conservees.' }
    }
}
function Test-ClientCommand([string]$Line) {
    foreach ($path in @($old,$exe)) {
        if ($Line -match ('^"?'+[Regex]::Escape($path)+'"?(?:\s|$)')) { return $true }
    }
    return $false
}
function Test-WebView {
    # https://learn.microsoft.com/microsoft-edge/webview2/concepts/distribution
    $runtime = '{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}'
    foreach ($path in @("HKCU:\Software\Microsoft\EdgeUpdate\Clients\$runtime","HKLM:\Software\WOW6432Node\Microsoft\EdgeUpdate\Clients\$runtime")) {
        $pv = Get-ItemPropertyValue -LiteralPath $path -Name 'pv' -ErrorAction SilentlyContinue
        if ($pv -match '^\d+\.\d+\.\d+\.\d+$' -and [version]$pv -gt [version]'0.0.0.0') { return $true }
    }
    return $false
}
function Install-WebView {
    if (Test-WebView) { return }
    $setup = Join-Path $PSScriptRoot 'MicrosoftEdgeWebview2Setup.exe'
    $ProgressPreference = 'SilentlyContinue'
    Invoke-WebRequest -UseBasicParsing -Uri 'https://go.microsoft.com/fwlink/p/?LinkId=2124703' -OutFile $setup -TimeoutSec 90
    $signature = Get-AuthenticodeSignature -LiteralPath $setup
    if ($signature.Status -ne 'Valid' -or $signature.SignerCertificate.Subject -notmatch '(^|, )CN=Microsoft Corporation(,|$)') {
        throw 'Signature de Microsoft WebView2 invalide.'
    }
    $worker = Start-Process -FilePath $setup -ArgumentList '/silent','/install' -WindowStyle Hidden -PassThru -Wait
    if (!(Test-WebView)) { throw "Microsoft WebView2 indisponible ($($worker.ExitCode))." }
}
function Import-NotificationIdentity([string]$Source) {
    # NSIS also extracts a native plug-in named System.dll into the working
    # directory. Windows PowerShell must reference the loaded .NET assembly.
    if ($PSVersionTable.PSEdition -eq 'Desktop') {
        Add-Type -Path $Source -ReferencedAssemblies ([System.ComponentModel.Component].Assembly.Location)
    } else {
        Add-Type -Path $Source
    }
}
function Update-NotificationName {
    $key = "Software\Classes\AppUserModelId\$appId"
    $iconPath = Join-Path $base 'icons\icon.ico'
    $sub = $user.OpenSubKey($key)
    try {
        $name = $icon = $null
        if ($sub) {
            $name = $sub.GetValue('DisplayName',$null,'DoNotExpandEnvironmentNames')
            $icon = $sub.GetValue('IconUri',$null,'DoNotExpandEnvironmentNames')
        }
        if ($install) {
            if ($null -ne $name -and $name -notin @('','Dorion','RustCord')) { return }
            if ($name -cne 'RustCord' -or $sub.GetValueKind('DisplayName') -ne 'ExpandString') {
                Set-Field $key 'DisplayName' 'RustCord' 'ExpandString'
            }
            if ($null -eq $icon -or $icon -ceq '' -or
                ($icon -eq $iconPath -and $sub.GetValueKind('IconUri') -ne 'ExpandString')) {
                Set-Field $key 'IconUri' $iconPath 'ExpandString'
            }
        } elseif ($name -ceq 'RustCord') {
            if ($icon -eq $iconPath) { Set-Field $key 'IconUri' $null }
            Set-Field $key 'DisplayName' $null
        }
    } finally { if ($sub) { $sub.Dispose() } }
}
function Publish-Shortcut($Shell, [string]$Temp, [string]$Destination, [string]$Source) {
    try {
        if ($Source) { [IO.File]::Copy($Source,$Temp) }
        $link = $Shell.CreateShortcut($Temp)
        $link.TargetPath = $exe
        $link.IconLocation = "$exe,0"
        $link.WorkingDirectory = $base
        $link.Description = 'RustCord'
        $link.Save()
        if ($Destination -eq (Join-Path $programs 'RustCord.lnk')) {
            [RustCordNotificationIdentity]::Bind($Temp)
            if ([RustCordNotificationIdentity]::Read($Temp) -cne $appId) {
                throw 'Identite de notification RustCord incorrecte.'
            }
        }
        Set-Payload $Destination $Temp
    } finally { [IO.File]::Delete($Temp) }
}
function Update-Shortcuts {
    $shell = New-Object -ComObject WScript.Shell
    $dest = Join-Path $programs 'RustCord.lnk'
    $temp = Join-Path $PSScriptRoot "$token.lnk"
    $created = $false
    $pinned = Join-Path ([Environment]::GetFolderPath('ApplicationData')) 'Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar'
    $desktop = [Environment]::GetFolderPath('DesktopDirectory','DoNotVerify')
    foreach ($folder in @($programs,$desktop,$pinned)) {
        if (![IO.Directory]::Exists($folder)) { continue }
        foreach ($name in @('RustCord.lnk','Dorion.lnk')) {
            $path = Join-Path $folder $name
            if (![IO.File]::Exists($path)) { continue }
            $link = $shell.CreateShortcut($path)
            if ($link.TargetPath -notin @($exe,$old)) {
                if ($path -eq $dest) { throw 'Raccourci RustCord deja utilise.' }
                continue
            }
            if (!$install) { Set-Payload $path; continue }
            $new = Join-Path $folder 'RustCord.lnk'
            if ($path -ne $new -and [IO.File]::Exists($new) -and $shell.CreateShortcut($new).TargetPath -notin @($old,$exe)) { throw 'Raccourci protege.' }
            if ($new -ne $dest -or !$created) { Publish-Shortcut $shell $temp $new $path }
            if ($new -ne $path) { Set-Payload $path }
            if ($new -eq $dest) { $created = $true }
        }
    }
    if ($install -and !$created) {
        Publish-Shortcut $shell $temp $dest
    }
    if ($install) {
        $startup = [Environment]::GetFolderPath('Startup','DoNotVerify')
        $helper = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'DorionBandeau'
        foreach ($name in @('Dorion - Bandeau de partage.lnk','RustCord - Bandeau de partage.lnk')) {
            $path = Join-Path $startup $name
            if (![IO.File]::Exists($path)) { continue }
            if ($shell.CreateShortcut($path).TargetPath -in @("$helper\RustCordBandeau.exe","$helper\DorionBandeau.exe")) {
                Set-Payload $path
            }
        }
    }
}

# The updater never terminates another session. Refuse changes when files are in use.
if (![Environment]::Is64BitProcess) { throw 'Windows x64 requis.' }
$lock = [Threading.Mutex]::new($false,'Local\RustCord-Installer')
$held = $false
try {
    try { $held = $lock.WaitOne(0) } catch [Threading.AbandonedMutexException] { $held = $true }
    if (!$held) { throw 'Installation de RustCord en cours.' }
    foreach ($p in @($base,$exe,$old,$remove,"$base\icons","$base\extension")) { Assert-PlainPath $p }
    $location = Get-Field $entry 'InstallLocation'
    if ($location -and $location -ne $base) { throw 'Installation existante dans un autre dossier.' }
    $current = Get-Field $entry 'DisplayVersion'
    if ($current -and [version]$current -gt [version]$Version) { throw 'Une version plus recente est installee.' }
    if (!$install -and ($location -ne $base -or (Get-Field $entry 'UninstallString') -ne ('"' + $remove + '"'))) { throw 'Installation RustCord non reconnue.' }
    foreach ($path in @($old,$exe)) {
        if (![IO.File]::Exists($path)) { continue }
        $info = [Diagnostics.FileVersionInfo]::GetVersionInfo($path)
        if ($info.ProductName -notin @('RustCord','Dorion')) { throw 'Client non reconnu.' }
        if ($info.ProductVersion -and [version]$info.ProductVersion -gt [version]"$Version.0") { throw 'Version anterieure refusee.' }
    }
    if (!$current -and [IO.File]::Exists($remove) -and ![IO.File]::Exists($old)) { throw 'Programme de desinstallation non reconnu.' }
    if ($install) {
        $payload = [Diagnostics.FileVersionInfo]::GetVersionInfo("$PSScriptRoot\RustCord.exe")
        if ($payload.ProductVersion -cne $Version -or $payload.ProductName -cne 'RustCord') { throw 'Version du client incorrecte.' }
        Import-NotificationIdentity "$PSScriptRoot\NotificationIdentity.cs"
        Install-WebView
    }
    if (Get-Process -Name RustCord,Dorion,DorionBandeau,RustCordBandeau -ErrorAction SilentlyContinue) { throw 'Quittez RustCord et le compagnon de partage avant de continuer.' }
    if ($install) {
        foreach ($dir in @($base,"$base\icons","$base\extension",$programs)) { $null = [IO.Directory]::CreateDirectory($dir) }
    }
    foreach ($rel in @('RustCord.exe','icons\icon.ico','extension\background.js','extension\manifest.json','extension\dnr-rules.json','NOTICE.md','LICENSE','Shelter-LICENSE','Uninstall.exe')) {
        $source = if ($install) { Join-Path $PSScriptRoot ([IO.Path]::GetFileName($rel)) }
        Set-Payload (Join-Path $base $rel) $source
    }
    Update-Shortcuts
    Update-NotificationName
    $legacy = Get-Field $run 'Dorion'
    if ($install -and (Test-ClientCommand $legacy)) {
        $approvedBytes = Get-Field $approved 'Dorion'
        Set-Field $run 'RustCord' ('"'+$exe+'" --startup')
        if ($approvedBytes -is [byte[]]) {
            Set-Field $approved 'RustCord' $approvedBytes 'Binary'
            Set-Field $approved 'Dorion' $null
        }
        Set-Field $run 'Dorion' $null
    } elseif (!$install -and (Test-ClientCommand (Get-Field $run 'RustCord'))) {
        Set-Field $run 'RustCord' $null
    }
    $owner = Get-Field "$protocol\shell\open\command" ''
    if ($install -and (!$owner -or (Test-ClientCommand $owner))) {
        Set-Field $protocol '' 'URL:RustCord'
        Set-Field $protocol 'URL Protocol' ''
        Set-Field "$protocol\DefaultIcon" '' ('"'+$exe+'",0')
        Set-Field "$protocol\shell\open\command" '' ('"'+$exe+'" "%1"')
    } elseif (!$install -and (Test-ClientCommand $owner)) {
        Set-Field "$protocol\shell\open\command" '' $null
        Set-Field "$protocol\DefaultIcon" '' $null
        Set-Field $protocol '' $null
        Set-Field $protocol 'URL Protocol' $null
    }
    if ($install) {
        $helper = Join-Path ([Environment]::GetFolderPath('LocalApplicationData')) 'DorionBandeau'
        if ((Get-Field "$arp\Dorion-MenusFR" 'InstallLocation') -eq $helper -and
            (Get-Field "$arp\Dorion-MenusFR" 'UninstallString') -eq ('"'+$helper+'\Uninstall-MenusFR.exe"')) {
            Set-Field "$arp\Dorion-MenusFR" 'SystemComponent' 1 'DWord'
        }
        $oldFolder = Get-Field "$arp\Dorion" 'InstallLocation'
        if (($oldFolder -and $oldFolder.Trim('"').TrimEnd('\') -eq $base) -or
            ((Get-Field "$arp\Dorion" 'UninstallString') -eq ('"'+$remove+'"') -and [IO.File]::Exists($old))) {
            Set-Field "$arp\Dorion" 'SystemComponent' 1 'DWord'
        }
        if ([IO.File]::Exists($old)) { Set-Payload $old }
        Set-Field $entry 'DisplayName' 'RustCord'
        Set-Field $entry 'Publisher' 'devnsanchez'
        Set-Field $entry 'DisplayIcon' "$exe,0"
        Set-Field $entry 'InstallLocation' $base
        Set-Field $entry 'UninstallString' ('"'+$remove+'"')
        Set-Field $entry 'QuietUninstallString' ('"'+$remove+'" /S')
        Set-Field $entry 'DisplayVersion' $Version
    } else {
        $user.DeleteSubKey($entry,$false)
    }
} catch {
    Undo-Changes
    Write-Output $_.Exception.Message
    exit 1
} finally {
    if ($held) { $lock.ReleaseMutex() }
    $lock.Dispose()
}
foreach ($item in $undo) {
    if (!$item.Backup -or !$item.Previous) { continue }
    # Keep recoverable copies of legacy binaries and shortcuts on migration.
    if ($install -and ($item.Path -eq $old -or ($item.Path -eq $remove -and !$current) -or $item.Path.EndsWith('.lnk') -and !$item.Written)) {
        try {
            $saved = Join-Path $base "Migration\$token"
            [void][IO.Directory]::CreateDirectory($saved)
            $name = [IO.Path]::GetFileName($item.Path) + '.' + [Guid]::NewGuid().ToString('N') + '.bak'
            [IO.File]::Move($item.Backup,(Join-Path $saved $name))
        } catch { Write-Warning 'Sauvegarde conservee sur le volume source.' }
        continue
    }
    try { [IO.File]::Delete($item.Backup) } catch { Write-Warning 'Sauvegarde conservee.' }
}
exit 0
