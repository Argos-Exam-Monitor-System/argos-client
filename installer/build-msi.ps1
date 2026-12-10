<#
  Gera o MSI do cliente ARGOS (SPEC-015, entrega 3) com o WiX Toolset 7.0.1.

  Antes, na raiz do repositório:
    cargo build --release --locked -p argos-client -p argos-update
    dotnet tool install --global wix --version 7.0.1
    wix eula accept wix7      # licença OSMF do WiX (SPEC-015, L-07)

  Uso:
    ./installer/build-msi.ps1 [-BinDir target/release] [-Output target/msi/argos-client.msi]

  A versão vem do workspace (Cargo.toml) e vai para o MSI e para o valor Version do
  registro, com que o atualizador compara.
#>
param(
    [string] $BinDir = 'target/release',
    [string] $Output = 'target/msi/argos-client.msi',
    [string] $Version
)
$ErrorActionPreference = 'Stop'

$root = Split-Path -Parent $PSScriptRoot
if (-not $Version) {
    $metadata = cargo metadata --no-deps --format-version 1 --manifest-path (Join-Path $root 'Cargo.toml') |
        ConvertFrom-Json
    $Version = ($metadata.packages | Where-Object name -eq 'argos-client').version
}
if ($Version -notmatch '^\d+\.\d+\.\d+$') {
    throw "versão inválida para o MSI: '$Version'"
}

$client = (Resolve-Path (Join-Path $BinDir 'argos-client.exe')).Path
$updater = (Resolve-Path (Join-Path $BinDir 'argos-update.exe')).Path
New-Item -ItemType Directory -Force -Path (Split-Path -Parent $Output) | Out-Null

wix build -arch x64 `
    -d "Version=$Version" `
    -d "ClientExe=$client" `
    -d "UpdaterExe=$updater" `
    -o $Output `
    (Join-Path $PSScriptRoot 'argos.wxs')
if ($LASTEXITCODE -ne 0) {
    throw "wix build falhou com o código $LASTEXITCODE"
}
Write-Output "MSI $Version gerado em $Output"
