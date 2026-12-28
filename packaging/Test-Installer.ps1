# Synthetic files only. No UI, processes, installed programs, profiles or registry.
$ErrorActionPreference = 'Stop'
$root = Join-Path ([IO.Path]::GetTempPath()) ('rustcord-test-' + [guid]::NewGuid().ToString('N'))
$null = [IO.Directory]::CreateDirectory($root)
$tokens = $errors = $null
$ast = [Management.Automation.Language.Parser]::ParseFile("$PSScriptRoot\Install.ps1",[ref]$tokens,[ref]$errors)
if ($errors.Count) { throw $errors[0] }
foreach ($name in 'Set-Payload','Assert-PlainPath','Test-ClientCommand','Undo-Changes') {
    $def = $ast.Find({param($n) $n -is [Management.Automation.Language.FunctionDefinitionAst] -and $n.Name -eq $name},$true)
    . ([scriptblock]::Create($def.Extent.Text))
}
$undo = [Collections.Stack]::new()
$token = [Guid]::NewGuid().ToString('N')
$exe = Join-Path $root 'RustCord.exe'
$old = Join-Path $root 'Dorion.exe'
$original = Join-Path $root 'original.txt'
$payload = Join-Path $root 'test.txt'
try {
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
} finally {
    foreach ($p in @($original,$old,$payload,$exe)) { [IO.File]::Delete($p) }
    [IO.Directory]::Delete($root)
}
