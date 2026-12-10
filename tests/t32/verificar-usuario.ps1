<# Verifica acesso sem elevacao. Nao altera binarios nem valores do Registro.
   A unica criacao tentada usa arquivo vazio sintetico, removido se for permitida. #>
param([Parameter(Mandatory=$true)][string]$Output)
$ErrorActionPreference='Stop'
$checks=New-Object 'System.Collections.Generic.List[object]'
$report=[ordered]@{status='running';checks=$checks}
function Check([string]$name,[bool]$passed) {
    $checks.Add([ordered]@{name=$name;passed=$passed})
    if(-not $passed){throw ('Verificacao falhou: '+$name)}
}
function Cannot-OpenForWrite([string]$path) {
    $denied=$false
    $file=$null
    try { $file=[IO.File]::Open($path,[IO.FileMode]::Open,[IO.FileAccess]::Write,([IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete)) }
    catch [UnauthorizedAccessException] {$denied=$true}
    catch [Security.SecurityException] {$denied=$true}
    finally {if($file){$file.Dispose()}}
    return $denied
}
try {
    $principal=New-Object Security.Principal.WindowsPrincipal([Security.Principal.WindowsIdentity]::GetCurrent())
    Check 'token_sem_elevacao' (-not $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator))
    $program=Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'ARGOS'
    $data=Join-Path ([Environment]::GetFolderPath('CommonApplicationData')) 'Argos'
    foreach($file in @('argos-client.exe','argos-update-0.1.1.exe')) {
        $path=Join-Path $program $file
        Check ('binario_existe_'+$file) (Test-Path -LiteralPath $path -PathType Leaf)
        Check ('binario_recusa_escrita_'+$file) (Cannot-OpenForWrite $path)
    }
    $probe=Join-Path $program ('synthetic-permission-'+[guid]::NewGuid().ToString('N')+'.tmp')
    $denied=$false
    $created=$false
    try {$file=[IO.File]::Open($probe,[IO.FileMode]::CreateNew,[IO.FileAccess]::Write);$created=$true;$file.Dispose()}
    catch [UnauthorizedAccessException] {$denied=$true}
    catch [Security.SecurityException] {$denied=$true}
    finally {if($created){Remove-Item -LiteralPath $probe}}
    Check 'pasta_do_programa_recusa_criacao' $denied
    $lock=Join-Path $data 'update.lock'
    $read=[IO.File]::Open($lock,[IO.FileMode]::Open,[IO.FileAccess]::Read,([IO.FileShare]::ReadWrite -bor [IO.FileShare]::Delete))
    $read.Dispose()
    Check 'coordenacao_pode_ser_lida' $true
    Check 'coordenacao_recusa_escrita' (Cannot-OpenForWrite $lock)
    $base=[Microsoft.Win32.RegistryKey]::OpenBaseKey([Microsoft.Win32.RegistryHive]::LocalMachine,[Microsoft.Win32.RegistryView]::Registry64)
    $key=$null
    $denied=$false
    try {$key=$base.OpenSubKey('SOFTWARE\Argos',[Microsoft.Win32.RegistryKeyPermissionCheck]::Default,[Security.AccessControl.RegistryRights]::SetValue)}
    catch [UnauthorizedAccessException] {$denied=$true}
    catch [Security.SecurityException] {$denied=$true}
    finally {if($key){$key.Dispose()};$base.Dispose()}
    Check 'configuracao_hklm_recusa_escrita' $denied
    $report['status']='passed'
} catch {
    $report['status']='failed'
    $report['error_type']=$_.Exception.GetType().Name
    if($_.Exception.Message.StartsWith('Verificacao falhou: ')){$report['failed_check']=$_.Exception.Message.Substring(20)}
} finally {
    $report | ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $Output -Encoding UTF8
}
Write-Output ('Verificacao de usuario '+$report.status)
if($report.status -ne 'passed'){exit 1}
