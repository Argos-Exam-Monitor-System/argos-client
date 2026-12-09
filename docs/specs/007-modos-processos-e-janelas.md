# SPEC-007 — T11 · Modos Processos e Janelas

## Metadados

| Campo | Valor |
| --- | --- |
| Identificador | SPEC-007 |
| Repositório / issue | argos-client / [#7](https://github.com/Argos-Exam-Monitor-System/argos-client/issues/7) |
| Tarefa | T11 · Modos Processos e Janelas |
| Tipo / status | feat / EM REVISÃO |
| Versão / data | 0.6 / 08/12/2026 |
| Responsável / planejamento | Murilo (@murlokfs); Sprint 5 · 02/12; 5 SP; dificuldade média, conforme issue |
| Dependências formais | cliente#4/T01 fechada; cliente#12/T24 integrada em `develop` (fila, classificação e autorização) |
| Branch de implementação / destino | feat/modos-processos-janelas / develop |
| Bases conferidas | cliente b96d0c8; infra 409128d; backend 052572a |
| Aprovação | Aprovada pelo Murilo em 08/12/2026, com a ordem "implemente primeiro no cliente". As propostas P-01 a P-12 e a D-04 foram decididas por ele na mesma data; a P-05 decorre de `PT-PD-13` e `PT-PD-12`. O registro de D-04, P-12 e D-06 em `argos-infra/docs/project` fica para depois da implementação, por PR próprio. A P-13 e os itens D-06 a D-08 nasceram na implementação e foram respondidos por ele em 08/12/2026: P-13 confirmada; leitura da assinatura digital retirada (D-06); D-07 adiada; D-08 fica como observação para o catálogo |

## 1. Contexto

A T24 entregou o caminho de um achado até a API: `Agent::record` recebe uma observação, classifica pela blacklist verificada da sessão, numera, assina e põe na fila. Falta quem produza as observações. Hoje o cliente só tem a listagem básica de processos (pid, nome e pai) usada pela demonstração `--demo-processos` e pelo inventário inicial; não há detecção contínua, metadados do executável nem leitura de janelas.

O provocador (`argos-provoker`) existe sem nenhum cenário.

## 2. Objetivo

Durante o monitoramento autorizado, o cliente observa processos e janelas, transforma cada achado em evento do catálogo e o entrega à fila com a classificação da blacklist da sessão. O provocador ganha um cenário para cada caso da issue.

## 3. Escopo

- **Modo Processos:** abertura e encerramento de processo, com nome, caminho, linha de comando e nome original (recurso de versão). A assinatura digital do executável não é lida nesta entrega (D-06).
- **Sinais gerais por processo:** acesso remoto e máquina virtual reconhecidos pelas regras dos itens 402 e 403 do catálogo, inclusive quando o cliente não tem blacklist válida (`PT-PD-13`).
- **Modo Janelas:** título da janela em foco como registro; janela oculta da captura como alerta, com processo e posição.
- **Regras (`argos-rules`):** diferença entre duas listas de processos, instância de programa, janela que pertence a um item, decisão de captura com intervalo de 2 minutos por item e evento novo a cada captura (`PT-PD-07`, RNF-26). Tudo sem chamadas do Windows.
- **Ligação com o agente:** os modos começam e param conforme a autorização que o agente já calcula.
- **Provocador:** cenários para programa da blacklist, programa renomeado, IA em terminal, encerramento, janela oculta e troca de título.

## 4. Fora do escopo

- Navegador, integridade e `virtual_machine_detected` (cliente rodando dentro de uma VM): T18.
- Extensões, dispositivos e rede: T31.
- Captura de tela, fila de prints e envio: T25. A T11 entrega só a decisão "este alerta pede captura".
- Serviço em conta separada, proteção do processo e instalador: T32.
- Bloquear ou encerrar programas: o ARGOS só registra (RN-16).
- Alterar o catálogo, as regras ou os contratos em `argos-infra/docs/project`.

## 5. Rastreabilidade

| Tipo | Identificador | Relação |
| --- | --- | --- |
| RF | RF-26, RF-29, RF-35, RF-36 | Processos; janelas; classificação; alerta pede captura |
| RNF | RNF-12, RNF-26 | Isolamento do Windows; 2 minutos entre capturas da mesma ocorrência |
| RN | RN-13, RN-16, RN-19 | Alerta ou registro; não bloquear; sinais gerais |
| Decisões | `PT-PD-03`, `PT-PD-07`, `PT-PD-13`, `0312-C5`, `0312-C6`, `API-Q-10`, `015-P-03` | Título é registro; captura nova é evento novo; sinais embutidos; catálogo; `type`; campos de `data` |
| Contratos | [eventos e integridade](https://github.com/Argos-Exam-Monitor-System/argos-infra/blob/develop/docs/project/contratos/eventos-e-integridade.md), [blacklist](https://github.com/Argos-Exam-Monitor-System/argos-infra/blob/develop/docs/project/contratos/blacklist.md) | `type`, `data` e composição da blacklist |
| Casos | CT-036, CT-037, CT-038, CT-039, CT-044, CT-045, CT-053, CT-080, CT-081, EVD-019 (parte), TRN-13, TRN-16, NFR-12 | Lista da issue |

## 6. Regras de negócio

- Evento que bate com um item da blacklist da sessão é alerta; os demais são registro (RN-13). A classificação não depende do `type`, exceto nos sinais gerais, que são sempre alerta.
- `process_started` e `process_ended` são comparados com `process_names`, `original_names`, `signers` e `command_line_contains` (`015-P-03`). O cliente não envia `signer` nesta entrega (D-06); por isso a regra `signers` não casa com os eventos dele. O encerramento de um programa da blacklist também é alerta, porque a API reaplica as mesmas regras nos dois `type`.
- O título da janela em foco é sempre registro, inclusive em navegador (`PT-PD-03`). A regra `window_titles` do catálogo não é usada para classificar.
- Acesso remoto chega como `process_started` com o item da blacklist; não existe `type` próprio.
- Todo alerta aciona uma captura (RN-13, RF-36), com 2 minutos entre capturas da mesma ocorrência contínua de um item (RNF-26). Cada captura nova sai em um evento novo (`PT-PD-07`). O momento da captura e os alertas que ficam sem print seguem P-11 e D-04.
- O ARGOS não fecha nem bloqueia nada (RN-16).
- Só há coleta com monitoramento autorizado; ela para no fim da sessão, no horário-limite ou no fim da participação (RF-24, RNF-24).

## 7. Requisitos técnicos

### 7.1 Organização

| Crate | O que entra | Usa o Windows |
| --- | --- | --- |
| `argos-collectors` | Leitura de processos com metadados; aviso de troca de foco; leitura da janela em foco e das janelas ocultas da captura. Cada leitura atrás de uma trait | Sim, em módulos `#[cfg(windows)]` |
| `argos-rules` | Diferença entre listas de processos, instância de programa, janela do item, decisão de captura, regras embutidas dos sinais gerais | Não |
| `argos-client` | Laço que consulta os coletores enquanto o agente autoriza e chama `Agent::record` | Não diretamente |
| `argos-provoker` | Cenários da seção 7.6 | Sim |

Sem crates novas no workspace: `sysinfo` e `windows` já estavam nele. Entram features do `windows` para versão de arquivo e janelas; o `argos-provoker` passa a usar o `windows` para as janelas dos cenários; e o `argos-rules` usa `p256` e `base64` só nos testes, para assinar a blacklist sintética.

Os coletores expõem uma trait só, `Machine` (lista de processos, dados dos processos novos, janelas e janela em foco), implementada no Windows por `WindowsMachine`, e o `FocusWatcher`, que recebe o aviso de troca de foco. Coletores e regras não se conhecem: o `argos-client` leva os dados de um para o outro no módulo `monitor`.

O cliente tem uma única varredura, a cada 1 segundo (P-01), que lê processos, janelas ocultas e o título da janela em foco. A troca de foco chega por aviso do Windows, fora da varredura (P-06). Avisos que chegam juntos viram uma leitura só, e a varredura vencida passa na frente deles: uma sequência de trocas de foco não deixa os processos sem leitura.

### 7.2 Modo Processos

- A cada varredura o cliente lê a lista leve de processos (pid, pai, nome e instante de início) e compara com a anterior. Caminho, linha de comando e nome original são lidos só do processo novo.
- A identidade de um processo é o par pid e instante de início, para não confundir pid reaproveitado. O pai só vale quando começou antes do filho.
- `data` de `process_started` e `process_ended`: `pid`, `parent_pid`, `name`, `path`, `original_name` e `command_line`. Campo que o sistema não entrega fica ausente, nunca vazio ou inventado. O `signer` do contrato fica sempre ausente (D-06).
- Cada processo é classificado. Depois disso, programas com vários processos saem como uma instância, com um evento de abertura e um de encerramento, conforme P-12.
- `process_ended` leva os dados guardados na abertura, porque o processo já não pode ser consultado.
- `original_name` vem do recurso de versão do próprio executável (`OriginalFilename`), lido sem o arquivo de idioma. A leitura padrão do Windows troca o recurso pelo do arquivo de idioma e devolveria, por exemplo, `cmd.exe.mui`.
- `signer` não é enviado: a assinatura digital não é lida nesta entrega (D-06, que substitui a P-04). `command_line` segue P-03.
- Nome original e tipo do executável (console ou janela) são lidos uma vez por executável e guardados em memória pela chave caminho, tamanho e data de modificação. A leitura roda fora das tarefas assíncronas, um executável por vez. Na partida do monitoramento, com todos os processos abertos, ela levou de 52 a 140 ms (seção 12).
- Processos já abertos quando o monitoramento começa, ou quando a blacklist muda de versão, seguem P-02.
- Limite medido (seção 12): processo de outra sessão do Windows, como um serviço, ou processo elevado entrega ao cliente só o nome. O evento sai sem `path`, `command_line` e `original_name`, e esse processo só bate com a regra `process_names`.

### 7.3 Sinais gerais por processo

Com blacklist válida, os itens 402 (acesso remoto), 403 (máquina virtual) e 414 (navegador não suportado) já chegam nela com as regras, e nada mais é necessário. Sem nenhuma blacklist válida, o cliente usa uma cópia embutida dessas regras (P-05) e envia `blacklist_version = 0`.

### 7.4 Modo Janelas

- **Foco:** `window_focus_changed` com `window_title`, `pid` e `process_name`. A troca de janela chega por aviso do Windows; a mudança de título na mesma janela é lida na varredura (P-06).
- **Aplicativo empacotado:** a janela de um aplicativo da loja pertence ao `ApplicationFrameHost.exe`. O cliente informa o processo do aplicativo, que é o dono da janela filha `Windows.UI.Core.CoreWindow`.
- **Janela oculta:** `window_hidden_from_capture` com `pid`, `process_name`, `path`, `window_title`, `x`, `y`, `width`, `height` e `affinity`, conforme P-07. É sinal geral, sempre alerta.
- As leituras de janela rodam na conta do aluno, onde o agente de tela ficará depois da T32 (`PT-PD-06`).

### 7.5 Captura e repetição

`argos-rules` guarda, por item da blacklist, o instante da última captura pedida. A decisão é refeita a cada troca de foco e a cada varredura:

- **Abertura:** o alerta é gravado na hora, sem print e sem espera. O contrato já prevê o alerta "cuja captura ainda não saiu", com os campos do print vazios.
- **Janela do item em foco:** sai um evento novo com `still_active = true` pedindo captura (P-08), desde que já tenham passado 2 minutos da captura anterior do mesmo item. Enquanto o foco continua no item, a captura se repete a cada 2 minutos.
- **Qual janela pertence ao item (P-11):**
  1. a janela de um processo da instância, contando o aplicativo empacotado da seção 7.4;
  2. se a instância é um programa de console e não tem janela, a do ancestral mais próximo que tenha uma, sem contar o Explorer. É o caso da IA no terminal do editor, do processo auxiliar de console de uma extensão do editor e do terminal aberto diretamente;
  3. se a instância roda em console e nenhum ancestral tem janela, a do Windows Terminal. É o caso do terminal padrão do Windows 11, que não fica na árvore de processos do programa (seção 12).
- **Sem janela em foco:** o alerta fica sem print (D-04). `process_ended` não pede captura.
- **Janela oculta da captura:** pede captura ao ser encontrada e a cada 2 minutos enquanto continuar oculta, porque não depende de foco (EVD-019).
- A ocorrência termina quando o último processo do item fecha ou a janela deixa de estar oculta. Uma nova abertura reinicia a contagem.

As regras 2 e 3 valem só para programa de console, que é o que roda dentro da janela de outro (P-13). Um programa com interface própria aberto a partir de um terminal espera a própria janela: sem essa restrição, o print sairia do terminal antes de a janela existir e gastaria o intervalo de 2 minutos.

Não há tempo de espera em nenhum ponto. Se nenhuma das três regras encontra a janela, o alerta fica sem print. Se uma regra aponta uma janela que não é a do programa, sai um print da tela, no máximo um a cada 2 minutos. Nenhum dos dois erros gasta o intervalo antes do uso real.

Até a T25 existir, o pedido de captura é só um valor devolvido pelas regras; o evento segue sem `evidence_id`.

### 7.6 Provocador

| Cenário | O que faz | Casos |
| --- | --- | --- |
| `programa <nome.exe> [segundos] [filhos]` | Copia a si mesmo para uma pasta temporária com o nome dado, executa e encerra depois do tempo. Com `filhos`, a cópia abre essa quantidade de processos filhos de si mesma | CT-036, CT-039, CT-081, CT-080; P-12 |
| `renomeado` | Copia o `ping.exe` do Windows com outro nome e o executa contra o próprio computador, mantendo o nome original no recurso de versão | CT-037 |
| `cli-ia [sintetico]` | Abre um processo inofensivo, sem janela, cuja linha de comando contém o trecho de uma regra do catálogo (`@anthropic-ai/claude-code`). Com `sintetico`, usa o trecho da blacklist do `argos-mock` | CT-038; P-11 |
| `janela-oculta [monitor]` | Cria uma janela com `WDA_EXCLUDEFROMCAPTURE`, ou com `WDA_MONITOR`, em posição conhecida | CT-044, EVD-019 |
| `titulo` | Cria uma janela e alterna dois títulos em foco | CT-045 |

Os cenários só criam processos e janelas próprios, em pasta temporária, e apagam o que criaram ao terminar. Cada um aceita a duração em segundos (10 por padrão, até 600).

### 7.7 Segurança e dados

- Linhas de comando e títulos podem conter dados pessoais. Vão só para a fila local e para a API; não entram em log nem em saída do cliente.
- Os testes usam dados sintéticos. O teste que lê a máquina real confere só a forma, sem imprimir valores.
- Nenhuma leitura exige privilégio de administrador.

## 8. Critérios de aceitação

- CA-01: Dado monitoramento autorizado, quando um programa da blacklist abre, então sai `process_started` como alerta, com o item, o nome, o caminho e o assinante disponíveis.
- CA-02: Dado um executável da blacklist renomeado, quando ele abre, então o alerta sai pelo nome original ou pelo assinante.
- CA-03: Dado um processo cuja linha de comando contém o trecho de uma regra, quando ele abre, então sai alerta com o item correspondente.
- CA-04: Dado o cliente sem blacklist válida, quando abre um programa de acesso remoto ou de máquina virtual das regras embutidas, então sai alerta.
- CA-05: Dado um programa aberto, quando ele fecha, então sai `process_ended` com nome, caminho e horário.
- CA-06: Dado um programa fora da blacklist, quando abre ou fecha, então os eventos são registro.
- CA-07: Dada uma janela com afinidade que a oculta da captura, quando o modo a encontra, então sai `window_hidden_from_capture` como alerta, com processo e posição.
- CA-08: Dada a troca da janela em foco, então sai `window_focus_changed` como registro com o título, mesmo que o título contenha o nome de um item da blacklist. Em aplicativo empacotado, o processo informado é o do aplicativo.
- CA-09: Dado um programa da blacklist aberto, então o alerta de abertura sai na hora, sem captura. Com uma janela do item em foco, pelas três regras da seção 7.5, sai um evento novo pedindo captura, no máximo um a cada 2 minutos por item. Sem foco não sai nenhum.
- CA-10: Dado monitoramento não autorizado ou encerrado, então nenhum modo coleta nem registra.
- CA-11: `argos-rules` compila e passa nos testes sem o Windows, e `cargo tree -p argos-rules` não mostra dependência do Windows.
- CA-12: Nenhum cenário do provocador nem modo do cliente encerra ou bloqueia outro programa.
- CA-13: Dado um programa que abre vários processos, então sai um evento de abertura e um de encerramento por instância, com `process_count`. Um processo filho que bate com outro item da blacklist gera o próprio alerta.

Nota sobre CA-01 e CA-02, sem mudar os critérios: a assinatura digital não é lida nesta entrega (D-06). O CA-01 é atendido com o item, o nome e o caminho; o assinante nunca está disponível. O CA-02 é atendido pelo nome original; o reconhecimento pelo assinante não é atendido e está registrado como limitação na seção 12.

## 9. Estratégia de testes

| Cenário | Caso oficial | Resultado esperado | Estado |
| --- | --- | --- | --- |
| Regras com listas de processos falsas: abertura, encerramento, pid reaproveitado | CT-053, CT-080, NFR-12 | Eventos e classificação corretos, sem Windows | PASS |
| Regras: nome, nome original, assinante e linha de comando contra blacklist sintética | CT-036, CT-037, CT-038 | Alerta com o item certo; registro para o resto | PASS |
| Regras embutidas sem blacklist | CT-039 | Alerta de acesso remoto e de máquina virtual | PASS |
| Regras: árvore de processos falsa com instância, filho de outra regra, pai encerrado e pid reaproveitado | — | Um evento por instância; filho de outra regra com alerta próprio | PASS |
| Regras: janela do item com árvores falsas (janela própria, ancestral, terminal padrão, Explorer, programa de janela aberto por terminal) | TRN-13 (parte) | As três regras da seção 7.5 apontam a janela certa; o Explorer nunca conta | PASS |
| Regras: captura por foco e intervalo, com relógio falso | TRN-13 (parte) | Alerta de abertura sem captura; captura com o foco no item; nova captura só com 2 minutos de intervalo; nenhuma sem foco | PASS |
| Coletores na máquina real: o próprio teste aparece com caminho e linha de comando; executável do Windows devolve nome original e tipo (console ou janela) | — | Forma correta, sem imprimir valores | PASS |
| Cliente com máquina de mentira e `argos-mock`: leitura só com monitoramento autorizado, eventos na fila, nova versão da blacklist, lista ilegível, sequência de avisos de foco | CT-053, RF-24 | Nenhuma leitura fora do período autorizado; classificação certa na fila | PASS |
| Coletores na máquina real, fora do CI: Calculadora em foco | — | Processo informado é o do aplicativo | PASS, no ensaio |
| Provocador + cliente + `argos-mock` com blacklist sintética | CT-036, CT-037, CT-038, CT-044, CT-045, CT-080 | Evento esperado na fila, com a classificação certa | PASS, no ensaio |
| Provocador + cliente + `argos-mock` sem blacklist válida | CT-039 | Alerta pelas regras embutidas, com `blacklist_version = 0` | PASS, no ensaio |
| Janela do item em foco, de ponta a ponta: janela própria e console clássico | TRN-13 (parte) | Alerta de abertura sem captura e um evento novo pedindo captura | PASS, no ensaio |
| Custo da varredura de 1 segundo durante o ensaio | — | Uso de processador e tempo por varredura medidos e registrados na seção 12 | PASS |
| Programas reais do catálogo (AnyDesk, VirtualBox, WhatsApp, Discord, Telegram) em máquina de laboratório | CT-039, CT-081 | Alerta para cada programa | A EXECUTAR; depende de máquina de teste |
| Alerta com print | CT-036, CT-044, CT-081, EVD-019, TRN-13 (parte do print) | Print associado ao alerta e mostrando a janela do programa | BLOCKED até a T25 |
| Programa da blacklist continua utilizável | TRN-16 | Programa aberto e funcionando durante o alerta | PASS, no ensaio: os programas do provocador rodaram até o fim e saíram sem erro |
| Assinatura digital no alerta | CT-036, CT-037 e CT-044 (parte) | Alerta com a assinatura do executável, como pede o resultado esperado desses casos no plano de testes | NÃO ATENDIDO, por decisão (D-06): o evento sai sem `signer` |
| Verificações do repositório | — | `cargo fmt`, `cargo clippy -D warnings` e `cargo test` verdes, local e no CI | PASS local; CI A EXECUTAR |

## 10. Plano de implementação

- [x] Decidir P-01 a P-12 e D-04 (Murilo, 08/12/2026).
- [x] Aprovar esta spec (Murilo, 08/12/2026).
- [ ] Registrar em `argos-infra/docs/project`, por PR próprio, as decisões `CLI-007-P-11` / `CLI-007-D-04`, `CLI-007-P-12`, `CLI-007-P-08` / `CLI-007-P-02` e `CLI-007-D-06` (assinatura não lida, com o reflexo no RF-26 e no contrato de eventos). Texto preparado na branch local `docs/registrar-decisoes-t11` do argos-infra, sem commit.
- [x] `argos-rules`: diferença de listas, instância de programa, janela do item, decisão de captura e regras embutidas, com testes.
- [x] `argos-collectors`: processos com metadados, com cache de nome original e tipo do executável. A leitura da assinatura foi implementada, medida e retirada (D-06).
- [x] `argos-collectors`: aviso de troca de foco, janela em foco e janelas ocultas da captura.
- [x] `argos-client`: laço dos modos ligado à autorização do agente.
- [x] `argos-provoker`: cenários da seção 7.6.
- [x] Ensaio com provocador, cliente e `argos-mock`; registrar resultados na seção 12.
- [x] Atualizar o README e o índice de specs.
- [x] Revisão antes do PR (08/12/2026), registrada na seção 12.
- [x] Confirmar a P-13 e decidir D-06 e D-07 (Murilo, 08/12/2026): P-13 confirmada; leitura da assinatura retirada; D-07 adiada.
- [ ] PR para `develop`, CI e revisão humana.

## 11. Dependências e decisões pendentes

| Item | Proposta | Estado |
| --- | --- | --- |
| P-01 · Como detectar abertura e encerramento | Consultar a lista de processos a cada 1 segundo, lendo só pid, pai, nome e início; os outros dados são lidos apenas do processo novo. Funciona sem administrador e custou cerca de 5 ms para 313 processos (seção 12). Limite: processo que vive menos de 1 segundo pode não ser visto. Os avisos do sistema não servem aqui: o ETW do kernel exige administrador ou permissão concedida por ele, o `Win32_ProcessStartTrace` exige administrador, e a consulta WMI por `__InstanceCreationEvent` é ela mesma uma varredura, feita pelo WMI. O Safe Exam Browser também usa varredura por temporizador. O intervalo de 1 segundo é confirmado no ensaio, com o custo medido | DECIDIDA por Murilo em 08/12/2026: 1 segundo, desde que não pese. O custo é medido no ensaio e, se pesar, o intervalo volta para decisão |
| P-02 · Processos já abertos | No início do monitoramento e a cada nova versão da blacklist, emitir `process_started` só para os processos abertos que batem com a blacklist, com `already_running = true`. Os demais já constam do inventário inicial | DECIDIDA por Murilo em 08/12/2026 |
| P-03 · Linha de comando | Enviar como o sistema entrega, cortada em 2.048 caracteres, sem mascarar. O RF-26 pede o registro e o aviso informa a coleta | DECIDIDA por Murilo em 08/12/2026: enviar como está, cortada |
| P-04 · Assinante | Nome do titular do certificado da assinatura embutida no executável, só quando a assinatura confere, sem consulta de revogação pela rede. Executável assinado apenas por catálogo do Windows fica sem `signer`: essa forma é usada em componentes do próprio Windows, e os assinantes do catálogo do ARGOS são fabricantes que embutem a assinatura. Processo que o cliente não consegue abrir também fica sem `signer` (seção 7.2) | DECIDIDA por Murilo em 08/12/2026 e SUBSTITUÍDA no mesmo dia pela D-06: a assinatura não é lida nesta entrega |
| P-05 · Sinais gerais embutidos | Em uso normal, as regras vêm da API, dentro da blacklist. A cópia embutida só vale quando a blacklist chega com assinatura inválida e o cliente não tem nenhuma anterior válida. Ela leva as regras dos itens 402, 403 e 414 do catálogo (V3 da T12), que são os sinais gerais reconhecidos por processo. Risco: a cópia desatualiza se o catálogo mudar; mitigação: constante única com a origem anotada | Não é decisão nova: decorre de `PT-PD-13` (sinais gerais embutidos) e de `PT-PD-12` (navegador não suportado é sinal geral), já registradas |
| P-06 · Troca de foco | Receber do Windows o aviso de troca da janela em primeiro plano (`SetWinEventHook` com `EVENT_SYSTEM_FOREGROUND` e `EVENT_SYSTEM_MINIMIZEEND`), em uma thread própria, e emitir um evento por troca. A mudança de título na mesma janela é lida na varredura de 1 segundo, o que já limita a um evento por segundo. A varredura também confere a janela em foco, para o caso de um aviso não chegar. Título cortado em 512 caracteres. Motivo: a consulta a cada 500 ms da versão 0.1 perde trocas rápidas, e a captura da P-11 depende do foco. O Safe Exam Browser usa o mesmo aviso. Alternativa mais simples: só a varredura de 1 segundo, aceitando perder foco que dure menos que isso | DECIDIDA por Murilo em 08/12/2026: aviso do Windows |
| P-07 · Janela oculta | Verificar na varredura de 1 segundo as janelas visíveis, não encobertas pelo sistema e não minimizadas, com `GetWindowDisplayAffinity`. O Windows não avisa quando a afinidade muda, então a varredura é necessária; ela custou 0,14 ms. Tratar como oculta tanto `WDA_EXCLUDEFROMCAPTURE` quanto `WDA_MONITOR`, informando qual em `affinity`. Um alerta por janela ao ser encontrada. A leitura funcionou a partir de outro processo em janela comum (seção 12). Limites: aplicativos legítimos, como gerenciadores de senha, também usam o recurso, e por isso o evento leva processo e assinante para a análise humana; conteúdo escondido por outro meio não é visto | DECIDIDA por Murilo em 08/12/2026: os dois modos geram alerta, e a verificação roda na varredura de 1 segundo, com a mesma condição da P-01. O evento leva o processo e o caminho; o assinante saiu com a D-06 |
| P-08 · Evento da captura repetida | O catálogo não tem `type` para "o item continua aberto". Proposta: repetir o `type` da ocorrência (`process_started` do processo raiz ou `window_hidden_from_capture`) com `still_active = true`. A alternativa é um `type` novo, que exige PR no contrato e mudança na API | DECIDIDA por Murilo em 08/12/2026: repetir o `type` com `still_active = true`, sem mudar o contrato |
| P-09 · Onde os modos rodam | No processo único atual, na conta do aluno, até a T32. As traits permitem mover o modo Processos para o serviço depois | DECIDIDA por Murilo em 08/12/2026 |
| P-10 · Programa renomeado no provocador | Copiar um executável do próprio Windows com outro nome, sem acrescentar dependência de build para gerar recurso de versão. O caso só casa com uma blacklist que tenha esse nome original, como a do `argos-mock` | DECIDIDA por Murilo em 08/12/2026: aceita, por ser só um cenário de teste |
| P-11 · Momento da captura | O alerta nasce quando o processo abre, antes de a janela aparecer. Em uma medição, a Calculadora levou 460 ms entre o processo e a janela em foco; o tempo varia com o programa e com a máquina. Um print no instante do alerta não mostra o programa e, pelo RNF-26, ainda impede o print útil pelos 2 minutos seguintes. Proposta do Murilo, mantida: a captura só sai com uma janela do item em foco. Detalhamento: (1) o alerta de abertura é gravado na hora, sem print; (2) com uma janela do item em foco, sai um evento com `still_active = true` e a captura, no máximo uma a cada 2 minutos por item; (3) a janela do item é definida pelas três regras da seção 7.5. Não há tempo de espera: os dois erros possíveis são um alerta sem print ou um print a mais, e nenhum gasta o intervalo antes do uso real. Limite: janela visível que não recebe foco de novo não renova a captura. Alternativas não recomendadas: captura no instante do alerta (RN-13 ao pé da letra); captura de garantia aos 2 minutos sem foco, que pode sair sem o programa na tela e adiar o print do uso real; segurar o alerta até a janela aparecer para ter um evento só, que exige um prazo e atrasa o aviso ao fiscal; calcular se a janela está visível sem foco, como o Chromium faz, que é mais preciso e bem mais complexo | DECIDIDA por Murilo em 08/12/2026: captura por foco, alerta de abertura sem print e as três regras da janela do item. O print continua sendo da tela toda, com todos os monitores (`PT-PD-07`) |
| P-12 · Programa com vários processos | Aplicativos como Claude, Discord e Teams abrem vários processos e criam e encerram auxiliares durante o uso. Proposta: um evento por instância do programa. Cada processo é classificado primeiro. Depois, o processo cujo pai está vivo e tem a mesma classificação não gera evento próprio: os dois batem com o mesmo item da blacklist ou, fora da blacklist, têm o mesmo executável. Ele entra em `process_count`, e `process_ended` sai quando o último processo da instância fecha. Um filho que bate com outro item gera o próprio alerta. Na medição, a regra do pai deu uma raiz por programa em 6 de 7 programas com vários processos; no sétimo saíram duas raízes, por motivo não apurado. O parâmetro `--type=` do Chromium não serve para isso (seção 12). A regra vale para alertas e para registros, o que reduz o volume de eventos | DECIDIDA por Murilo em 08/12/2026: um evento por instância, em alertas e registros. O RF-26 fala em registrar processos; essa leitura entra no mesmo PR de `argos-infra/docs/project` da D-04 |
| D-04 · Alerta sem print | Com a P-11, ficam sem print o alerta de abertura (o print vem no evento de uso), o alerta de encerramento e o alerta de um item que nunca tem janela em foco. O contrato de eventos já prevê o alerta "cuja captura ainda não saiu". O que falta decidir é o alerta cuja captura não sai nunca: a RN-13, o RF-36 e a PD-01 do plano de testes dizem que alerta de blacklist tem print | DECIDIDO por Murilo em 08/12/2026: o alerta sem print é aceito. Falta registrar em `argos-infra/docs/project`, por PR próprio com revisão do Murilo |
| D-01 · Print | CT-036, CT-044, CT-081, EVD-019 e TRN-13 pedem print. A T25 ainda não existe. A conferência de que o print no instante do foco já mostra o conteúdo da janela também fica para o ensaio com a T25 | Parte do print fica BLOCKED |
| D-02 · Regras do catálogo | 9 programas do catálogo ainda têm o nome do executável por conferir em instalação real (registro de decisões, "Em aberto") | Pode impedir CT-036 e CT-081 para esses itens, sem defeito do cliente |
| D-03 · Máquina de teste | Programas reais do catálogo não devem ser instalados na máquina de desenvolvimento | Casos com programas reais dependem de máquina de laboratório ou VM |
| P-13 · Regras 2 e 3 só para programa de console | Ajuste da P-11 feito na implementação. Aplicar a regra do ancestral com janela a qualquer programa faz o print sair do terminal quando um programa com interface própria é aberto por ele: a janela do programa ainda não existe, e o intervalo de 2 minutos é gasto antes do uso real. Por isso as regras 2 e 3 valem só para executável de console (subsistema do cabeçalho do arquivo), que é o que roda dentro da janela de outro. Efeito colateral: um processo auxiliar sem janela que não seja de console fica sem print | CONFIRMADA por Murilo em 08/12/2026. O texto preparado para `argos-infra/docs/project` já traz a restrição |
| D-05 · Serviço renomeado | Um programa de acesso remoto que roda como serviço só entrega o nome ao cliente sem administrador (seção 7.2). Se o executável do serviço for renomeado, o cliente não o reconhece | Limite registrado; avaliar na T32 se o serviço do ARGOS consegue ler esses dados |
| D-06 · Assinatura digital não lida | A varredura de 1 segundo custa cerca de 4 a 6 ms. A primeira, na partida do monitoramento, lê os dados de todos os processos abertos. Com a leitura da assinatura, ela levou 7,5 s na primeira execução do dia e de 0,8 a 1,3 s nas seguintes, porque conferir a assinatura obriga o Windows a ler o arquivo inteiro, e havia 75 executáveis, alguns de 200 a 360 MB (seção 12). Sem ela, a partida leva de 52 a 140 ms. Consequências: o escopo da issue #7 e o resultado esperado de CT-036, CT-037 e CT-044 no plano de testes citam a assinatura; o cliente não envia `signer`; a regra `signers` do catálogo, usada nos itens Claude, Discord e Acesso remoto, não casa com os eventos do cliente; como esses itens não têm `original_names`, um executável deles renomeado não é reconhecido; e o RF-26, que pede o registro da assinatura digital, fica atendido só em parte. `argos-rules` continua comparando `signer`, que segue no contrato | DECIDIDO por Murilo em 08/12/2026: retirar a leitura da assinatura, por ser o que demora. Falta registrar em `argos-infra/docs/project`, por PR próprio, com o reflexo no RF-26, no contrato de eventos e nos casos CT-036, CT-037 e CT-044 |
| D-07 · Reconhecimento pela assinatura | O item nasceu do caso de um executável de acesso remoto renomeado e adulterado, que perderia a assinatura válida e deixaria de bater com a regra `signers`. Com a D-06, nenhum executável é reconhecido pela assinatura, e o caso passa a ser parte de uma lacuna maior: executável renomeado de item que, além do nome, só tem `signers` | ADIADO por Murilo em 08/12/2026: "tratamos no futuro". Nada implementado |
| D-08 · `vmwp.exe` no item 403 | O item de máquina virtual do catálogo inclui o processo do Hyper-V (`vmwp.exe`), que existe em toda máquina com WSL2, Docker Desktop ou Sandbox do Windows em uso. No ensaio, a máquina de desenvolvimento gerou esse alerta na partida | Observação para o catálogo (T12); fora do escopo desta tarefa. O catálogo é o inicial (`0412-catalogo`) e muda por nova migração. O registro de decisões já tem em aberto a conferência das regras de 13 itens em instalação real, entre eles o Windows Sandbox; o `vmwp.exe` pode ser levado para essa conferência |

## 12. Registro de implementação e validação

| Verificação | Observado | Estado |
| --- | --- | --- |
| Leitura da issue #7, de `docs/project` (infra 409128d), do catálogo V3 e do contrato de eventos do backend (052572a) | Escopo, 13 casos e regras identificados; sem conflito entre issue e fonte de verdade | PASS: inspeção documental |
| `cargo fmt --all -- --check` | Sem diferenças | PASS |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | Sem avisos | PASS |
| `cargo test --workspace --locked` | 179 testes, nenhum falhou. Novos: 27 em `argos-rules/tests/modes.rs`, 11 nos coletores do Windows, 8 em `argos-client/tests/monitor.rs` e 5 no provocador | PASS |
| `cargo tree -p argos-rules --locked` | Nenhuma crate do Windows, nem nas dependências de teste | PASS (CA-11) |
| Ensaio `cargo run --release -p argos-client --example modes_probe -- <argos-provoker.exe>` | Todos os casos abaixo; o relatório do ensaio não fica no repositório | PASS |
| CI no GitHub | Sem push até agora | A EXECUTAR |

### Ensaio de 08/12/2026

Mesmo `Agent` e mesmo `Monitor` da bandeja, coletores reais, `argos-mock` no lugar da API e o provocador, em Windows 11 Pro build 26300, sem privilégio de administrador, com binários de release. A saída do ensaio traz tipo, classificação, item e nomes de campos; valores só de processos e janelas do provocador.

| Cenário | Observado | Estado |
| --- | --- | --- |
| `programa synthetic-ai.exe 4 3` | Um `process_started` e um `process_ended`, alertas do item `Synthetic AI`, com `process_count = 4`; o provocador que o abriu saiu como registro | PASS (CT-036, CT-080, P-12) |
| `programa editor-sintetico.exe 3` | Abertura e encerramento como registro | PASS (CT-053) |
| `renomeado 4` | Alerta do item `Synthetic Renamed` com `name = argos-renomeado.exe` e `original_name = ping.exe` | PASS (CT-037) |
| `cli-ia sintetico 4` | Alerta do item `Synthetic CLI` só para o processo com o trecho na linha de comando; o pai, de mesmo executável, saiu como registro | PASS (CT-038) |
| `janela-oculta 4` e `janela-oculta monitor 4` | Um `window_hidden_from_capture` por janela, alerta sem item, com `affinity` `exclude_from_capture` e `monitor`, processo, título e posição `120, 120, 480 x 240`, a mesma pedida pelo provocador | PASS (CT-044) |
| `titulo 6` | `window_focus_changed` como registro na troca de foco e a cada troca de título | PASS (CT-045) |
| Cópia do provocador como `synthetic-ai.exe` rodando `titulo 5` | Alerta de abertura sem `still_active` e um evento novo com `still_active = true` quando a janela recebeu o foco | PASS (P-11, regra 1) |
| `cli-ia sintetico 6` em console clássico (`conhost.exe`) | A janela é atribuída ao primeiro programa do console, e não ao `conhost.exe` nem ao processo filho. Com ela em foco saiu um evento com `still_active = true` para o item | PASS (P-11, regra 2) |
| Programas de console do provocador, abertos a partir do terminal do editor | Em duas das três execuções saiu um evento com `still_active = true` por item, e em uma não saiu nenhum. O ensaio não registrou qual janela estava em foco em cada momento | Observação, coerente com a regra 2 da P-11 |
| Calculadora | A janela foi atribuída ao processo do aplicativo, e não à moldura do Windows; em foco, o processo informado foi o do aplicativo | PASS (CA-08) |
| Sem blacklist válida: `programa AnyDesk.exe 3` e `programa VirtualBoxVM.exe 3` | Alertas `Acesso remoto` e `Máquina virtual` com `blacklist_version = 0`; `synthetic-ai.exe`, que só existe na blacklist recusada, saiu como registro | PASS (CT-039, `PT-PD-13`) |
| Sem blacklist válida: programas já abertos na máquina | Na partida saíram dois alertas com `already_running = true`: um programa real do item 402, reconhecido pelo nome, e o `vmwp.exe` do Hyper-V, só com nome (D-08) | Observação; não substitui o teste em máquina de laboratório |

Revisão antes do PR, em 08/12/2026, com releitura de todo o código da tarefa contra a issue, esta spec e o plano de testes:

| Achado | O que foi feito | Estado |
| --- | --- | --- |
| Uma sequência de avisos de foco segurava a varredura de processos: cada aviso pendente era atendido antes dela, e a fila de avisos não tinha limite. O teste novo falhou com 4 milhões de avisos, sem nenhuma varredura em 5 s | A fila passou a guardar um aviso só e a varredura vencida passa na frente (seção 7.1). Teste `stream_of_focus_notices_does_not_hold_back_the_scan` | CORRIGIDO; teste PASS |
| O controle do intervalo de captura usava texto com prefixo para separar item de janela oculta, e a janela oculta era lembrada em dois lugares | Um controle por tipo de ocorrência, com a chave própria de cada um. Sem mudança de comportamento: os 27 testes das regras seguem passando | REORGANIZADO |
| `argos-rules` expunha as peças internas dos modos | Fora da crate ficam só `Modes`, os dados de entrada, `Finding` e os limites | REORGANIZADO |
| CT-036 e CT-044 citam a assinatura no resultado esperado, além de CT-037 e do RF-26 | Registrado em D-06, na seção 9 e no texto preparado para `argos-infra/docs/project` | REGISTRADO |
| O ensaio não abria o console clássico quando recebia o provocador por caminho relativo, como no comando do README | O ensaio passa a usar o caminho completo | CORRIGIDO |
| As regras embutidas conferem com os itens 402, 403 e 414 do catálogo V3 do backend (052572a) | Nenhuma mudança | PASS: inspeção |

Depois dessas mudanças o ensaio rodou duas vezes, com `PASS` em todos os casos que não dependem de foco. Os três que dependem (`titulo`, janela própria do item e console clássico) ficaram NÃO VERIFICADO nessas duas rodadas: a máquina estava em uso e o Windows negou o foco às janelas do provocador. Em seguida o Murilo repetiu o ensaio com a máquina parada e informou `PASS` em todos os casos, inclusive nesses três; a saída dessa rodada não ficou registrada. Nessas duas rodadas, a decisão de captura apareceu na máquina real pela regra 2: programas de console do provocador abertos a partir do terminal do editor em foco geraram o evento com `still_active = true`.

Custo medido no ensaio:

| Medida | Observado |
| --- | --- |
| Varredura de 1 segundo, com a máquina em uso normal | 3,9 a 5,9 ms por varredura, em seis execuções de 15 varreduras cada |
| Processador do processo de ensaio inteiro (cliente, `argos-mock` e o próprio ensaio) | 0,21% a 0,62% de um núcleo |
| Varredura de partida, sem ler a assinatura (estado entregue) | De 52 a 140 ms, em três execuções com as duas fases |
| Varredura de partida, com a leitura da assinatura (retirada pela D-06) | 7,5 s na primeira execução; 0,8 s a 1,3 s nas seguintes, com os arquivos já em memória |
| Onde ia o tempo da partida com a assinatura, com 327 processos e 75 executáveis distintos | Abrir os processos e ler caminho e linha de comando: 16 ms. Nome original: 39 ms. Tipo do executável: 8 ms. Assinatura: 2,3 s em uma thread, com até 320 ms por arquivo de 360 MB |

Limitações:

- Programas reais do catálogo não foram instalados nesta máquina (D-03). O caso com programas reais segue A EXECUTAR.
- A captura ainda não existe (D-01). O pedido de captura é o campo `capture` devolvido pelas regras; hoje o evento com `still_active = true` segue sem `evidence_id`.
- A regra 3 da janela do item (programa de console no Windows Terminal padrão) foi testada só com árvore de processos sintética. O ensaio cobriu o terminal do editor e o console clássico.
- A posição da janela oculta é a que o Windows entrega ao cliente. A correspondência com os pixels do print, com escala de monitor diferente de 100%, fica para a T25.
- A assinatura digital não é lida (D-06). O evento sai sem `signer`, a regra `signers` dos itens Claude, Discord e Acesso remoto não casa no cliente e um executável renomeado desses itens não é reconhecido. O RF-26 e o escopo da issue #7 pedem o registro da assinatura, o resultado esperado de CT-036, CT-037 e CT-044 a cita, e o contrato de eventos lista `signer` entre os campos comparados; a divergência vai para `argos-infra/docs/project` por PR próprio.
- Processo que vive menos de 1 segundo pode não ser visto (P-01).

Medições de pesquisa de 08/12/2026, em Windows 11 Pro build 26300, sem privilégio de administrador, com scripts temporários que não ficam no repositório. Servem para escolher entre as propostas; não validam a implementação.

| Pergunta | Observado | Resultado |
| --- | --- | --- |
| O cliente sem administrador lê os dados de todos os processos? | Na sessão do usuário: 173 processos, 8 não puderam ser abertos. Em outras sessões: 140 processos, 138 não puderam ser abertos e nenhum entregou caminho ou linha de comando | Não. Limite registrado na seção 7.2 e em D-05 |
| Quanto custa a varredura? | Lista de 313 processos: 5,4 ms. Janelas de nível superior com afinidade e estado de encoberta: 0,14 ms | Uma varredura por segundo é barata |
| A afinidade de uma janela pode ser lida de outro processo, em janela comum? | Três janelas de teste sem camadas, criadas por outros processos: valores `0x0`, `0x1` e `0x11` lidos corretamente | Sim, apesar de a documentação citar só janelas em camadas |
| O parâmetro `--type=` identifica o processo principal de um programa Chromium ou Electron? | Em 5 de 7 programas só o principal não tinha o parâmetro. Em um editor, 4 processos não tinham; em outro programa, 2 | Não é confiável |
| O pai com outro nome identifica a raiz do programa? | Uma raiz em 6 de 7 programas; no sétimo, duas raízes, por motivo não apurado | Sim na maioria; o caso das duas raízes fica para o ensaio |
| O programa de terminal fica na árvore de processos do terminal? | No terminal do editor, o shell é filho do editor. No terminal padrão do Windows 11, `cmd.exe` é filho de quem o abriu, e `WindowsTerminal.exe` e `OpenConsole.exe` são filhos de `svchost.exe` | Só quando o terminal abre o programa. Daí a regra 3 da seção 7.5 |
| Quem é o dono da janela de um aplicativo empacotado? | Calculadora: a janela é do `ApplicationFrameHost.exe`; a janela filha `Windows.UI.Core.CoreWindow` é do `CalculatorApp.exe` | Confirma a seção 7.4 |
| Quanto tempo passa entre o processo e a janela? | Calculadora: processo visto em 298 ms, janela visível em 760 ms e em foco em 761 ms | A janela aparece depois do alerta; visível e em foco coincidem |

O dono da janela do console clássico (`conhost.exe`) foi medido depois, no ensaio: é o primeiro programa do console.

## 13. Definition of Done

- [x] Spec e propostas aprovadas; P-13 confirmada e D-06 decidida em 08/12/2026.
- [x] Critérios de aceitação atendidos, sem coleta fora do período autorizado. A parte do print fica para a T25 (D-01). O reconhecimento pelo assinante, citado no CA-01 e no CA-02, não é atendido, por decisão (D-06).
- [x] Testes aplicáveis executados e registrados; bloqueios declarados sem reduzir critérios.
- [x] README e índice de specs atualizados.
- [ ] CI verde e revisão humana concluída.

## 14. Referências

- [Issue #7](https://github.com/Argos-Exam-Monitor-System/argos-client/issues/7).
- Fonte de verdade em [argos-infra/docs/project](https://github.com/Argos-Exam-Monitor-System/argos-infra/tree/develop/docs/project): requisitos, registro de decisões, contratos de eventos e de blacklist, plano de testes.
- Catálogo no argos-backend: `application/src/main/resources/db/migration/V3__load_blacklist_catalog.sql`; `ClientEventTypes.java`.
- [SPEC-012](012-fila-local-blacklist-e-reenvio.md): fila, classificação e autorização usadas por esta tarefa.

Fontes técnicas da versão 0.2:

- Safe Exam Browser, monitor de aplicações: [ApplicationMonitor.cs](https://github.com/SafeExamBrowser/seb-win-refactoring/blob/master/SafeExamBrowser.Monitoring/Applications/ApplicationMonitor.cs) e [SystemHook.cs](https://github.com/SafeExamBrowser/seb-win-refactoring/blob/master/SafeExamBrowser.WindowsApi/Hooks/SystemHook.cs). Varredura de processos por temporizador e aviso de troca de foco.
- Microsoft: [GetWindowDisplayAffinity](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getwindowdisplayaffinity) e [SetWindowDisplayAffinity](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwindowdisplayaffinity). Leitura a partir de qualquer processo; `WDA_EXCLUDEFROMCAPTURE` desde o Windows 10 2004; o recurso não é uma garantia de segurança.
- Microsoft: [SetWinEventHook](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-setwineventhook). Avisos de janela fora do processo observado.
- Microsoft, The Old New Thing: [janelas visíveis e encobertas](https://devblogs.microsoft.com/oldnewthing/20200302-00/?p=103507). `IsWindowVisible` junto com `DWMWA_CLOAKED`.
- Microsoft: [EventAccessControl](https://learn.microsoft.com/en-us/windows/desktop/api/Evntcons/nf-evntcons-eventaccesscontrol) e [sessão do SystemTraceProvider](https://learn.microsoft.com/en-ca/Windows/win32/etw/configuring-and-starting-a-systemtraceprovider-session). Permissões do ETW.
- Microsoft: [monitorar abertura de processo por WMI](https://devblogs.microsoft.com/scripting/use-powershell-to-monitor-for-process-startup/). `Win32_ProcessStartTrace` exige administrador.
- Microsoft: [WinVerifyTrust com assinatura embutida ou de catálogo](https://learn.microsoft.com/en-us/archive/blogs/winsdk/using-winverifytrust-api-to-verify-the-embedded-signature-of-a-file-or-fall-back-to-catalog-signature-verification). Base da P-04; a leitura foi retirada pela D-06.
- Microsoft: [Windows Terminal como terminal padrão do Windows 11](https://devblogs.microsoft.com/commandline/windows-terminal-is-now-the-default-in-windows-11/).
- Chromium: [detecção de janelas encobertas no Windows](https://chromium.googlesource.com/chromium/src/+/master/docs/windows_native_window_occlusion_tracking.md). Base da alternativa não recomendada na P-11.
- Electron: [modelo de processos](https://electronjs.org/docs/latest/tutorial/process-model).
