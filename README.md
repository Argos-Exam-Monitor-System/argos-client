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
  na **conta do aluno**. Quem impede o aluno de encerrar o cliente é o ambiente dos laboratórios
  (SPEC-015, D-02); a queda deles gera alerta pelo serviço. A bandeja entrega o token ao serviço
  por um named pipe local.
- O **aluno usa o cliente sem ser administrador**: a bandeja abre no login dele, e a instalação
  já foi feita pelo administrador.

Quantos executáveis o MSI instala, e se um mesmo binário atende serviço, agente e bandeja por
modos de execução, é decisão da T10 e da T32.

## Estrutura

Um workspace Cargo com seis crates em `crates/`:

| Crate | Tipo | O que faz |
|---|---|---|
| `argos-common` | biblioteca | Classificação e HMAC encadeado dos eventos (T16); SHA-256 de prints previsto na T25 |
| `argos-rules` | biblioteca | Classificador: achado vira registro ou alerta. Regras dos modos de coleta: o que mudou entre duas leituras, quais processos formam um programa, como o texto da barra vira endereço e quando o alerta pede captura (T11, T18 e T31). **Não usa nada do Windows** |
| `argos-collectors` | biblioteca | Leituras do Windows atrás de traits: inventário inicial, processos, janela em foco e janelas ocultas da captura (T11); endereço do Chrome e do Edge, depurador, relógio, sessão, extensões, monitores e unidades (T18 e T31) |
| `argos-client` | executável | O programa do aluno: junta tudo, faz login, mostra o ícone e envia |
| `argos-provoker` | executável | Ferramenta de teste: simula as colas numa máquina de teste, um cenário por vez |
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
- Os prints vão para o Serviço de Evidências na mesma origem da API, em `/evidence/`. Só no
  desenvolvimento, com o serviço em outra porta, defina `ARGOS_EVIDENCE_BASE_URL` (por exemplo
  `http://localhost:8082/evidence/`). Vale a mesma regra: `https`, ou `http` só em `localhost`.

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

O snapshot Windows lê processos, monitores, interfaces, proxy, as extensões habilitadas nos
perfis padrão do Chrome/Edge (pela lista de extensões do arquivo de preferências do perfil) e
os manifests das extensões do VS Code/Insiders do aluno. Não lê histórico, cookies ou cofres de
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

## Modos Processos e Janelas (T11)

Com o monitoramento autorizado, uma thread do cliente (`argos-client/src/monitor.rs`) lê a
máquina a cada 1 segundo e a cada troca da janela em foco, que o Windows avisa. Fora do
monitoramento autorizado nada é lido. O que cada leitura vira:

| Achado | Evento | Classificação |
|---|---|---|
| Programa abriu ou fechou | `process_started`, `process_ended` com `pid`, `parent_pid`, `name`, `path`, `original_name` e `command_line` | Alerta se bate com um item da blacklist; senão registro |
| Programa da blacklist já aberto na partida ou na troca de versão da blacklist | `process_started` com `already_running` | Alerta |
| Janela de um item da blacklist em foco, no máximo a cada 2 minutos por item | `process_started` com `still_active`, que pede a captura | Alerta |
| Janela em foco mudou, ou mudou de título | `window_focus_changed` com `window_title`, `pid` e `process_name` | Sempre registro |
| Janela visível fora da captura de tela | `window_hidden_from_capture` com processo, título, posição e `affinity` | Sempre alerta |

Um programa com vários processos gera um evento de abertura e um de encerramento, com
`process_count`. Campo que o Windows não entrega fica ausente: processo de outra sessão ou
elevado só informa o nome. A assinatura digital do executável não é lida: o campo `signer`
do contrato fica ausente e a regra `signers` da blacklist não casa com os eventos do cliente
(SPEC-007, D-06). Sem nenhuma blacklist válida, valem as regras embutidas de acesso
remoto, máquina virtual e navegador não suportado, com `blacklist_version = 0`.

A captura de tela ainda não existe (T25): o evento que a pede segue sem evidência. Linha de
comando e título de janela vão só para a fila e para a API, nunca para log ou saída do cliente.

Cenários do provocador, cada um com a duração em segundos como último argumento (10 por padrão):

```powershell
cargo run -p argos-provoker -- programa synthetic-ai.exe 10 3   # cópia de si mesmo com esse nome e 3 filhos
cargo run -p argos-provoker -- renomeado                        # ping.exe do Windows com outro nome de arquivo
cargo run -p argos-provoker -- cli-ia                           # processo sem janela com o trecho de uma regra do catálogo
cargo run -p argos-provoker -- cli-ia sintetico                 # o mesmo, com o trecho da blacklist do argos-mock
cargo run -p argos-provoker -- janela-oculta                    # janela fora da captura; "janela-oculta monitor" para o outro modo
cargo run -p argos-provoker -- titulo                           # janela em foco alternando dois títulos
```

Os cenários só criam processos e janelas próprios, em pasta temporária, e apagam o que criaram.

O ensaio junta o mesmo `Agent` e o mesmo `Monitor` da bandeja, os coletores reais, o
`argos-mock` e o provocador, com a blacklist sintética e depois sem blacklist válida:

```powershell
cargo build --release -p argos-provoker
cargo run --release -p argos-client --example modes_probe -- target\release\argos-provoker.exe
```

Ele abre por alguns segundos as janelas do provocador, um console e a Calculadora, e fecha o
que abriu. A saída mostra tipo, classificação, item e nomes de campos de cada evento; valores
só de processos e janelas do provocador. `modes_probe` é ferramenta de teste e não entra no
MSI. A [SPEC-007](docs/specs/007-modos-processos-e-janelas.md) registra as decisões, os
resultados do ensaio, o custo medido e os limites.

## Modos Navegador, Integridade, Extensões e Dispositivos (T18 e T31, em parte)

Entram na mesma varredura de 1 segundo da T11, com as mesmas regras: só com o monitoramento
autorizado, e o que cada leitura vira é decidido em `argos-rules`, sem nada do Windows.

| Achado | Evento | Classificação |
|---|---|---|
| Endereço da aba ativa de uma janela do Chrome ou do Edge mudou | `browser_url_changed` com `browser`, `url` e `pid`; `focused` quando a janela estava em foco | Alerta se o domínio é de um item da blacklist (ou subdomínio dele) ou se o endereço contém um termo da regra `urls`; senão registro |
| Página da blacklist já aberta na partida ou na troca de versão da blacklist | `browser_url_changed` com `already_open` | Alerta |
| Janela da página da blacklist em foco, no máximo a cada 2 minutos por item | `browser_url_changed` com `still_active`, que pede a captura | Alerta |
| Depurador anexado ao cliente | `debugger_attached` | Sempre alerta |
| Relógio do computador alterado em mais de 5 segundos, ou fuso trocado | `clock_changed` com `kind` (`clock` ou `timezone`) e o deslocamento ou os dois fusos | Sempre alerta |
| Sessão do Windows bloqueada | `windows_session_locked` | Sempre alerta, sem pedido de captura |
| Extensão habilitada no Chrome ou no Edge, ou instalada no VS Code, durante a sessão | `browser_extension_detected` e `vscode_extension_detected` com `extension_id`, `name` e `version` | Alerta se o id está na blacklist; senão registro |
| Monitor a mais | `monitor_connected` com `monitors` e `previous` | Sempre alerta |
| Pendrive, cartão ou disco externo | `removable_storage_connected` com `drive`, `kind` e `bus` | Sempre registro |

O endereço é o texto da barra de endereço de cada janela do Chrome e do Edge, inclusive a que
está atrás de outra, minimizada ou anônima. Ele é lido pela UI Automation, a interface dos
leitores de tela, em uma thread própria: a varredura espera a resposta por até 300 ms e segue
sem os dados do navegador quando ele não responde. O conteúdo da página não é percorrido. Texto
que a pessoa digita na barra e não vira página não gera evento. O navegador esconde `https://`
(e o Chrome, também `www.`): o cliente repõe só o protocolo, tira usuário, senha e o trecho
depois de `#`, e corta em 2.048 caracteres. Termo da regra `urls` deve ser escrito sem
`https://` e sem `www.`.

As extensões do navegador são as habilitadas, lidas da lista de extensões do arquivo de
preferências de cada perfil padrão; as do VS Code, as instaladas. A conferência é feita a cada
5 segundos e relê só o arquivo que mudou. Da unidade de armazenamento só se lê a letra, o tipo
e por onde está ligada.

Ficam fora desta entrega o painel lateral de IA do navegador, a troca de usuário do Windows, a
troca de rede, o proxy e a detecção de cliente dentro de máquina virtual. Endereço e nome de
extensão vão só para a fila e para a API, nunca para log ou saída do cliente.

Cenários do provocador:

```powershell
cargo run -p argos-provoker -- navegador chrome exemplo.invalid/pagina 10         # Chrome com perfil temporário nesse endereço
cargo run -p argos-provoker -- navegador edge exemplo.invalid/pagina atras 10     # o endereço aparece na janela que está atrás de outra
cargo run -p argos-provoker -- navegador chrome exemplo.invalid/pagina anonima    # janela anônima; InPrivate no Edge
cargo run -p argos-provoker -- depurador 1234 5                                   # anexa-se ao processo 1234 e solta, sem encerrá-lo
cargo run -p argos-provoker -- fuso 10                                            # troca o fuso do Windows e devolve o anterior
cargo run -p argos-provoker -- bloqueio                                           # bloqueia a sessão, como Win + L
```

`navegador` abre o navegador instalado com um perfil temporário, fecha só o que abriu e apaga
o perfil; nome terminado em `.invalid` não sai para a rede. `fuso` e `bloqueio` mexem na
máquina de quem roda: o primeiro mostra o comando para devolver o fuso à mão caso seja
interrompido. Extensão, monitor, pendrive e relógio não têm cenário e são testes manuais.

O ensaio dos modos novos usa o mesmo `Agent` e o mesmo `Monitor` da bandeja, os coletores
reais, o `argos-mock` e o provocador:

```powershell
cargo build -p argos-provoker
cargo run -p argos-client --example environment_probe -- target\debug\argos-provoker.exe
```

Ele leva cerca de 6 minutos e abre e fecha janelas do Chrome e do Edge com perfil temporário
em endereços `.invalid`; enquanto roda, não use essas janelas. A saída mostra o endereço só
quando é do próprio ensaio; o que vier das outras janelas, extensões e unidades da máquina
aparece como contagem. `environment_probe` é ferramenta de teste e não entra no MSI. A
[SPEC-009](docs/specs/009-navegador-integridade-e-ambiente.md) registra as decisões, os
resultados do ensaio, os tempos medidos e os limites.

Para acompanhar ao vivo o que o cliente detecta enquanto a máquina é usada:

```powershell
cargo run -p argos-client --example live_monitor                              # só os alertas, com os itens sintéticos do argos-mock
cargo run -p argos-client --example live_monitor -- itens.json --registros    # itens da blacklist de um arquivo; mostra também os registros
```

O `live_monitor` usa o mesmo `Agent`, o mesmo `Monitor` e os coletores reais, com o
`argos-mock` no lugar da API, e mostra no terminal cada evento até o Ctrl+C. O arquivo de
itens segue o formato que a API entrega ao cliente. Ao contrário do ensaio, a saída traz
endereço, título de janela e linha de comando: serve para depurar na máquina de quem roda, não
para colar em issue ou PR. A fila fica numa pasta temporária, apagada ao sair pelo Ctrl+C.
Também é ferramenta de teste e não entra no MSI.

## Prints e envio ao Serviço de Evidências (T25)

Quando um alerta pede print e o monitoramento está autorizado, o cliente captura todos os
monitores de uma vez, numa única imagem. Uma varredura com vários alertas faz uma só captura,
e cada evento recebe o seu `evidence_id`. A imagem tem até 1920 px de largura, sem aumentar a
original. O JPEG começa com qualidade 80% e desce até 40% para caber em 2.000.000 bytes; se
não couber, o alerta segue sem print. A captura usa só a crate `windows` (GDI e WIC), sem
dependência nova.

O evento e o print entram juntos na fila SQLite, na mesma transação. O print só sai depois de
a API aceitar o evento (`202`). Ele vai para `POST /evidence/{evidence_id}` com o token da
prova, que chega em cada heartbeat e fica só na memória. O cliente não tem credencial nem
endereço do MinIO ou do RabbitMQ.

| Resposta do serviço | O que o cliente faz |
| --- | --- |
| `201` ou `200` (reenvio do mesmo print) | Apaga a imagem da fila |
| `401` | Espera o próximo heartbeat trazer outro token |
| `429`, `503`, `5xx` ou sem rede | Tenta de novo com espera crescente, respeitando `Retry-After` |
| `400`, `403`, `409`, `413`, `415`, `422` | Recusa definitiva: apaga a imagem e registra um alerta de integridade com `reason` `evidence_refused` |

Depois do horário-limite, os prints de eventos anteriores ao fim ainda podem sair por 10 minutos.
Passado isso, o cliente apaga a imagem e a API mostra o print como não recebido. A fila de
prints guarda até 500 MB; acima disso, os mais antigos que esperam envio saem para dar lugar.

O print é a tela inteira de quem faz a prova: vai só para a fila local e para o serviço, nunca
para log ou saída do cliente. O log traz só contagens e códigos de resposta.

Para ver a captura na sua máquina, sem gravar nem enviar a imagem:

```powershell
cargo run -p argos-client --example capture_probe -- 5   # 5 capturas; mostra largura, altura, KB e tempo
```

No `live_monitor`, o alerta com print aparece com `[com print]`. A linha "print recebido pelo
serviço" mostra o tamanho que chegou ao `argos-mock`. Ao sair, o resumo mostra quantas capturas
houve e a mais demorada.

O ensaio contra a pilha real usa o mesmo arranjo da T24 e os mesmos requisitos. Os prints são
sintéticos: o adaptador `protocol_probe` desenha a imagem e a passa pelo mesmo codificador da
captura real.

```powershell
python tests/t25/run_real_evidence.py
```

Ele leva cerca de 20 minutos, dos quais 10 são a espera real do vencimento depois do fim da
prova. Confere:

- o hash e a chave `sessoes/{sessão}/{participação}/{id}.jpg` do print baixado pela API;
- o estado `received`;
- o serviço parado e religado;
- a resposta perdida e o `429`;
- o reinício do cliente;
- a imagem alterada na fila, recusada com `422`;
- o envio depois do fim (`received_late`) e o vencimento (`not_received`);
- a auditoria de credenciais.

`T25_STACK_ROOT` aponta para outra pasta com a infra e os repositórios irmãos, e `T25_OUTPUT`
muda onde ficam a fila sintética e o `results.jsonl`. Ao terminar, o ensaio para só o projeto
dele e preserva os volumes.

Limites conhecidos:

- Um reinício do cliente depois do fim perde os prints não enviados, porque o token da prova
  só existe em memória.
- A captura e o envio rodam no processo da bandeja até a T32.
- Dois monitores Full HD lado a lado viram uma imagem de 1920×540.

A [SPEC-013](docs/specs/013-prints-e-envio-de-evidencias.md) registra as decisões, os resultados
e os demais limites.

## Saída da sessão, limpeza local e reinício sem rede (T32, entrega 1)

**Sair da sessão (`PT-PD-05`).** Com a prova em andamento, o menu da bandeja ganha "Sair da
sessão". Ele abre uma página local de confirmação. Confirmada a saída, o cliente:

1. envia os eventos pendentes, até não sobrar nenhum;
2. chama `POST /participations/{id}/leave`;
3. com `200`, ou `409` de participação já encerrada, para a coleta e mostra "Participação
   encerrada".

Sem rede ou com outra falha, a página avisa que o monitoramento continua, e nada muda. Os prints
pendentes seguem saindo depois da saída, dentro do prazo do token da prova.

**Limpeza local (RNF-27).** Numa conexão encerrada, sem evento nem print esperando envio, o
cliente apaga os eventos confirmados e as linhas dos prints já resolvidos. A fila usa
`secure_delete`, e o WAL é esvaziado logo depois. Ficam o registro da conexão, para o cliente
continuar mostrando "encerrada", e os eventos que a API recusou em definitivo.

**Reinício sem rede (`PT-PD-06` rede, RF-22).** A cada heartbeat aceito, o cliente grava o
horário da API e se a coleta estava autorizada. Ao abrir sem login e sem conseguir falar com a
API, ele retoma a coleta da prova em andamento do mesmo usuário do Windows, se:

- a conexão não terminou e a coleta estava autorizada no último heartbeat;
- o relógio do computador não está atrás do último horário da API, com 5 s de tolerância;
- o relógio do computador está antes do horário-limite gravado.

Na retomada, os eventos saem sem HMAC, com a sequência contínua, e a coleta para no horário-limite
gravado. Quando a rede volta, o aluno entra de novo; o heartbeat entrega uma chave nova a partir
da próxima sequência, e a API registra `client_restarted_offline`. A premissa é que o aluno sem
administrador não muda o relógio do Windows.

O ensaio contra a pilha real usa o mesmo arranjo e os mesmos requisitos da T25. A rede cai num
proxy local entre o cliente e a pilha, sem mexer na máquina:

```powershell
python tests/t32/run_real_exit.py
```

Ele confere a saída com os pendentes enviados antes, o print depois da saída, a limpeza, a saída
sem rede, o reinício sem rede com `client_restarted_offline` e o CT-100 nas duas direções. Cada
print, o enviado depois da saída e o capturado sem rede, é conferido na API (`received`, com o
SHA-256 declarado), no JPEG baixado pela API, que o lê no MinIO, e na chave do objeto.
`T32_STACK_ROOT` e `T32_OUTPUT` funcionam como na T25. A
[SPEC-015](docs/specs/015-protecao-horario-limite-e-instalador.md) registra as decisões e os
resultados.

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
