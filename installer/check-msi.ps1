<#
  Confere as tabelas do MSI gerado, sem instalar (SPEC-015, CA-08 e CA-13): arquivos,
  início no login, configuração no registro, propriedades obrigatórias, tarefa de
  atualização, remoção e proteção contra versão mais antiga.

  Uso: ./installer/check-msi.ps1 -Msi target/msi/argos-client.msi [-Version 0.1.0]
#>
param(
    [Parameter(Mandatory = $true)] [string] $Msi,
    [string] $Version
)
$ErrorActionPreference = 'Stop'

$installer = New-Object -ComObject WindowsInstaller.Installer
function Invoke-Com($target, [string] $name, [string] $kind, [object[]] $arguments) {
    $target.GetType().InvokeMember($name, $kind, $null, $target, $arguments)
}
$database = Invoke-Com $installer 'OpenDatabase' 'InvokeMethod' @((Resolve-Path $Msi).Path, 0)

# Linhas de uma consulta, cada uma como lista de textos.
function Get-Rows([string] $query) {
    $view = Invoke-Com $database 'OpenView' 'InvokeMethod' @($query)
    Invoke-Com $view 'Execute' 'InvokeMethod' @() | Out-Null
    $rows = New-Object System.Collections.Generic.List[object]
    while ($true) {
        $record = Invoke-Com $view 'Fetch' 'InvokeMethod' @()
        if ($null -eq $record) { break }
        $count = Invoke-Com $record 'FieldCount' 'GetProperty' @()
        $fields = @(for ($i = 1; $i -le $count; $i++) { Invoke-Com $record 'StringData' 'GetProperty' @($i) })
        $rows.Add($fields)
    }
    Invoke-Com $view 'Close' 'InvokeMethod' @() | Out-Null
    return , $rows
}

$failures = New-Object System.Collections.Generic.List[string]
function Assert-That([bool] $condition, [string] $what) {
    if ($condition) { Write-Output "ok    $what" } else { Write-Output "FALHA $what"; $failures.Add($what) }
}

$properties = @{}
foreach ($row in (Get-Rows 'SELECT `Property`, `Value` FROM `Property`')) { $properties[$row[0]] = $row[1] }
if ($Version) {
    Assert-That ($properties['ProductVersion'] -eq $Version) "versão do produto $Version"
}
Assert-That ($properties['ALLUSERS'] -eq '1') 'instalação por máquina (ALLUSERS=1)'
Assert-That ($properties['SecureCustomProperties'] -match 'API_URL' -and $properties['SecureCustomProperties'] -match 'KEYCLOAK_ISSUER') 'API_URL e KEYCLOAK_ISSUER seguras'
$summary = Invoke-Com $database 'SummaryInformation' 'GetProperty' @(0)
$template = Invoke-Com $summary 'Property' 'GetProperty' @(7)
Assert-That ($template -like 'x64;*') "pacote de 64 bits ($template)"

$files = (Get-Rows 'SELECT `FileName` FROM `File`') | ForEach-Object { ($_[0] -split '\|')[-1] }
Assert-That ($files -contains 'argos-client.exe') 'argos-client.exe no pacote'
Assert-That ($files -contains 'argos-update.exe') 'argos-update.exe no pacote'
$directories = Get-Rows 'SELECT `Directory`, `Directory_Parent`, `DefaultDir` FROM `Directory`'
Assert-That ([bool]($directories | Where-Object { $_[0] -eq 'INSTALLFOLDER' -and $_[1] -eq 'ProgramFiles64Folder' -and $_[2] -match 'ARGOS' })) 'pasta em Program Files\ARGOS'

# Root 2 = HKEY_LOCAL_MACHINE.
$registry = Get-Rows 'SELECT `Root`, `Key`, `Name`, `Value` FROM `Registry`'
function Find-Value([string] $key, [string] $name) {
    $registry | Where-Object { $_[0] -eq '2' -and $_[1] -eq $key -and $_[2] -eq $name } | ForEach-Object { $_[3] }
}
Assert-That ((Find-Value 'SOFTWARE\Microsoft\Windows\CurrentVersion\Run' 'ARGOS') -eq '"[#ClientExe]"') 'início no login de qualquer usuário (HKLM\...\Run)'
Assert-That ((Find-Value 'SOFTWARE\Argos' 'ApiBaseUrl') -eq '[API_URL]') 'ApiBaseUrl gravada de API_URL'
Assert-That ((Find-Value 'SOFTWARE\Argos' 'KeycloakIssuer') -eq '[KEYCLOAK_ISSUER]') 'KeycloakIssuer gravado de KEYCLOAK_ISSUER'
Assert-That ((Find-Value 'SOFTWARE\Argos' 'Version') -eq '[ProductVersion]') 'Version gravada da versão do produto'
Assert-That ((Find-Value 'SOFTWARE\Argos' 'UpdateUrl') -eq '[UPDATE_URL]') 'UpdateUrl opcional de UPDATE_URL'
# Nome "-" na tabela Registry: a chave inteira sai na desinstalação (RemoveRegistryKey).
Assert-That ([bool]($registry | Where-Object { $_[0] -eq '2' -and $_[1] -eq 'SOFTWARE\Argos' -and $_[2] -eq '-' })) 'chave SOFTWARE\Argos removida na desinstalação'

$launch = (Get-Rows 'SELECT `Condition` FROM `LaunchCondition`') | ForEach-Object { $_[0] }
Assert-That ([bool]($launch | Where-Object { $_ -match 'API_URL << "https://"' -and $_ -match 'KEYCLOAK_ISSUER << "https://"' })) 'instalação exige API_URL e KEYCLOAK_ISSUER em https'
Assert-That ([bool]($launch | Where-Object { $_ -match 'UPDATE_URL << "https://"' })) 'UPDATE_URL, se houver, em https'

# 0x400 = no script (deferred); 0x800 = sem personificar (SYSTEM); 0x100 = rollback.
$actions = @{}
foreach ($row in (Get-Rows 'SELECT `Action`, `Type`, `Source`, `Target` FROM `CustomAction`')) { $actions[$row[0]] = $row }
function Test-Action([string] $id, [string] $target, [int] $bits) {
    $action = $actions[$id]
    $null -ne $action -and $action[2] -eq 'UpdaterExe' -and $action[3] -eq $target -and (([int]$action[1] -band $bits) -eq $bits)
}
Assert-That (Test-Action 'RegistrarTarefa' '--instalar-tarefa' 0xC00) 'tarefa registrada pelo atualizador como SYSTEM'
Assert-That (Test-Action 'RenovarTarefa' '--instalar-tarefa' 0xC00) 'tarefa renovada numa atualização'
Assert-That (Test-Action 'DesfazerTarefa' '--remover' 0xD00) 'tarefa desfeita se a instalação voltar atrás'
Assert-That (Test-Action 'RemoverTarefaEDados' '--remover' 0xC00) 'tarefa e C:\ProgramData\Argos removidas na desinstalação'
$sequence = @{}
foreach ($row in (Get-Rows 'SELECT `Action`, `Condition` FROM `InstallExecuteSequence`')) { $sequence[$row[0]] = $row[1] }
Assert-That ($sequence['RemoverTarefaEDados'] -match 'REMOVE="ALL"' -and $sequence['RemoverTarefaEDados'] -match 'NOT UPGRADINGPRODUCTCODE') 'remoção só na desinstalação, não na atualização'
Assert-That ($sequence['RegistrarTarefa'] -match 'NOT WIX_UPGRADE_DETECTED' -and $sequence['RenovarTarefa'] -match 'WIX_UPGRADE_DETECTED') 'registro na instalação e renovação na atualização'

# Upgrade: uma linha que acha versões mais novas (atributo 2 = OnlyDetect) barra a volta atrás.
$upgrade = Get-Rows 'SELECT `UpgradeCode`, `Attributes`, `ActionProperty` FROM `Upgrade`'
Assert-That ([bool]($upgrade | Where-Object { $_[2] -eq 'WIX_DOWNGRADE_DETECTED' -and (([int]$_[1] -band 2) -eq 2) })) 'versão mais antiga não instala por cima'
Assert-That ([bool]($upgrade | Where-Object { $_[2] -eq 'WIX_UPGRADE_DETECTED' })) 'versão nova substitui a anterior'

if ($failures.Count -gt 0) {
    throw "$($failures.Count) conferência(s) do MSI falharam"
}
Write-Output 'MSI conferido.'
