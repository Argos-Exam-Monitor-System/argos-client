# argos-client

Cliente ARGOS: o programa que roda na máquina do aluno durante a prova, no Windows 10 e 11. Ele
faz o login pelo Keycloak (SUAP), entra na sessão com o código, observa os programas, janelas e
sinais da blacklist, classifica cada achado como **registro** ou **alerta** e envia os eventos à
API e os prints ao Serviço de Evidências.

A fonte de verdade do projeto (escopo, requisitos, registro de decisões, contratos comuns,
arquitetura, modelo de dados e testes) está em [argos-infra/docs/project](https://github.com/Argos-Exam-Monitor-System/argos-infra/tree/develop/docs/project) e vale
sobre qualquer documento deste repositório, issue ou cópia no Drive (`0312-Q15`). Antes de
implementar, leia o [registro de decisões](https://github.com/Argos-Exam-Monitor-System/argos-infra/tree/develop/docs/project/decisoes.md), os
[contratos comuns](https://github.com/Argos-Exam-Monitor-System/argos-infra/tree/develop/docs/project/contratos/README.md) e o
[glossário](https://github.com/Argos-Exam-Monitor-System/argos-infra/tree/develop/docs/project/glossario.md).

> Estado atual: bandeja/login (T10), HMAC (T16) e núcleo T24 de ingresso, heartbeat,
> blacklist, fila e reenvio em revisão incremental, com resultados resumidos na
> [SPEC-012](docs/specs/012-fila-local-blacklist-e-reenvio.md) e critérios obrigatórios ainda bloqueados. Modos completos de coleta contínua, prints (T25)
> e serviço/instalação/proteção (T32) continuam nas suas tarefas.
> A T16 implementa a forma canônica e o HMAC dos eventos em `argos-common`; resultados e
> limites estão na [SPEC-008](docs/specs/008-vetor-hmac.md).

## Como o cliente é instalado e em que contas ele roda

Arquitetura decidida em `PT-PD-06` e `0312-MSI`:

- O **administrador** instala um **MSI por máquina** (WiX `perMachine`). O programa fica em
  `Program Files` e os dados em `C:\ProgramData\Argos`, com permissão só para a conta do serviço
  e os administradores.
- O **serviço ARGOS** roda na conta virtual `NT SERVICE\ArgosAgent`, **sem privilégios de
  administrador** e separada da conta do aluno. Ele guarda a chave HMAC só em memória, mantém a
  fila local e faz o envio à API. O serviço inicia com o Windows.
- O **agente de tela** (print, janelas e navegador) e a **bandeja** (login, aviso e código) rodam
  na **conta do aluno**, com DACL no processo; o encerramento deles gera alerta pelo serviço. A
  bandeja entrega o token ao serviço por um named pipe local.
- O **aluno usa o cliente sem ser administrador**: a bandeja abre no login dele, e a instalação
  já foi feita pelo administrador.

Quantos executáveis o MSI instala, e se um mesmo binário atende serviço, agente e bandeja por
modos de execução, é decisão da T10 e da T32.

## Estrutura

Um workspace Cargo com seis crates em `crates/`:

| Crate | Tipo | O que faz |
|---|---|---|
| `argos-common` | biblioteca | Classificação e HMAC encadeado dos eventos (T16); SHA-256 de prints previsto na T25 |
| `argos-rules` | biblioteca | Classificador: achado vira registro ou alerta. **Não usa nada do Windows** |
| `argos-collectors` | biblioteca | Modos de coleta (Processos, Janelas, Navegador...), cada um atrás de uma trait |
| `argos-client` | executável | O programa do aluno: junta tudo, faz login, mostra o ícone e envia |
| `argos-provoker` | executável | Ferramenta de teste: simula as colas numa máquina de teste |
| `argos-mock` | executável | Servidor de mentira que finge ser a API, para testar sem o backend |

```
argos-common ◄── argos-rules ◄── argos-client ──► argos-collectors
```

As bibliotecas vão embutidas no executável do cliente. O `argos-provoker` e o `argos-mock` são só
para testes e não entram no MSI.

**Isolamento do Windows (RNF-12):** o código de coleta que chama o Windows fica no
`argos-collectors`. No `argos-client`, só o ícone da bandeja (`tray/win.rs`) e o controle de uma
instância por vez (`single_instance.rs`) chamam o Windows, em módulos à parte. As regras de
sessão, páginas e login ficam fora deles e são testadas sem o Windows. Todo esse código é marcado
com `#[cfg(windows)]`, e as dependências do Windows ficam em `[target.'cfg(windows)'.dependencies]`.
Assim o `argos-rules` compila e é testado em qualquer sistema. Para conferir: `cargo tree -p
argos-rules` não pode mostrar nada do Windows.

## Pré-requisitos

- **Rust 1.95 ou mais novo**, instalado pelo [rustup](https://rustup.rs). Confira com
  `cargo --version`.
- **Windows**: o rustup instala por padrão a toolchain `x86_64-pc-windows-msvc`, que precisa do
  *Build Tools for Visual Studio* (carga "Desenvolvimento para desktop com C++"). Sem ele, dá para
  usar a toolchain `x86_64-pc-windows-gnullvm` com o [llvm-mingw](https://github.com/mstorsjo/llvm-mingw)
  no `PATH`.

## Compilar, rodar e testar

```powershell
cargo build --workspace              # compila tudo (saída em target/debug)
cargo test --workspace               # roda todos os testes
cargo test -p argos-rules            # testa só um crate (este roda também no Linux)

cargo run -p argos-client            # roda o cliente
cargo run -p argos-mock              # sobe a API de mentira em http://127.0.0.1:8090
cargo run -p argos-provoker -- <cenário>   # roda um cenário de teste (sem argumento, lista os cenários)

cargo build -p argos-client --release      # versão otimizada, a que entra no MSI
```

O `-p` escolhe o crate; o `--` separa os argumentos do Cargo dos argumentos do programa.

## Compatibilidade HMAC (T16)

`argos-common` exporta `EventHmacInput`, `EventSigner`, `canonical_message` e `GENESIS_HMAC`.
O assinador recebe a chave base64 em memória e o HMAC anterior explicitamente. Os doze campos,
as datas UTC sem fração, os UUIDs, a classificação e o JSON canônico seguem o
[contrato comum](https://github.com/Argos-Exam-Monitor-System/argos-infra/blob/develop/docs/project/contratos/eventos-e-integridade.md).
Os números de `data` seguem IEEE 754, inclusive em objetos aninhados, como na API Java.
O núcleo T24 do cliente coordena sequência, elo anterior e troca de chave; o assinador isolado
não mantém esse estado.

```powershell
cargo test -p argos-common --locked
python tests/t16/run_real_api.py
```

O segundo comando exige Docker Compose/BuildKit, Python 3 com `cryptography` e os checkouts
atualizados de infra, backend, dashboard e evidências no diretório pai deste repositório.
Use `--infra-root <diretório>` para indicar outra raiz. O ensaio usa a base Compose e o overlay
de testes da implementação local da T22, ainda em revisão; não basta o esqueleto remoto de
`argos-evidence`. Ele executa os testes Java e Rust, sobe os serviços em um projeto isolado,
faz login PKCE, obtém a chave por heartbeat e envia eventos assinados pelo Rust à API real.
Como a rota de consulta de eventos ainda é uma resposta de exemplo, o verificador observa os
eventos e o resultado da validação Java por uma conexão somente leitura com o PostgreSQL isolado.
Inclui uma adulteração sintética após a assinatura. Ao terminar, para somente esse projeto e
preserva seus volumes; resultados ficam em `target/argos-t16-*/results.jsonl`.

O vetor em [docs/vetor-hmac.json](docs/vetor-hmac.json) é uma cópia exata do contrato da infra;
a chave pública e sintética desse fixture serve somente aos testes. Credenciais obtidas no
ensaio real ficam em memória. O exemplo `sign_event` é um adaptador de teste por stdin;
não integra a distribuição do cliente. O ensaio não realiza coleta nem captura de tela.
Esse ensaio histórico da T16 não substitui os testes da T24 abaixo. O serviço de relatórios
continua sem aplicação executável; esses limites constam nos resultados da SPEC-008.

## Rodar o cliente com o Keycloak local

O login usa o Keycloak do [argos-infra](https://github.com/Argos-Exam-Monitor-System/argos-infra)
(realm `argos-dev`, cliente público `argos-client` com PKCE). Para ingresso e heartbeat,
a API e suas dependências também precisam estar disponíveis; o Compose base da infra não
provisiona automaticamente todos os componentes. Consulte os READMEs da infra e do backend.
Até a T32 instalar o serviço e as permissões de produção, o núcleo roda no mesmo processo
com diretório de desenvolvimento indicado explicitamente:

```powershell
$env:ARGOS_API_BASE_URL = 'http://localhost:8080/api/v1'
$env:ARGOS_STATE_DIR = Join-Path $env:TEMP 'argos-desenvolvimento'
cargo run -p argos-client
```

- O cliente não abre o navegador sozinho: aparece o **ícone do olho na área de notificação**,
  perto do relógio. Clique nele (ou em "Entrar em uma sessão") para abrir o login.
- Entre com um usuário de teste do realm (`participante-1`, `-2` ou `-3`; a senha é a do README
  do argos-infra), aceite o aviso e digite um código de 6 letras ou números, por exemplo
  `K7M2QX`. O pedido só avança para espera após o `201` da API e a gravação dos ids. O inventário
  é pontual e depende do aceite; falha na leitura de um campo obrigatório impede enviar dados
  incompletos. Código recusado pela API volta ao formulário.
- O heartbeat só habilita o período de monitoramento quando a sessão estiver em andamento,
  a participação/conexão autorizadas e as credenciais disponíveis. Aprovação antes do início
  e pedido de troca de computador ainda pendente mantêm o cliente em espera. O prazo recebido
  limita os produtores mesmo sem rede.
- Só um cliente roda por vez em cada usuário do Windows: um segundo `cargo run` avisa e encerra.
  Para trocar de versão, feche o anterior pelo Gerenciador de Tarefas (`argos-client.exe`).
- Outro endereço do Keycloak: defina `ARGOS_KEYCLOAK_ISSUER` (padrão
  `http://localhost:8081/realms/argos-dev`). Fora de `localhost`, o endereço tem de ser `https`.

As páginas são servidas pelo próprio cliente em `http://127.0.0.1:{porta}`, numa porta livre, e
só abrem pelo ícone: cada clique cria um link de uso único que dá ao navegador o cookie das
páginas. Uma URL copiada da barra de endereço abre a página "Abra pelo ícone do ARGOS".

O login fica guardado só na memória do cliente; fechar o cliente pede um novo login. O navegador
pode entrar sem pedir a senha se a sessão do Keycloak ainda estiver aberta nele.

## Fila e ensaio integrado da T24

O núcleo em `argos-client/src/agent/` usa uma fila SQLite com contador transacional separado
dos registros pendentes. Confirmações retiram eventos da transmissão, preservando seus dados
até a limpeza após o fim (T32). O lock impede dois escritores do mesmo diretório. Reinício
online retoma os ids, pede novo login quando necessário e abre outro período de chave HMAC;
reinício offline ainda não habilita coleta sem tempo/autorização recuperáveis com segurança.

Tokens e chaves ficam em memória. Uma resposta HTTP `401` pede novo login e mantém o período
anteriormente autorizado até seu prazo. Eventos usam UUID, sequência e HMAC imutáveis nas
retentativas. O remetente envia até 50 por vez, sem concorrência entre lotes, respeitando
`429`/`503` e `Retry-After`. O cliente não recebe credenciais de banco, broker ou MinIO.

O snapshot Windows lê processos, monitores, interfaces, proxy e manifests de extensões dos
perfis padrão Chrome/Edge e VS Code/Insiders do aluno. Não lê histórico, cookies ou cofres de
senhas. Remove credenciais e parâmetros das URLs de proxy antes de enviar o inventário.
A leitura é feita por chamadas do próprio Windows em `argos-collectors` (`win_snapshot.rs`),
sem abrir outro processo; a resolução dos monitores é a do modo de vídeo, em pixels reais.
Diretórios personalizados de instalação/perfil de extensões ainda precisam de validação;
não confundir esse inventário com os modos contínuos da T11/T18/T31.

```powershell
cargo test --workspace --locked
cargo run -p argos-mock -- --approved --429   # fixtures públicas; alternativas: --503, --ambiguous
python tests/t24/run_real_api.py
python -m unittest discover -s tests/t24 -p 'test_*.py' -v
```

O ensaio integrado exige Windows, Docker e Python 3.12+ com `requests` e `cryptography`.
Usa o mesmo núcleo Rust da bandeja num adaptador nativo de teste, com credenciais por stdin,
PKCE real, serviços Compose isolados e inventário/observações sintéticos. Valida ES256/HMAC,
confirmação e consulta real de eventos, retentativas, reinício de processo, troca de computador,
IAM/broker fora, ausência de publisher confirm e prazo offline. As falhas HTTP controladas
são identificadas como injeções no transporte, sem modificar a API. Não executa reboot nem
envia inventário pessoal da máquina de trabalho. Ao terminar, para somente o projeto do ensaio,
preservando os volumes. Resultados ficam em `target/argos-t24-*/results.jsonl`.

O cenário CT-030 mantém o transporte indisponível por pelo menos 60 segundos e confere
pela API os eventos centrais de desconexão/retorno, seus horários e a participação ainda
aprovada. O CT-089 procura a chave sintética e o bearer enquanto a sessão está ativa,
incluindo SQLite/WAL, o diretório próprio de `TEMP`/`TMP`, saída do processo, HKCU e
as chaves Argos em HKLM. A busca só registra totais; não exporta valores nem caminhos
do Registro. Caminhos sem leitura tornam o alcance incompleto, sem gerar falso PASS.
Os testes do auditor usam marcadores públicos em arquivos e uma chave temporária própria
do Registro, removida ao terminar. Nenhum segredo real é usado como canário.

`protocol_probe` e `argos-mock` são somente ferramentas de teste. O diretório de desenvolvimento
e `InProcessLink` não oferecem as proteções da conta virtual/pipe/MSI da T32; não distribuir
essa configuração como instalação de produção. A [SPEC-012](docs/specs/012-fila-local-blacklist-e-reenvio.md)
registra o escopo aprovado, os casos e as dependências que impedem concluir toda a issue.

## Antes de abrir um PR

```powershell
cargo fmt --all                                        # formata o código
cargo clippy --workspace --all-targets -- -D warnings  # análise estática; aviso vira erro
cargo test --workspace                                 # testes
```

O CI ([`.github/workflows/ci.yml`](.github/workflows/ci.yml)) roda esses mesmos três comandos no
`windows-latest` em todo PR para `develop` ou `main`, e mede a cobertura dos testes. Se algum
falhar, o PR não pode ser integrado. O relatório de cobertura fica no artefato `cobertura` da
execução (aba *Actions*); o resumo aparece na própria página da execução.

Para ver a cobertura na sua máquina (instale uma vez com `cargo install cargo-llvm-cov` e
`rustup component add llvm-tools`):

```powershell
cargo llvm-cov --workspace --open    # roda os testes e abre o relatório HTML no navegador
```

Regras que o projeto segue:

- `unwrap()` e `expect()` só nos testes: o cliente não pode cair no meio da prova. Use `?` e
  trate o erro.
- Dependências novas entram primeiro no catálogo do `Cargo.toml` da raiz
  (`[workspace.dependencies]`) e o crate pede com `nome.workspace = true`. As que estão comentadas
  no catálogo já foram combinadas no planejamento; descomente quando a tarefa precisar.
- Commit do `Cargo.lock` junto com qualquer mudança de dependência.

## Branches

Git Flow: o trabalho sai de `develop` em `feature/<tarefa>` e volta por PR revisado por outra
pessoa. O `main` só recebe PR vindo do `develop`. Push direto em `main` e `develop` é bloqueado.
