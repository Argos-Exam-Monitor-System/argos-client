<#
  Homologação local autorizada da SPEC-015. Requer token elevado.
  Não reinicia, não faz login, não inicia prova e não remove filas dos perfis.
  Install: exige instalação ausente, recusa URLs sem HTTPS e instala.
  UninstallReinstall: só para a instalação fresca registrada pelo próprio teste.
  O resultado JSON guarda apenas verificações, códigos e hashes, sem credenciais.
#>
param(
    [Parameter(Mandatory=$true)] [ValidateSet('Install','UninstallReinstall')] [string] $Phase,
    [Parameter(Mandatory=$true)] [string] $Msi,
    [Parameter(Mandatory=$true)] [string] $Output,
    [Parameter(Mandatory=$true)] [string] $ApiUrl,
    [Parameter(Mandatory=$true)] [string] $KeycloakIssuer,
    [string] $Baseline,
    [switch] $ResumeReinstall,
    [string] $Version='0.1.1',
    [Parameter(Mandatory=$true)] [ValidatePattern('^[0-9a-fA-F]{64}$')] [string] $ExpectedSha256
)
$ErrorActionPreference='Stop'
$checks=New-Object 'System.Collections.Generic.List[object]'
$report=[ordered]@{ phase=$Phase; status='running'; version=$Version; checks=$checks }

function Check([string]$name,[bool]$passed) {
    $checks.Add([ordered]@{name=$name;passed=$passed})
    if (-not $passed) { throw ('Verificacao falhou: '+$name) }
}

function Assert-NoClients {
    # Não encerra processos ou interrompe prova. O operador controla as paradas.
    $clients=@(Get-Process -Name 'argos-client' -ErrorAction SilentlyContinue)
    Check 'nenhum_cliente_aberto' ($clients.Count -eq 0)
}

function Msi-Run([bool]$uninstall,[bool]$withUrls,[switch]$InvalidUrls) {
    $operation=if($uninstall){'/x'}else{'/i'}
    $arguments=@($operation,('"'+$script:package+'"'),'/qn','/norestart','MSIRESTARTMANAGERCONTROL=Disable')
    if($InvalidUrls) { $arguments+=@('API_URL="http://synthetic.invalid/api/v1"','KEYCLOAK_ISSUER="http://synthetic.invalid/realm"') }
    elseif($withUrls) { $arguments+=@(('API_URL="'+$ApiUrl+'"'),('KEYCLOAK_ISSUER="'+$KeycloakIssuer+'"')) }
    $process=Start-Process -FilePath (Join-Path $env:WINDIR 'System32/msiexec.exe') -ArgumentList $arguments -Wait -PassThru -WindowStyle Hidden
    return $process.ExitCode
}

function Verify-Installed {
    $config=Get-ItemProperty -LiteralPath 'HKLM:\SOFTWARE\Argos'
    Check 'versao_instalada' ($config.Version -eq $Version)
    Check 'api_configurada' ($config.ApiBaseUrl -eq $ApiUrl)
    Check 'emissor_configurado' ($config.KeycloakIssuer -eq $KeycloakIssuer)
    $run=Get-ItemPropertyValue -LiteralPath 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Run' -Name ARGOS
    Check 'inicio_no_login' ($run -ieq ('"'+(Join-Path $script:program 'argos-client.exe')+'"'))
    $repo=Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
    foreach($pair in @(@('argos-client.exe','argos-client.exe'),@('argos-update.exe',('argos-update-'+$Version+'.exe')))) {
        $expected=Get-FileHash -Algorithm SHA256 -LiteralPath (Join-Path (Join-Path $repo 'target/release') $pair[0])
        $actual=Get-FileHash -Algorithm SHA256 -LiteralPath (Join-Path $script:program $pair[1])
        Check ('binario_instalado_'+$pair[0]) ($actual.Hash -eq $expected.Hash)
    }
    $lock=Get-Item -LiteralPath (Join-Path $script:data 'update.lock') -Force
    Check 'arquivo_de_coordenacao_vazio' ($lock.Length -eq 0 -and -not ($lock.Attributes -band [IO.FileAttributes]::ReparsePoint))
    $acl=Get-Acl -LiteralPath $lock.FullName
    Check 'dacl_da_coordenacao_protegida' $acl.AreAccessRulesProtected
    $readRule=$false
    $writeMask=0x000D0116 # escrever/apender, atributos, apagar, mudar DACL/dono
    foreach($rule in $acl.GetAccessRules($true,$true,[Security.Principal.SecurityIdentifier])) {
        if($rule.AccessControlType -eq 'Allow' -and $rule.IdentityReference.Value -eq 'S-1-5-11') {
            $readRule=$true
            Check 'usuarios_sem_escrita_na_coordenacao' (([int]$rule.FileSystemRights -band $writeMask) -eq 0)
        }
    }
    Check 'usuarios_podem_ler_coordenacao' $readRule
    $task=Get-ScheduledTask -TaskPath '\ARGOS\' -TaskName Atualizar
    $account=$task.Principal.UserId
    if($account -match '^S-1-') { $sid=New-Object Security.Principal.SecurityIdentifier($account) }
    else { $sid=(New-Object Security.Principal.NTAccount($account)).Translate([Security.Principal.SecurityIdentifier]) }
    Check 'tarefa_como_system' ($sid.Value -eq 'S-1-5-18')
    Check 'tarefa_usa_atualizador_versionado' ($task.Actions.Execute.Trim('"') -ieq (Join-Path $script:program ('argos-update-'+$Version+'.exe')))
    Check 'gatilho_de_logon' (@($task.Triggers | Where-Object {$_.CimClass.CimClassName -eq 'MSFT_TaskLogonTrigger'}).Count -gt 0)
}

try {
    $identity=[Security.Principal.WindowsIdentity]::GetCurrent()
    $principal=New-Object Security.Principal.WindowsPrincipal($identity)
    Check 'token_elevado' ($principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator))
    foreach($value in @($ApiUrl,$KeycloakIssuer)) {
        $uri=[uri]$value
        Check 'endpoint_https_sem_credenciais' ($uri.IsAbsoluteUri -and $uri.Scheme -eq 'https' -and -not $uri.UserInfo -and -not $uri.Query -and -not $uri.Fragment -and $value -notmatch '["\r\n]')
    }
    $script:package=(Resolve-Path -LiteralPath $Msi).Path
    Check 'hash_do_pacote' ((Get-FileHash -Algorithm SHA256 -LiteralPath $script:package).Hash -ieq $ExpectedSha256)
    $script:program=Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'ARGOS'
    $script:data=Join-Path ([Environment]::GetFolderPath('CommonApplicationData')) 'Argos'
    Assert-NoClients
    if($Phase -eq 'Install') {
        Check 'registro_inicial_ausente' (-not (Test-Path -LiteralPath 'HKLM:\SOFTWARE\Argos'))
        $before=[ordered]@{
            program=(Test-Path -LiteralPath $script:program)
            data=(Test-Path -LiteralPath $script:data)
            task=(@(Get-ScheduledTask -TaskPath '\ARGOS\' -TaskName Atualizar -ErrorAction SilentlyContinue).Count -gt 0)
        }
        $report['baseline']=$before
        Check 'ambiente_sem_recursos_argos_anteriores' (-not $before.program -and -not $before.data -and -not $before.task)
        $negative=Msi-Run $false $false -InvalidUrls
        $report['invalid_urls_exit']=$negative
        Check 'msi_recusa_urls_sem_https' ($negative -eq 1603)
        Check 'falha_nao_cria_configuracao' (-not (Test-Path -LiteralPath 'HKLM:\SOFTWARE\Argos'))
    } else {
        Check 'baseline_de_instalacao_informado' ([bool]$Baseline)
        $prior=Get-Content -Raw -LiteralPath $Baseline | ConvertFrom-Json
        Check 'baseline_fresco_confirmado' ($prior.status -eq 'passed' -and $prior.phase -eq 'Install' -and -not $prior.baseline.program -and -not $prior.baseline.data -and -not $prior.baseline.task)
        if ($ResumeReinstall) {
            Check 'relatorio_anterior_disponivel' (Test-Path -LiteralPath $Output)
            $previous=Get-Content -Raw -LiteralPath $Output | ConvertFrom-Json
            Check 'desinstalacao_anterior_comprovada' ($previous.phase -eq 'UninstallReinstall' -and $previous.version -eq $Version -and ($previous.uninstall_exit -eq 0 -or $previous.uninstall_exit -eq 3010) -and -not $previous.PSObject.Properties['install_exit'])
            $evidenceHash=(Get-FileHash -Algorithm SHA256 -LiteralPath $Output).Hash.ToLowerInvariant()
            $archive=$Output+'.before-resume-'+$evidenceHash.Substring(0,12)+'.json'
            Copy-Item -LiteralPath $Output -Destination $archive
            $report['previous_uninstall_report_sha256']=$evidenceHash
            $report['resumed_after_uninstall']=$true
            $uninstall=$previous.uninstall_exit
        } else {
            Verify-Installed
            $uninstall=Msi-Run $true $false
        }
        $report['uninstall_exit']=$uninstall
        Check 'desinstalacao_concluida' ($uninstall -eq 0 -or $uninstall -eq 3010)
        Check 'registro_removido' (-not (Test-Path -LiteralPath 'HKLM:\SOFTWARE\Argos'))
        Check 'programa_removido' (-not (Test-Path -LiteralPath $script:program))
        Check 'dados_comuns_removidos' (-not (Test-Path -LiteralPath $script:data))
        Check 'tarefa_removida' (@(Get-ScheduledTask -TaskPath '\ARGOS\' -TaskName Atualizar -ErrorAction SilentlyContinue).Count -eq 0)
        # Get-ItemPropertyValue lanca PSArgumentException se o valor foi removido,
        # mesmo com SilentlyContinue. Ler a colecao distingue ausencia de falha.
        $run=(Get-ItemProperty -LiteralPath 'HKLM:\SOFTWARE\Microsoft\Windows\CurrentVersion\Run').PSObject.Properties['ARGOS']
        Check 'inicio_no_login_removido' ($null -eq $run)
    }
    $install=Msi-Run $false $true
    $report['install_exit']=$install
    Check 'instalacao_concluida' ($install -eq 0 -or $install -eq 3010)
    Verify-Installed
    $report['status']='passed'
} catch {
    $report['status']='failed'
    $report['error_type']=$_.Exception.GetType().Name
    # Mensagens só de Check, sem despejar detalhes do ambiente ou logs do instalador.
    if($_.Exception.Message.StartsWith('Verificacao falhou: ')) { $report['failed_check']=$_.Exception.Message.Substring(20) }
} finally {
    $directory=Split-Path -Parent $Output
    if(-not (Test-Path -LiteralPath $directory)) { New-Item -ItemType Directory -Path $directory | Out-Null }
    $report | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $Output -Encoding UTF8
}
Write-Output ('Homologacao '+$report.status+'; resultado em '+$Output)
if($report.Contains('failed_check')) {
    if($report.failed_check -eq 'token_elevado') {
        Write-Output 'Abra um PowerShell como administrador e execute novamente. Nenhuma instalacao foi iniciada.'
    } else {
        Write-Output ('Verificacao interrompida: '+$report.failed_check)
    }
}
if($report.status -ne 'passed') { exit 1 }
