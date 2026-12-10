# Homologação da T32

Os scripts são manuais. Use somente contas, sessões e dados sintéticos, com
autorização para o computador e o ambiente. As evidências ficam em `target/`.

- `homologar-msi.ps1`: instalação ou desinstalação/reinstalação com token elevado.
  Confere hash e baseline; recusa clientes abertos e preserva filas dos perfis.
  `-ResumeReinstall` só retoma uma desinstalação comprovada no relatório anterior,
  sem tentativa de instalação; arquiva a evidência e confere todas as remoções.
- `verificar-usuario.ps1`: permissões da instalação com token sem elevação.
- `run_real_exit.py`: ensaio da entrega 1 na pilha Docker isolada.
- `homologar-protocolo.py`: ensaio autorizado em `https://argos.murlok.dev`, com
  o núcleo Rust, fila própria, inventário vazio e JPEG desenhado pelo adaptador.

O ensaio do MSI exige `-ExpectedSha256` explícito: use o hash registrado para o
pacote que será homologado. Um hash de uma revisão anterior não aprova o pacote
regenerado, mesmo que ambos se chamem 0.1.1. `-Version`, `-ApiUrl` e
`-KeycloakIssuer` descrevem o resultado esperado; o roteiro instala com URLs
explícitas e não comprova sozinho a instalação sem parâmetros. Os relatórios
históricos de 10/12/2026 se referem ao MSI anterior aos padrões de produção,
conforme a seção 12.21 da SPEC-015. Não repita instalação/desinstalação para
validar apenas uma alteração de workflow.

Para o último, compile o adaptador atual e escolha uma pasta de resultado nova:

```sh
cargo build --release --locked -p argos-client --example protocol_probe
python tests/t32/homologar-protocolo.py --participant-browser --output target/t32-homologacao-nova
```

O roteiro recebe um JSON em entrada oculta, com os objetos `teacher` e
`participant`: ambos têm `username`, e `teacher` tem `password`. O professor usa
o formulário local; o participante faz login pelo SUAP no navegador e retorna
por PKCE a uma porta efêmera em loopback. O script exige a conta de participante
informada. Sem `--participant-browser`, ambos usam login local e precisam de
`password`. Não coloque credenciais em argumentos ou arquivos.

Requer as dependências dos ensaios existentes (`requests` e `cryptography`).
Cria uma sessão sintética própria, aprova somente o ingresso desse ensaio e
encerra essa sessão ao terminar. Testa heartbeat, blacklist verificada pelo Rust,
saída sem rede, reinício apenas do adaptador com rede simulada indisponível,
reenvio, evidência com SHA-256, saída confirmada e limpeza da fila sintética.
Não coleta a tela ou o inventário reais, não derruba a rede do computador e não
altera o cliente instalado. Usa o arquivo de coordenação instalado em modo de
leitura; isso não substitui o teste da atualização elevada.

O resultado do protocolo não aprova reboot/logoff real, UI, conta independente
do laboratório, atualização por release assinada ou desinstalação. Registre cada
uma dessas evidências na [SPEC-015](../../docs/specs/015-protecao-horario-limite-e-instalador.md).

Para CA-09 com o MSI instalado, prepare a área de trabalho com dados de teste e
use uma sessão própria: faça login pelo cliente, aceite o aviso, ingresse, aprove
e inicie pelo professor. Registre antes do reboot os IDs de participação/conexão,
horário do boot e heartbeat, sequência e pendências, sem exportar os conteúdos.
Reinicie manualmente durante a prova e, ao voltar, faça apenas o login se pedido,
sem informar o código novamente. Confira novo boot/processo, os mesmos IDs,
heartbeat e eventos novos e ausência de alertas falsos de lacuna/cadeia em todas
as páginas da API. Ao encerrar a sessão, confira parada da coleta e limpeza dos
confirmados; eventos recusados permanecem conforme RNF-27/P-03. Registre à parte
o prazo da detecção de ausência e qualquer limitação de conta/política do laboratório.
