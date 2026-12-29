# Synthetic files and in-memory registry only. No UI, installed programs or profiles.
$ErrorActionPreference = 'Stop'
Add-Type -Path "$PSScriptRoot\NotificationIdentity.cs"
$foreign = [IO.File]::ReadAllText("$PSScriptRoot\NotificationIdentity.cs").Replace('RustCordNotificationIdentity','ForeignIdentity').Replace('com.spikehd.dorion','test.foreign')
Add-Type -TypeDefinition $foreign
$root = Join-Path ([IO.Path]::GetTempPath()) ('rustcord-test-' + [guid]::NewGuid().ToString('N'))
$null = [IO.Directory]::CreateDirectory($root)
$tokens = $errors = $null
$ast = [Management.Automation.Language.Parser]::ParseFile("$PSScriptRoot\Install.ps1",[ref]$tokens,[ref]$errors)
if ($errors.Count) { throw $errors[0] }
foreach ($name in 'Set-Payload','Assert-PlainPath','Test-ClientCommand','Undo-Changes','Publish-Shortcut','Set-Field','Get-Field','Update-NotificationName') {
    $def = $ast.Find({param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq $name},$true)
    . ([scriptblock]::Create($def.Extent.Text))
}
$undo = [Collections.Stack]::new()
$token = [Guid]::NewGuid().ToString('N')
$exe = Join-Path $root 'RustCord.exe'
$old = Join-Path $root 'Dorion.exe'
$original = Join-Path $root 'original.txt'
$payload = Join-Path $root 'test.txt'
$appId = 'com.spikehd.dorion'
$base = $root
$programs = Join-Path $root 'Programs'
$start = Join-Path $programs 'RustCord.lnk'
$legacy = Join-Path $programs 'Dorion.lnk'
$pin = Join-Path $root 'RustCord.lnk'
$temp = Join-Path $root 'temp.lnk'
try {
    # Reproduce NSIS's working directory in a fresh Windows PowerShell 5.1
    # process. The fixture is plain text, never an executable library.
    $loader = $ast.Find({param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq 'Import-NotificationIdentity'},$true)
    if (!$loader) { throw 'Notification loader missing.' }
    $fixture = Join-Path $root 'System.dll'
    $source = Join-Path $root 'NotificationIdentity.cs'
    $probe = Join-Path $root 'load.ps1'
    try {
        [IO.File]::WriteAllText($fixture,'Placeholder for the NSIS plug-in')
        [IO.File]::Copy("$PSScriptRoot\NotificationIdentity.cs",$source)
        $check = @'
$ErrorActionPreference = 'Stop'
if (![IO.File]::Exists([IO.Path]::Combine([Environment]::CurrentDirectory,'System.dll'))) { throw 'Wrong working directory.' }
Import-NotificationIdentity "$PSScriptRoot\NotificationIdentity.cs"
if (![RustCordNotificationIdentity].IsPublic) { throw 'Notification helper unavailable.' }
'@
        [IO.File]::WriteAllText($probe, $loader.Extent.Text + [Environment]::NewLine + $check)
        Push-Location -LiteralPath $root
        try {
            & "$env:SystemRoot\System32\WindowsPowerShell\v1.0\powershell.exe" -NoLogo -NoProfile -NonInteractive -File $probe
            if ($LASTEXITCODE) { throw 'PowerShell failed to compile the notification helper beside System.dll.' }
        } finally { Pop-Location }
        'NSIS System.dll collision test passed.'
    } finally {
        foreach ($file in @($probe,$source,$fixture)) { [IO.File]::Delete($file) }
    }
    foreach ($line in @($old,('"'+$old+'" --startup'),('"'+$exe+'" "%1"'))) {
        if (!(Test-ClientCommand $line)) { throw 'Known path not recognised.' }
    }
    foreach ($line in @('',"$old.exe",("$old" + 'Z'),('Y' + $exe))) {
        if (Test-ClientCommand $line) { throw 'Refusing foreign executable failed.' }
    }
    [IO.File]::WriteAllText($original,'hello')
    [IO.File]::WriteAllText($old,'legacy')
    [IO.File]::WriteAllText($payload,'new')
    Set-Payload $original $payload
    Set-Payload $old
    Set-Payload $exe $payload
    if ([IO.File]::Exists($old) -or [IO.File]::ReadAllText($exe) -ne 'new') { throw 'Migration failed.' }
    Undo-Changes
    if ([IO.File]::Exists($exe) -or [IO.File]::ReadAllText($old) -ne 'legacy' -or [IO.File]::ReadAllText($original) -ne 'hello') { throw 'Rollback failed.' }
    'Migration and rollback tests passed.'

    $null = [IO.Directory]::CreateDirectory($programs)
    $shell = New-Object -ComObject WScript.Shell
    Publish-Shortcut $shell $temp $start
    if ([RustCordNotificationIdentity]::Read($start) -cne $appId -or $shell.CreateShortcut($start).TargetPath -ne $exe) {
        throw 'Missing Start identity or incorrect executable.'
    }
    $before = (Get-FileHash -LiteralPath $start).Hash
    [RustCordNotificationIdentity]::Bind($start)
    if ((Get-FileHash -LiteralPath $start).Hash -ne $before) { throw 'Duplicate binding rewrote shortcut.' }
    Publish-Shortcut $shell $temp $pin
    if ([RustCordNotificationIdentity]::Read($pin) -cne '') { throw 'Unexpected pinned identity.' }
    Undo-Changes

    $link = $shell.CreateShortcut($legacy)
    $link.TargetPath = $old
    $link.Arguments = '--startup'
    $link.Description = 'Dorion'
    $link.Save()
    Publish-Shortcut $shell $temp $start $legacy
    $link = $shell.CreateShortcut($start)
    if ([RustCordNotificationIdentity]::Read($start) -cne $appId -or $link.TargetPath -ne $exe -or
        $link.Arguments -cne '--startup' -or $link.Description -cne 'RustCord' -or $link.WorkingDirectory -ne $base) {
        throw 'Shortcut migration did not preserve the expected link properties.'
    }
    [ForeignIdentity]::Bind($legacy)
    $before = (Get-FileHash -LiteralPath $start).Hash
    $refused = $false
    try { Publish-Shortcut $shell $temp $start $legacy } catch {
        if ($_.Exception.GetBaseException().Message -notlike '*different application*') { throw }
        $refused = $true
    }
    if (!$refused -or (Get-FileHash -LiteralPath $start).Hash -ne $before -or [IO.File]::Exists($temp) -or
        [RustCordNotificationIdentity]::Read($legacy) -cne 'test.foreign') { throw 'Foreign identity overwritten.' }
    Undo-Changes
    if ([IO.File]::Exists($start) -or [IO.File]::Exists($pin)) { throw 'Shortcut rollback failed.' }
    'Notification shortcut tests passed.'

    # Exercise the actual Set-Field / Undo-Changes with a synthetic registry key.
    $expectedIcon = Join-Path $root 'icons\icon.ico'
    $user = [PSCustomObject]@{DisplayName = $null; IconUri = $null; Kinds = @{}}
    $user | Add-Member ScriptMethod CreateSubKey {
        param($key)
        if ($key -cne 'Software\Classes\AppUserModelId\com.spikehd.dorion') { throw 'Unexpected key.' }
        return $this
    }
    $user | Add-Member ScriptMethod OpenSubKey {
        param($key)
        if (!$this.Kinds.Count) { return $null }
        return $this.CreateSubKey($key)
    }
    $user | Add-Member ScriptMethod GetValue { param($name) return $this.$name }
    $user | Add-Member ScriptMethod GetValueKind { param($name) return $this.Kinds[$name] }
    $user | Add-Member ScriptMethod SetValue { param($name,$value,$kind) $this.$name = $value; $this.Kinds[$name] = $kind }
    $user | Add-Member ScriptMethod DeleteValue { param($name) $this.$name = $null; $this.Kinds.Remove($name) }
    $user | Add-Member ScriptMethod Dispose {}
    $install = $true
    Update-NotificationName
    Update-NotificationName
    if ($user.DisplayName -cne 'RustCord' -or $user.IconUri -cne $expectedIcon -or $undo.Count -ne 2 -or
        $user.Kinds.DisplayName -ne 'ExpandString' -or $user.Kinds.IconUri -ne 'ExpandString') {
        throw 'Notification identity not registered exactly once.'
    }
    Undo-Changes
    if ($null -ne $user.DisplayName -or $null -ne $user.IconUri) { throw 'Registration rollback failed.' }
    foreach ($prior in 'Dorion','RustCord') {
        $user.SetValue('DisplayName',$prior,'String')
        $user.SetValue('IconUri',$expectedIcon,'String')
        Update-NotificationName
        if ($user.DisplayName -cne 'RustCord' -or $user.Kinds.DisplayName -ne 'ExpandString' -or
            $user.Kinds.IconUri -ne 'ExpandString') { throw 'Legacy identity migration failed.' }
        Undo-Changes
        if ($user.DisplayName -cne $prior -or $user.Kinds.DisplayName -ne 'String' -or
            $user.Kinds.IconUri -ne 'String') { throw 'Legacy registration rollback failed.' }
    }
    $user.SetValue('DisplayName','Other','String')
    foreach ($install in $true,$false) {
        Update-NotificationName
        if ($undo.Count) { throw 'Foreign identity changed.' }
    }
    $user.SetValue('DisplayName','Dorion','String')
    $user.SetValue('IconUri','custom.ico','String')
    $install = $true
    Update-NotificationName
    if ($user.DisplayName -cne 'RustCord' -or $user.IconUri -cne 'custom.ico') { throw 'Custom icon overwritten.' }
    $install = $false
    Update-NotificationName
    if ($null -ne $user.DisplayName -or $user.IconUri -cne 'custom.ico') { throw 'Custom icon removed.' }
    Undo-Changes
    $user.SetValue('DisplayName','RustCord','ExpandString')
    $user.SetValue('IconUri',$expectedIcon,'ExpandString')
    Update-NotificationName
    Update-NotificationName
    if ($null -ne $user.DisplayName -or $null -ne $user.IconUri -or $undo.Count -ne 2) { throw 'Own identity not removed.' }
    Undo-Changes
    if ($user.DisplayName -cne 'RustCord' -or $user.IconUri -cne $expectedIcon) { throw 'Uninstall rollback failed.' }
    'Notification name, icon and rollback tests passed.'
} finally {
    foreach ($p in @($original,$old,$payload,$exe,$legacy,$start,$pin,$temp)) { [IO.File]::Delete($p) }
    if ([IO.Directory]::Exists($programs)) { [IO.Directory]::Delete($programs) }
    [IO.Directory]::Delete($root)
}
