# SPEC-015 — T32 · Proteção, horário-limite, instalador MSI, LOAD-005 e LOAD-006

## Metadados

| Campo | Valor |
| --- | --- |
| Identificador | SPEC-015 |
| Repositório / issue | argos-client / [#15](https://github.com/Argos-Exam-Monitor-System/argos-client/issues/15) (T32) |
| Tarefa | Cliente pronto para a prova: protegido, instalado pelo administrador, usado pelo aluno sem administrador e leve |
| Tipo / status | feat / EM REVISÃO — entrega 1 integrada (PR #32); entrega 2 opcional (D-03); entrega 3 no PR #33 em rascunho, MSI gerado no CI e correção concorrente de CA-12 pendente; entrega 4 pendente |
| Versão / data | 0.3 / 09/12/2026 |
| Responsável | Murilo (@murlokfs) |
| Dependências formais | T24 (#12) e T25 (#13) integradas em `develop`; T10 (bandeja e páginas locais). No backend, já em `develop`: `POST /participations/{id}/leave` (`PT-PD-05`) e o aceite de eventos sem HMAC com `client_restarted_offline` (`015-P-02`) |
| Entregas | Quatro, cada uma com branch e PR próprios para `develop`, mencionando a #15 (D-01). A segunda ficou opcional (D-03); a issue fecha depois da terceira e da quarta |
| Branches | Entrega 1: feat/saida-limpeza-e-reinicio-offline (PR #32). Entrega 3: feat/instalador-msi, a partir da entrega 1 |
| Bases conferidas | cliente a7082b7; infra d843036; backend 5d99acd |
| Aprovação | Aprovada pelo Murilo em 09/12/2026, na versão 0.1, com a resposta "ok" ao pedido de aprovação. As decisões D-01 e D-02 são dele; as propostas P-01 a P-08 e P-10 a P-15 ficam aceitas como recomendadas, e a P-09 foi substituída pela D-02. Na versão 0.2, também em 09/12/2026, o Murilo decidiu a D-03 (serviço opcional) e a D-04 (atualização automática) e pediu o MSI sem o serviço. As propostas P-16 a P-22 detalham essas decisões e esperam a revisão dele. Na versão 0.3, a implementação da entrega 3 acrescentou as propostas P-23 a P-27, que também esperam a revisão dele |

## 1. Contexto

Hoje o cliente inteiro roda num processo só, na conta do aluno:
- a bandeja e as páginas locais (login, aviso, código e status);
- o agente de tela, isto é, os modos de coleta e o print;
- o núcleo da T24: fila, chave HMAC, heartbeat e envio.

O token do Keycloak passa pelo `InProcessLink`, dentro do mesmo processo, e a fila fica na pasta indicada por `ARGOS_STATE_DIR`.

O que já funciona e continua igual:
- **HMAC encadeado:** a API percebe evento alterado, apagado, repetido ou fora de ordem (T24, CT-097).
- **Fim da sessão:** o heartbeat roda a cada 3 a 5 s. Sessão ou participação encerrada para a coleta na hora, o fim fica gravado, e as pendências anteriores ao fim continuam saindo (CT-095).
- **Horário-limite sem rede:** o cliente para no último prazo recebido. Usa o horário da API mais um contador interno do Windows, nunca o relógio do PC (`PT-PD-10`; NFR-24 no ensaio da T24).
- **Prazo vencido com a sessão aberta:** o cliente para e continua consultando; se o professor estender o prazo, volta a coletar.
- **Prints:** apagados quando recebidos ou vencidos (T25).

O que falta, e é o objeto desta spec:
- **Proteção:** como tudo roda na conta do aluno, ele consegue encerrar ou suspender o cliente, ler a memória dele, inclusive a chave HMAC, e mexer no arquivo da fila (RNF-18, `PT-PD-06` arquitetura).
- **Fim e retomada:** não há "Sair da sessão" (`PT-PD-05`), limpeza local (RNF-27) nem retomada depois de reinício sem rede (`PT-PD-06` rede, RF-22).
- **Instalação:** não há instalador nem início com o Windows (RF-16, RNF-33, `0312-MSI`).
- **Custo:** CPU e memória não foram medidas numa sessão (RNF-05).

## 2. Objetivo

Entregar o cliente pronto para a prova, em quatro partes que podem ser revisadas e testadas uma de cada vez:

1. Saída da sessão, limpeza local e reinício sem rede, ainda no processo único.
2. Divisão em serviço ARGOS e agente de tela, com a chave HMAC e a fila fora do alcance do aluno. Opcional desde a D-03.
3. Instalador MSI, com permissões, início automático e atualização automática (D-04).
4. Medição de CPU e memória.

## 3. Escopo

### Entrega 1 — Saída, limpeza e reinício sem rede

- "Sair da sessão" na bandeja, como na `PT-PD-05`.
- Limpeza local depois do fim e da confirmação do envio (RNF-27).
- Retomada depois de reinício sem rede, com eventos sem HMAC e sequência contínua (`PT-PD-06` rede, RF-22).
- Testes de CT-100 (`PT-PD-10`), NFR-03 e NFR-24 com o processo reiniciado.

Dá para testar sem instalador: o reinício é do processo, com a API fora do ar.

### Entrega 2 — Serviço ARGOS e agente de tela (opcional, D-03)

Pela D-03, o cliente segue num processo só, na conta do aluno. O desenho abaixo e o da seção 7.2 ficam registrados para quando a divisão for feita.


- Serviço ARGOS na conta virtual `NT SERVICE\ArgosAgent`, com a chave HMAC, a fila, o heartbeat e o envio de eventos e prints.
- A bandeja e o agente de tela na conta do aluno, falando com o serviço por um named pipe local.
- O bloqueio contra encerrar o cliente vem do ambiente do laboratório (D-02). O cliente cuida das quedas: se o agente de tela for encerrado, suspenso ou travar sem logoff nem desligamento, o serviço grava alerta e a API mostra a desconexão.

### Entrega 3 — Instalador MSI, permissões e atualização

- MSI por máquina (WiX `perMachine`), instalado pelo administrador.
- `argos-client.exe` aberto no login de qualquer usuário, sem serviço (D-03).
- Programa em `Program Files`; fila na conta de cada aluno, em `%LOCALAPPDATA%\Argos` (P-17).
- Configuração de produção (endereço da API e do Keycloak) gravada pelo instalador em `HKLM`, fora do alcance do aluno. Com o cliente instalado, as variáveis de ambiente não valem (P-16).
- Atualização automática (D-04): o `argos-update.exe`, rodado como SYSTEM por uma tarefa agendada no login, baixa a versão nova das GitHub Releases, confere a assinatura e instala. O cliente não deixa entrar numa sessão com atualização pendente.
- Workflow de release que gera o MSI, assina o arquivo de versão e anexa os dois à release.

### Entrega 4 — Medições

- LOAD-005: sessão de 1 hora, com meta de 2% de CPU e 150 MB de memória, somando os dois processos.
- LOAD-006: Chrome e Edge abertos, com e sem o cliente.

## 4. Fora do escopo

- Saída de participante com pedido ainda pendente: segue em aberto no registro de decisões. O menu só aparece para participação aprovada.
- Troca de usuário do Windows, troca de rede e proxy (`CLI-009-D-06`).
- Bloqueio aplicado pelo próprio cliente no processo do aluno (D-02, V-04): quem impede o usuário comum de encerrar o cliente é o ambiente do laboratório. Com a entrega 2, o serviço, em outra conta, fica fora do alcance do aluno.
- Reabrir o cliente quando ele for encerrado: depende da entrega 2 e de um serviço como SYSTEM ou do Agendador de Tarefas. Adiado pelo Murilo em 09/12 (D-03).
- Atualizar o cliente durante uma prova: a atualização espera a prova acabar (P-22).
- Assinatura digital (certificado) do executável e do MSI.
- Mudanças na API: nenhuma prevista.

## 5. Rastreabilidade

| Caso | Entrega |
| --- | --- |
| CT-079 · Fim da participação | 1 |
| NFR-27 · Limpeza local | 1 |
| CT-031 · Retorno após reinício do computador (lógica; reboot real na 3) | 1 e 3 |
| CT-100 · Horário-limite alterado com o cliente offline | 1 |
| NFR-03 · Limite temporal da coleta; NFR-24 · Horário-limite | 1 |
| CT-050, CT-101, CT-102 · Encerrar pelo Gerenciador de Tarefas, `taskkill /f`, `Stop-Process -Force` | Ambiente do laboratório (D-02). Sem a entrega 2 (D-03), o encerramento aparece como desconexão em 15 s; com ela, também como alerta do serviço |
| CT-103 · Suspender o processo | Ambiente do laboratório (D-02). A suspensão aparece como desconexão em 15 s |
| CT-088 · Leitura, escrita de memória e injeção de código; NFR-18 · Proteção do processo | Ambiente do laboratório (D-02). Sem a entrega 2 (D-03), a chave HMAC e a fila ficam na conta do aluno (L-01) |
| CT-104 · Logoff, reinício ou desligamento | 3 |
| CT-020 · Cliente inicia com o login do Windows | 3 |
| CT-090 · Trocar o executável; NFR-33 · Sem privilégios de administrador | 3 |
| Atualização automática (D-04, fora do plano de testes) | 3 |
| LOAD-005, LOAD-006, NFR-05 | 4 |

## 6. Regras de negócio

- **RN-A.** Coleta só no período autorizado (RNF-03), inclusive na retomada sem rede.
- **RN-B.** A chave HMAC só existe em memória, nunca em disco (RNF-21). Com a entrega 2, fica só no serviço, e o processo do aluno nunca a recebe (`PT-PD-06` arquitetura). Sem ela (D-03), fica no processo do aluno, protegido pelo ambiente do laboratório (D-02).
- **RN-C.** "Sair da sessão" só para o monitoramento depois de a API confirmar. Sem rede, o monitoramento continua (`PT-PD-05`).
- **RN-D.** A limpeza só apaga o que a API confirmou, e só depois do fim (RNF-27).
- **RN-E.** Toda interrupção do cliente chega ao professor: como desconexão na API em 15 s e, com a entrega 2, também como alerta do serviço (RNF-18, RNF-31).
- **RN-F.** Ninguém entra numa sessão com atualização pendente, e uma prova em andamento nunca é interrompida por atualização (D-04).

## 7. Requisitos técnicos

### 7.1 Entrega 1

**Sair da sessão (`PT-PD-05`):**
- A bandeja ganha "Sair da sessão", ativo só com a participação aprovada e não encerrada.
- O item abre uma página local de confirmação, como as demais páginas do cliente (P-01).
- Confirmado, o cliente:
  1. envia os eventos pendentes, até não sobrar nenhum;
  2. chama `POST /participations/{id}/leave`;
  3. com `200`, marca o fim, para a coleta e mostra "Participação encerrada", com o ícone em preto e branco. `409` de participação já encerrada também conta como fim.
- Sem rede ou com outra falha, a página diz que o monitoramento continua, e nada muda.
- Prints pendentes continuam saindo depois da saída, dentro do prazo do token (P-02).

**Limpeza local (RNF-27, P-03):**
- Vale para cada conexão encerrada (fim da sessão, da participação ou saída), quando:
  - não sobra evento esperando envio;
  - não sobra print esperando, porque saiu ou venceu.
- Nesse momento, o cliente apaga os eventos confirmados e as linhas dos prints já resolvidos. A apagada usa `secure_delete`, e o WAL é esvaziado em seguida (`wal_checkpoint(TRUNCATE)`), para o conteúdo não ficar no arquivo.
- Ficam:
  - o registro da conexão encerrada, sem dados de evento, para o cliente continuar mostrando "encerrada" depois de reiniciar;
  - os eventos que a API recusou em definitivo, preservados como já são hoje, porque a RNF-27 só autoriza apagar depois da confirmação.

**Reinício sem rede (`PT-PD-06` rede, RF-22, P-04):**
- A cada heartbeat aceito, o cliente grava junto do contexto da conexão:
  - o último horário da API;
  - se a coleta estava autorizada.
- Ao reabrir sem conseguir falar com a API, o cliente retoma a coleta só se tudo isto valer:
  - a conexão não terminou;
  - a coleta estava autorizada no último heartbeat;
  - o relógio do computador (UTC) não está atrás do último horário da API gravado, com 5 s de tolerância;
  - o relógio do computador está antes do horário-limite gravado.
- Na retomada sem rede:
  - o horário dos eventos vem do relógio do computador;
  - a coleta para no horário-limite gravado;
  - os eventos saem sem HMAC, com a sequência contínua;
  - quando a rede volta, o heartbeat entrega uma chave nova a partir da próxima sequência, e a API registra `client_restarted_offline` (`015-P-02`).
- Com o relógio atrás do último horário da API, o cliente não retoma. Fica esperando a rede, como hoje.

**CT-100 (`PT-PD-10`):** testes para as duas direções.
- Prazo estendido sem rede: o cliente para no prazo antigo e retoma quando a rede volta.
- Prazo antecipado sem rede: o cliente coleta até o prazo antigo, e a API recusa o que ocorreu depois do fim.

### 7.2 Entrega 2 (opcional, D-03)

**Dois executáveis no mesmo pacote (P-05):**
- `argos-service.exe`: o serviço do Windows, na conta virtual `NT SERVICE\ArgosAgent`. Guarda o núcleo da T24 e da T25 (fila, chave HMAC, heartbeat, envio de eventos e prints) e o servidor do pipe. Usa só a crate `windows` (`Win32_System_Services`), sem dependência nova.
- `argos-client.exe`: a bandeja, as páginas locais, o login e o agente de tela, na conta do aluno. Lê a máquina e captura a tela, mas não guarda fila nem chave.

**Por que o agente de tela fica na conta do aluno:** um serviço roda fora da área de trabalho do aluno. Ele não consegue capturar a tela nem ler as janelas e o navegador dele.

**Pipe `\\.\pipe\argos-agent` (P-06):**
- **Mensagens:** JSON com o tamanho na frente, até 4 MB; o print vai em base64. São elas:
  - entrega do token do Keycloak;
  - ingresso, com a situação inicial lida pelo agente na conta do aluno;
  - estado para as páginas e a bandeja;
  - consulta do período autorizado, antes de cada leitura;
  - observação, com print ou sem;
  - saída da sessão.
- **Proteções:**
  - o serviço cria o pipe como primeira instância, com permissão só para o próprio serviço, o SYSTEM e o usuário interativo;
  - o serviço confere que o outro lado é o `argos-client.exe` instalado, pelo caminho do processo, na sessão ativa do console;
  - a bandeja confere que o servidor do pipe é o processo do serviço ARGOS.
- **Privacidade:** nenhuma mensagem do pipe vai para log.

**O que muda nas peças:**
- **Interface do núcleo:** a bandeja, as páginas e o monitor passam a usar uma interface com as oito operações que usam hoje do `Agent`. Uma implementação fala pelo pipe; a outra é o `Agent` no próprio processo, que continua para desenvolvimento e testes (P-10).
- **Token:** a bandeja manda o token do Keycloak pelo pipe ao fazer login e a cada renovação. O serviço o guarda só em memória.

**Presença (P-07):** o serviço só manda heartbeat enquanto o agente de tela está conectado e respondendo. Sem agente, por queda, encerramento, suspensão, logoff ou desligamento, a API vê a desconexão em 15 s e registra o par desconexão e retorno (RF-22, RNF-31, CT-104).

**Agente que para (P-08):**
- O agente manda um sinal de vida pelo pipe a cada segundo.
- O serviço considera o agente parado quando o pipe fecha, ou quando passam 3 s sem mensagem com o pipe aberto (processo suspenso ou travado). Em nenhum dos casos houve aviso de troca de sessão nem de desligamento.
- Nesse caso, e com a coleta autorizada, o serviço grava `client_tampering_detected` com `data` `{"reason": "screen_agent_stopped"}` e para o heartbeat.
- Se o agente volta a falar, por exemplo depois de a suspensão ser desfeita, o heartbeat volta e a API registra o retorno.
- No logoff e no desligamento não há alerta; vale só a desconexão.

**Premissa do laboratório (D-02):** o ambiente de implantação dos laboratórios impede o usuário comum de encerrar o cliente e de usar ferramentas que o suspendam, leiam a memória dele ou injetem código nele. O cliente não aplica bloqueio próprio no processo do aluno. O que o cliente garante:
- a chave HMAC e a fila ficam só no serviço, em outra conta, que o aluno não alcança (RN-B, CA-05);
- encerrar, suspender, travar ou fechar o agente por mensagem vira alerta e desconexão (P-07, P-08), mesmo se o ambiente falhar.

**Se o laboratório não der essa garantia (V-04):** as medidas estudadas ficam registradas.
- DACL restrita no processo e nas threads.
- Entrada OWNER RIGHTS (`S-1-3-4`), para o dono não reescrever a DACL.
- Só DLLs assinadas pela Microsoft.
- `WM_QUIT` e `WM_CLOSE` externos ignorados.

Se essas medidas não bastarem, a reserva é abrir o agente como SYSTEM, por um serviço LocalSystem. Isso exige mudar a `PT-PD-06`.

### 7.3 Entrega 3

**Conteúdo do MSI:**
- Por máquina (`perMachine`). Uma versão nova substitui a anterior; versão mais antiga não instala por cima.
- `C:\Program Files\ARGOS\` com `argos-client.exe` e `argos-update.exe`. O usuário comum só lê e executa (CT-090).
- **Início no login:** `HKLM\Software\Microsoft\Windows\CurrentVersion\Run` abre o `argos-client.exe` no login de qualquer usuário (CT-020, RF-16).
- **Configuração de produção (P-12, P-16):** `HKLM\SOFTWARE\Argos`, com `ApiBaseUrl`, `KeycloakIssuer` e `Version`, a versão instalada, gravados das propriedades `API_URL` e `KEYCLOAK_ISSUER` (`msiexec /i argos.msi API_URL=... KEYCLOAK_ISSUER=...`). Sem as duas, a instalação para com uma mensagem. `UPDATE_URL` é opcional e troca o endereço do arquivo de versão, por exemplo por um espelho do laboratório.
- **Fila (P-17):** `%LOCALAPPDATA%\Argos`, na conta de cada aluno.
- **Atualização (D-04):** pasta `C:\ProgramData\Argos\Atualizacoes`, só para o SYSTEM e os administradores, e a tarefa agendada `\ARGOS\Atualizar`. O próprio `argos-update.exe`, chamado pelo MSI como SYSTEM, prepara a pasta e registra a tarefa (`--instalar-tarefa`); na desinstalação, apaga as duas (`--remover`) (P-26).
- **Desinstalação (P-13, ajustada pela P-21):** remove o programa, a entrada de início, a configuração, a tarefa e `C:\ProgramData\Argos`. As filas ficam nos perfis dos alunos, que o MSI não alcança; a limpeza da entrega 1 já as esvazia depois de cada prova.

**Modo instalado e modo de desenvolvimento (P-16):**
- Com `HKLM\SOFTWARE\Argos` presente, o cliente está instalado. Ele lê só o registro e ignora `ARGOS_API_BASE_URL`, `ARGOS_KEYCLOAK_ISSUER`, `ARGOS_EVIDENCE_BASE_URL` e `ARGOS_STATE_DIR`: o aluno poderia criar essas variáveis para apontar o cliente para uma API falsa.
- Sem a chave, vale o modo de desenvolvimento de hoje, com as variáveis de ambiente.

**Atualização automática (D-04):**
- **Release (P-18):**
  - um workflow roda quando a release `vX.Y.Z` é publicada no GitHub e confere que a tag é a versão do workspace;
  - ele compila, gera o MSI e o arquivo de versão `argos-update.json`, com `version`, `msi_url`, `sha256` e `size`;
  - assina o arquivo com ECDSA P-256 e anexa o MSI, o arquivo e a assinatura (`argos-update.json.sig`) à release;
  - a chave privada fica num segredo do GitHub (`ARGOS_UPDATE_SIGNING_KEY`), criado pelo Murilo; a pública vai no código.
- **Onde procurar:** `https://github.com/Argos-Exam-Monitor-System/argos-client/releases/latest/download/argos-update.json` e a assinatura ao lado, ou o `UPDATE_URL` do MSI.
- **Conferência (P-19), igual no cliente e no atualizador:**
  - assinatura válida com a chave pública embutida;
  - `version` maior que a instalada: a do próprio executável, no cliente, e a do valor `Version` do registro, no atualizador;
  - `msi_url` em `https`;
  - depois do download, tamanho e SHA-256 iguais aos do arquivo de versão.

  Qualquer falha descarta a atualização.
- **No login, o cliente (`argos-client.exe`, na conta do aluno):**
  - procura a versão nova antes de liberar o ingresso;
  - com atualização pendente, a página do código diz "O ARGOS está sendo atualizado. Aguarde alguns instantes." e não deixa entrar numa sessão;
  - se não conseguir procurar (sem rede, GitHub fora), libera o ingresso (P-20): uma falha do GitHub não pode impedir uma prova;
  - libera também quando o atualizador avisa, pelo valor `UpdateNotInstalled` em `HKLM\SOFTWARE\Argos`, que terminou a volta sem instalar; sem o aviso, libera 10 minutos depois de achar a versão nova (P-23);
  - uma prova já em andamento, como no retorno depois de um reinício (RF-22), nunca é bloqueada nem interrompida;
  - enquanto monitora, mantém aberto o objeto `Local\ArgosMonitoring`, para o atualizador saber que há prova em andamento. Se ao abrir há uma prova deste usuário do Windows que pode voltar, o objeto fica aberto desde a abertura (P-24).
- **No login, o atualizador (`argos-update.exe`, SYSTEM, tarefa `\ARGOS\Atualizar` com gatilho no logon de qualquer usuário, P-22):**
  1. apaga o aviso `UpdateNotInstalled` da volta anterior e confere a pasta `C:\ProgramData\Argos\Atualizacoes` (P-25);
  2. procura e confere a versão nova, como o cliente, comparando com o `Version` do registro;
  3. se alguma sessão do Windows tem o `ArgosMonitoring` aberto, não baixa nem instala;
  4. baixa o MSI para a pasta e confere tamanho e SHA-256; confere de novo a prova em andamento, que pode ter começado durante o download;
  5. fecha o `argos-client.exe` instalado em todas as sessões e roda `msiexec /i ... /qn /norestart`, sem o Restart Manager. Se outra instalação está em andamento (`1618`), tenta de novo até 3 vezes, a cada 20 s (P-27);
  6. reabre o cliente em cada sessão com usuário em que ele não está aberto, como o usuário dela (P-27);
  7. sem instalar a versão nova, grava `UpdateNotInstalled` e tenta de novo no próximo login (P-23);
  8. registra só versões, códigos e motivos, num log na mesma pasta.

  Uma volta por vez na máquina, mesmo com vários logins juntos.

  O próprio `argos-update.exe` está em uso durante a instalação. O Windows Installer troca esse arquivo no próximo reinício, e o código `3010` conta como sucesso. Como o atualizador compara com o `Version` do registro, que o MSI grava na hora, ele não instala de novo a mesma versão.
- Se o MSI falhar, o Windows Installer volta à versão anterior, e o cliente antigo é reaberto.

**Ferramenta (P-14):**
- WiX Toolset 7.0.1, com versão fixa, instalado no job do CI como ferramenta do .NET. A licença do WiX (OSMF EULA) cobra taxa só de uso com receita (L-07).
- O CI gera o MSI em cada PR e o publica como artefato; a release usa o mesmo projeto.
- A instalação de verdade precisa de administrador e de uma máquina de teste: fica com o Murilo.

### 7.4 Entrega 4

**Roteiro de medição (P-15):**
- Script em PowerShell (`tests/t32/medir-recursos.ps1`), só com contadores do próprio Windows (`Get-Counter`).
- Amostra a cada 5 s:
  - a CPU dos dois processos do cliente, dividida pelo número de núcleos;
  - a memória privada dos dois.
- Grava só números, num CSV fora do repositório, e imprime as médias e os picos.

**LOAD-005 e LOAD-006:**
- LOAD-005: uma sessão de 1 hora, monitorando, com uso normal do computador.
- LOAD-006: Chrome e Edge abertos, com abas, medidos por 10 min sem o cliente e 10 min com ele. Mede a CPU e a memória dos navegadores e do cliente.

As medições rodam numa máquina parecida com a do laboratório, pelo Murilo. Os números vão para esta spec.

### 7.5 Dados e privacidade

- O token do Keycloak vai da bandeja ao serviço pelo pipe e fica só em memória nos dois. A chave HMAC fica só no serviço.
- Observações, prints e endereços passam pelo pipe e nunca vão para log.
- A medição grava só números de CPU e memória.
- O cliente e o atualizador só baixam o arquivo de versão, a assinatura e o MSI. O GitHub vê o pedido, com o endereço IP do laboratório, e nada do aluno. O log do atualizador guarda só versões, códigos e motivos. O aviso `UpdateNotInstalled` guarda só a versão.

## 8. Critérios de aceitação

- **CA-01** (E1). "Sair da sessão" com rede: os pendentes saem, a API encerra a participação (`participant_left`, sem alerta de desconexão), e o cliente para e mostra "encerrada". Sem rede: o monitoramento continua.
- **CA-02** (E1). Depois do fim e da confirmação, não sobra evento confirmado nem imagem na fila. Também não sobra o conteúdo deles no arquivo nem no WAL. O que a API não confirmou continua lá.
- **CA-03** (E1). Reinício sem rede durante o período autorizado:
  - a coleta volta;
  - os eventos saem sem HMAC e com a sequência contínua;
  - a coleta para no horário-limite gravado;
  - na volta da rede, tudo é aceito e a API registra `client_restarted_offline`.

  Com o relógio atrás do último horário da API, a coleta não volta.
- **CA-04** (E1). CT-100 nas duas direções, como em 7.1.
- **CA-05** (E2, opcional). A chave HMAC e a fila não existem no processo do aluno. O processo do serviço não pode ser encerrado, suspenso, lido, depurado nem receber código de usuário comum.
- **CA-06** (E2, opcional). O cliente não aplica bloqueio próprio no processo do aluno (D-02). Sem a política do laboratório, uma conta comum tenta encerrar o agente de tela pelo Gerenciador de Tarefas, pelo `taskkill /f` ou pelo `Stop-Process -Force`, suspendê-lo pelo Process Explorer ou fechá-lo com `WM_QUIT`. Em todos os casos:
  - o serviço continua rodando;
  - o alerta `screen_agent_stopped` chega à API em segundos;
  - a API mostra a desconexão.

  É a parte de sinalização de CT-050, CT-101, CT-102, CT-103 e CT-088. A parte "operação negada" vem do ambiente do laboratório e é conferida numa máquina configurada como a do laboratório.
- **CA-07** (E2, opcional). Com logoff ou desligamento, não há alerta: só a desconexão, e o retorno automático no próximo login (CT-104).
- **CA-08** (E3). O MSI instala como administrador, com `API_URL` e `KEYCLOAK_ISSUER`; o aluno usa sem administrador. O cliente abre no login (CT-020), e os arquivos da instalação não podem ser trocados por usuário comum (CT-090, NFR-33). Com o cliente instalado, uma variável de ambiente não troca a API.
- **CA-09** (E3). Reinício real do computador durante a sessão: o cliente volta sozinho, sem novo código nem aprovação, e sem falso alerta de lacuna (CT-031).
- **CA-12** (E3). Com uma release nova assinada, no login o ingresso fica bloqueado até o atualizador instalar e reabrir o cliente na versão nova. Nada é instalado com assinatura inválida, versão igual ou menor, `msi_url` sem `https`, ou MSI com tamanho ou SHA-256 diferente. Com prova em andamento, não instala.
- **CA-13** (E3). A desinstalação remove o programa, a entrada de início, a configuração, a tarefa e `C:\ProgramData\Argos`.
- **CA-10** (E4). LOAD-005 com média de até 2% de CPU e 150 MB, e LOAD-006 medido com e sem o cliente. Os números ficam registrados.
- **CA-11.** Formatação, clippy e testes verdes no CI em cada entrega; na 3, o MSI também é gerado no CI.

## 9. Estratégia de testes

| Caso | Como é verificado | Quem roda |
| --- | --- | --- |
| CA-01, CT-079 | Teste do agente com o `argos-mock` (`leave` com `200`, `409` e sem rede); teste da página e do menu; ensaio contra a API real (`participant_left`) | Eu |
| CA-02, NFR-27 | Teste da fila: o que é apagado e o que fica; busca de um marcador sintético no arquivo e no WAL depois da limpeza | Eu |
| CA-03, CT-031 (lógica) | Teste do agente com relógio controlado e reinício do processo com o `argos-mock` fora; ensaio contra a API real com o proxy parado (`client_restarted_offline`) | Eu |
| CA-04, CT-100 | Teste do agente com o prazo estendido e antecipado durante a queda | Eu |
| CA-05, CA-06, CA-07 (entrega 2, opcional) | Testes do protocolo do pipe e do sinal de vida, inclusive o silêncio com o pipe aberto. Ensaio com o serviço no modo console, encerrando e suspendendo o agente. Os ataques com o Gerenciador de Tarefas, `taskkill`, `Stop-Process` e Process Explorer vão numa conta comum, com o MSI instalado | Eu; os ataques numa conta comum, o Murilo |
| CA-08 (configuração) | Testes do modo instalado e do de desenvolvimento, com o registro simulado e uma variável de ambiente tentando trocar a API | Eu |
| CA-08, CA-13 (pacote) | Conferência das tabelas do MSI gerado no CI, sem instalar: arquivos, entrada de início, registro, propriedades obrigatórias, tarefa, atualização e remoção | Eu |
| CA-12 (conferência) | Testes do arquivo de versão (assinatura, versão, `https`, tamanho e hash), do bloqueio do ingresso e do atualizador contra um servidor local com chave de teste, com a instalação simulada | Eu |
| CA-08, CA-09, CA-12, CA-13, CT-020, CT-090, CT-104 | Máquina de teste com o MSI: instalação, login de conta comum, troca de arquivo, logoff e reboot durante a sessão, atualização por uma release de teste e desinstalação | O Murilo |
| CA-10 | Roteiro de medição | O Murilo |
| CA-11 | CI | Eu |

## 10. Plano de implementação

Cada entrega termina com os testes, o registro nesta spec e um PR para `develop` quando o Murilo pedir, mencionando a #15, sem assinatura minha.

1. **Entrega 1:** contexto com o último horário da API; retomada sem rede; limpeza; saída na bandeja e na página; testes; ensaio contra a API real.
2. **Entrega 2 (opcional, D-03):**
   - interface do núcleo e as duas implementações;
   - protocolo do pipe;
   - `argos-service.exe` com o laço do serviço do Windows e o modo console para testes;
   - sinal de vida do agente;
   - presença e alerta do agente;
   - testes e ensaio.
3. **Entrega 3:**
   - modo instalado, com a configuração em `HKLM` e a fila em `%LOCALAPPDATA%`;
   - arquivo de versão e sua conferência, comuns ao cliente e ao atualizador;
   - procura de atualização no cliente e bloqueio do ingresso;
   - `argos-update.exe`;
   - projeto WiX, com a tarefa e as permissões;
   - geração do MSI no CI e workflow de release;
   - roteiro de instalação para a máquina de teste, com os requisitos do ambiente do laboratório (D-02).
4. **Entrega 4:** roteiro de medição e registro dos números.

Ao fim de cada entrega, as decisões que afetam outros repositórios vão para `argos-infra/docs/project` em PR próprio.

## 11. Decisões e propostas

### Decisão já tomada

| Id | Decisão |
| --- | --- |
| D-01 | A T32 sai em quatro entregas, nesta ordem: saída, limpeza e reinício sem rede; serviço e agente de tela; MSI; medições. Decidido pelo Murilo em 09/12/2026 |
| D-02 | O bloqueio contra o usuário comum encerrar o cliente vem do ambiente de implantação dos laboratórios, não do cliente. O cliente cuida das quedas: serviço em outra conta com a chave e a fila, sinal de vida do agente, alerta, desconexão e retomada (P-07, P-08). Decidido pelo Murilo em 09/12/2026 |
| D-03 | A divisão em serviço ARGOS e agente de tela (entrega 2) fica opcional. O cliente segue num processo só, na conta do aluno, e o MSI instala esse processo, sem serviço. Reabrir o cliente quando ele for encerrado fica para quando a divisão for feita. Decidido pelo Murilo em 09/12/2026 |
| D-04 | O cliente ganha atualização automática. Um executável separado, `argos-update.exe`, rodado como SYSTEM por uma tarefa agendada criada pelo MSI, baixa a versão nova das GitHub Releases do argos-client e instala. A procura acontece assim que o aluno entra no Windows, e o cliente só deixa entrar numa sessão se não houver atualização pendente. Decidido pelo Murilo em 09/12/2026 |

### Propostas

| Id | Assunto | Recomendado | Alternativa |
| --- | --- | --- | --- |
| P-01 | Confirmação do "Sair da sessão" | Página local, como as demais (`CLI-C1`). Testável como as outras páginas e mostra o resultado: saída feita, ou sem rede e monitoramento seguindo | Caixa de diálogo do Windows |
| P-02 | Pendências na saída | Os eventos precisam zerar antes do `leave`. Os prints pendentes continuam saindo depois, dentro do prazo do token, sem segurar a saída | Esperar também os prints |
| P-03 | Limpeza | Apagar os eventos confirmados e os prints resolvidos da conexão encerrada, com `secure_delete` e o WAL esvaziado. Manter o registro da conexão e os eventos recusados | Apagar o arquivo inteiro da fila |
| P-04 | Horário depois de reinício sem rede | Usar o relógio do computador, com as condições de 7.1. Premissa: pelo padrão do Windows, só administradores e `LOCAL SERVICE` têm o direito "Alterar a hora do sistema", então o aluno sem administrador não muda o relógio (a troca de fuso não altera o UTC). A premissa precisa ser confirmada na política do laboratório | Manter a barreira de hoje: sem rede depois do reinício, não coleta até o primeiro heartbeat (diverge da `PT-PD-06` rede) |
| P-05 | Forma do serviço (entrega 2) | Dois executáveis no mesmo pacote, com o serviço feito só com a crate `windows` | Um executável com `--servico`; ou a crate `windows-service`, que seria dependência nova |
| P-06 | Pipe (entrega 2) | Mensagens JSON com tamanho na frente, até 4 MB. Pipe criado pelo serviço como primeira instância e com permissão restrita. Conferência dos dois lados: caminho do `argos-client.exe` instalado e processo do serviço ARGOS | Só a permissão do pipe, sem conferir os processos |
| P-07 | Presença (entrega 2) | Heartbeat só com o agente de tela conectado: sem agente, a API mostra desconectado em 15 s | O serviço mantém o heartbeat e só grava alerta quando o agente cai |
| P-08 | Alerta do agente que parou (entrega 2) | `client_tampering_detected` com `reason` `screen_agent_stopped`, quando o pipe fecha ou fica 3 s sem sinal de vida, só fora de logoff e desligamento e com a coleta autorizada. O `reason` novo vai para o contrato num PR de `docs/project` | Sem alerta próprio: só a desconexão |
| P-09 | Proteção do processo do aluno | Substituída pela D-02 | — |
| P-10 | Modo de desenvolvimento | Manter o processo único de hoje com `ARGOS_STATE_DIR`, para desenvolver e testar sem instalar. O cliente instalado usa sempre o serviço | Exigir o serviço também no desenvolvimento |
| P-11 | Reinício do serviço (entrega 2) | Recuperação do Windows: reinicia o serviço na falha, em até 3 tentativas, com 5 s de espera | Sem recuperação automática |
| P-12 | Configuração de produção | Endereços da API e do Keycloak em `HKLM\SOFTWARE\Argos`, pelas propriedades do MSI. As variáveis de ambiente valem só no modo de desenvolvimento | Arquivo de configuração em `ProgramData` |
| P-13 | Desinstalação | Remove a pasta `C:\ProgramData\Argos` com a fila (RNF-27). Ajustada pela P-21 | Manter a fila depois de desinstalar |
| P-14 | Ferramenta do MSI | WiX Toolset com versão fixa, instalado no job do CI, que gera e publica o MSI | `cargo-wix` |
| P-15 | Medição | Contadores do Windows por PowerShell, a cada 5 s, os dois processos somados. LOAD-006 com 10 min sem e 10 min com o cliente | Ferramenta externa de perfil |
| P-16 | Modo instalado | Com `HKLM\SOFTWARE\Argos` presente, o cliente lê só o registro e ignora as variáveis de ambiente, que o aluno poderia criar para apontar o cliente para uma API falsa | As variáveis valem sempre, por cima do registro |
| P-17 | Fila sem o serviço | `%LOCALAPPDATA%\Argos`, no perfil de cada aluno, que outro aluno do mesmo PC não abre | `C:\ProgramData\Argos` com uma pasta por aluno: um aluno pode criar antes a pasta de outro, com permissão aberta, e ler a fila dele |
| P-18 | Release e assinatura | Workflow na release publicada; arquivo de versão assinado com ECDSA P-256, com a crate `p256` que o cliente já usa na blacklist; chave privada num segredo do GitHub | Assinatura Authenticode do MSI, que exige certificado (L-04) |
| P-19 | Conferência da atualização | Assinatura, versão maior que a instalada, `https`, tamanho e SHA-256, no cliente e no atualizador | — |
| P-20 | Falha ao procurar atualização | Libera o ingresso: uma falha do GitHub ou da rede não pode impedir uma prova. O atualizador tenta de novo no próximo login | Bloquear o ingresso até conseguir procurar |
| P-21 | Desinstalação sem o serviço | Remove o programa, a entrada de início, a configuração, a tarefa e `C:\ProgramData\Argos`. As filas dos perfis ficam, já esvaziadas pela limpeza depois de cada prova | — |
| P-22 | Quando instalar | No login, só sem prova em andamento em nenhuma sessão, pelo objeto `ArgosMonitoring` de cada sessão. Fecha e reabre o cliente das sessões abertas | Instalar só sem ninguém logado |
| P-23 | Quando a trava do ingresso cai sem a instalação | O atualizador grava `UpdateNotInstalled` em `HKLM\SOFTWARE\Argos` quando termina a volta sem instalar (prova em outra sessão, falha de rede, de download ou de instalação, pasta sem proteção) e apaga o valor ao começar a volta seguinte. Com o valor, o cliente libera o ingresso na hora. Sem ele, a trava cai 10 minutos depois de o cliente achar a versão nova, para o caso de o atualizador nem rodar. O aluno não escreve em `HKLM`, então não forja o aviso | Só o limite de tempo, que travaria todo login por 10 minutos enquanto a instalação falhar; ou travar até instalar, que deixa um atualizador com defeito impedir as provas |
| P-24 | Prova que pode voltar depois de reinício | O cliente mantém o `ArgosMonitoring` desde a abertura quando há prova deste usuário do Windows que pode voltar (as condições de 7.1, com ou sem rede), até fechar. Num reinício com rede, o aluno ainda precisa entrar de novo, e sem isso o atualizador poderia instalar nesse intervalo | Sinal só durante a coleta |
| P-25 | Pasta de atualização | O SYSTEM grava numa pasta dentro de `C:\ProgramData`, onde um usuário comum cria pastas. A pasta nasce com permissão protegida, só SYSTEM e Administradores. Em cada volta, o atualizador abre a pasta sem seguir atalhos, confere que é uma pasta de verdade, com dono SYSTEM ou Administradores, e grava de novo a permissão. Se não conferir, nada é baixado; na primeira instalação, o MSI falha | Confiar na permissão gravada pelo MSI: um aluno que criasse a pasta antes, ou um atalho no lugar dela, trocaria o MSI entre a conferência e a instalação, que roda como SYSTEM |
| P-26 | Registro da tarefa | O atualizador registra a tarefa pelo `schtasks /Create /XML`: logon de qualquer usuário, SYSTEM, roda também na bateria, não abre uma segunda volta enquanto a primeira roda e para em 1 h. Numa atualização, registrar de novo não derruba a instalação | `schtasks /SC ONLOGON` direto no MSI, que não roda na bateria |
| P-27 | Instalação | `msiexec` sem o Restart Manager (`MSIRESTARTMANAGERCONTROL=Disable`), porque os clientes já foram fechados e o atualizador em uso é trocado no reinício (`3010`). Até 3 tentativas com `1618`. Depois, o cliente é aberto em cada sessão com usuário em que não está aberto, e não só onde foi fechado | Restart Manager, que poderia tentar fechar o próprio atualizador |

### Divergências registradas

| Id | Divergência | Encaminhamento |
| --- | --- | --- |
| V-01 | O LOAD-006 e a issue falam em medir o "painel" lateral de IA, que saiu do escopo pela `CLI-009-D-02` | Medir só a leitura de endereço |
| V-02 | A `PT-PD-06` (rede) diz que os eventos seguem depois de reinício sem rede. A P-04 da SPEC-012 deixou essa retomada bloqueada até existir um jeito seguro de saber a hora | P-04 desta spec, registrada em `docs/project` |
| V-03 | O plano de testes marca CT-079 e CT-100 como "Pendente de decisão" (PD-05 e PD-10), mas as decisões `PT-PD-05` e `PT-PD-10` já existem | Seguir as decisões; o texto do plano é revisado em `docs/project` |
| V-04 | A RNF-18 pede que o cliente impeça o usuário comum de encerrar, suspender, ler a memória e injetar código. A `PT-PD-06` previu DACL no processo do agente de tela. Pela D-02, esse bloqueio vem do ambiente do laboratório | Registrar em `docs/project` a premissa como requisito do ambiente do laboratório, no lugar da DACL do agente de tela |
| V-05 | A CT-104 espera ver a ausência em 15 s, mas com o serviço vivo o heartbeat continuaria depois do logoff | P-07 |
| V-06 | A atualização automática estava fora do escopo desta spec e não aparece nos requisitos nem na issue | D-04, registrada em `docs/project` como acréscimo de escopo |
| V-07 | Sem a entrega 2, a `PT-PD-06` (arquitetura) e a `0312-MSI` (serviço que inicia com o Windows e dados em `ProgramData` só para o serviço) não são atendidas. A chave HMAC continua só em memória (RNF-21, CT-089), mas no processo do aluno | D-03, registrada em `docs/project` |
| V-08 | A `PT-PD-06` (arquitetura) diz que o cliente roda sem privilégios de administrador; o atualizador roda como SYSTEM | D-04. O atualizador não lê nada do aluno e só instala MSI assinado (P-19) |

### Reflexos em outros repositórios

- **argos-infra/docs/project**, em PR próprio com a revisão do Murilo:
  - o `reason` `screen_agent_stopped`;
  - a regra da hora depois de reinício sem rede (P-04);
  - a presença ligada ao agente (P-07);
  - a premissa do laboratório: o ambiente impede o usuário comum de encerrar o cliente (D-02, V-04);
  - a limpeza (P-03);
  - os detalhes da saída (P-01, P-02);
  - o texto de CT-079 e CT-100 no plano de testes;
  - a D-03, que deixa a entrega 2 opcional e altera a `PT-PD-06` e a `0312-MSI`;
  - a D-04, a atualização automática, e o modo instalado (P-16, P-17);
  - a liberação do ingresso quando o atualizador não instala (P-23), que detalha a P-20.

  O `screen_agent_stopped` e a presença ligada ao agente (P-07, P-08) só valem se a entrega 2 for feita.
- **argos-backend:** nenhuma mudança prevista. A rota de saída e o aceite de eventos sem HMAC já existem.

### Limitações conhecidas

- **L-01.** Se o ambiente do laboratório falhar, o aluno consegue encerrar, suspender, ler a memória e injetar código no cliente (D-02).
  - Sem a entrega 2 (D-03), isso inclui ler a chave HMAC, com a qual consegue assinar eventos falsos, e mexer na própria fila. Encerrar e suspender aparecem só como desconexão em 15 s.
  - Com a entrega 2:
    - ele não pega a chave HMAC nem mexe na fila, que ficam no serviço;
    - encerrar, suspender ou travar o agente vira alerta e desconexão;
    - um código injetado no agente, porém, pode mandar observações falsas ao serviço ou esconder as verdadeiras, sem alerta.
- **L-02.** Mudar o relógio na BIOS antes de um reinício sem rede não é detectado pela P-04. Exige acesso físico ao firmware.
- **L-03.** Com a entrega 2, o serviço atende só o agente da sessão ativa do console. Troca rápida de usuário fica fora (`CLI-009-D-06`).
- **L-04.** O MSI e os executáveis não são assinados digitalmente. O administrador vê o aviso do Windows ao instalar.
- **L-05.** A instalação, o reboot e os ataques numa conta comum só são verificados numa máquina de teste, pelo Murilo.
- **L-06.** Eventos recusados em definitivo, por exemplo de uma conexão substituída, ficam na fila: a RNF-27 só autoriza apagar depois da confirmação.
- **L-07.** O WiX 7 é distribuído sob a OSMF EULA, que cobra taxa de quem tem receita com o projeto. O ARGOS é acadêmico e sem receita; se isso mudar, a taxa passa a valer.
- **L-08.** A atualização confia na chave de assinatura guardada no segredo do repositório: quem administra o repositório pode publicar uma versão que os laboratórios instalam.
- **L-09.** Num laboratório que apaga o perfil a cada reinício (programas do tipo Deep Freeze), a fila de quem reiniciar sem rede se perde.
- **L-10.** Até a primeira release com o arquivo de versão assinado, o cliente não encontra atualização e libera o ingresso.
- **L-11.** Um aluno pode criar o objeto `ArgosMonitoring` na própria sessão. O atualizador adia a instalação, grava o aviso, e o cliente libera o ingresso (P-23): o aluno segue com a versão antiga até um login sem o objeto.
- **L-12.** Numa rede em que só as contas dos usuários passam pelo proxy, o SYSTEM pode não alcançar o GitHub. O ingresso é liberado pelo aviso, mas a atualização não acontece. Nesse caso, use um espelho na rede do laboratório (`UPDATE_URL`).
- **L-13.** Uma `C:\ProgramData\Argos` criada por outra conta antes da instalação faz a instalação falhar, e uma criada depois desliga a atualização (P-25), até o administrador apagar a pasta.
- **L-14.** Depois de instalar, o `argos-update.exe` antigo segue no lugar até o próximo reinício (`3010`). O cliente já é o novo.
- **L-15.** A desinstalação apaga a tarefa, mas a pasta vazia `\ARGOS` fica no Agendador de Tarefas.

## 12. Registro de implementação e validação

### 12.1 Entrega 1: o que foi feito

Branch `feat/saida-limpeza-e-reinicio-offline`, a partir do `develop` a7082b7.

- **Núcleo** (`agent/engine.rs`, `agent/store.rs`, `agent/api.rs`):
  - o contexto da conexão grava o horário da API, a autorização do último heartbeat, o usuário do Windows do ingresso e as chaves públicas da blacklist. Contextos gravados antes abrem normalmente e não retomam;
  - `Agent::resume_offline`, `Agent::leave` e `Agent::purge`, com `Queue::purge_ended`;
  - a fila abre com `secure_delete` e conta, por conexão, os eventos apagados pela limpeza;
  - o laço de envio roda a limpeza na volta em que não houve evento nem print a enviar.
- **Bandeja e páginas:** item "Sair da sessão", ativo só com a prova em andamento; página `/sair` com a confirmação e as mensagens de resultado.
- **Início do cliente** (`main.rs`): tenta a retomada sem rede com o usuário do Windows desta sessão (`argos_collectors::current_windows_user`).
- **`argos-mock`:** rota `POST /participations/{id}/leave` e horário do servidor ajustável.
- **`protocol_probe`:** comandos `leave`, `resume_offline` e `purge`.
- **Ensaio real:** `tests/t32/run_real_exit.py`.

Escolhas de implementação, dentro do que a spec decidiu:

| Id | Escolha | Por quê |
| --- | --- | --- |
| I-01 | "Sem conseguir falar com a API" é a consulta sem login às chaves públicas (`/.well-known/jwks.json`) falhar por rede. Com a API ao alcance, o cliente espera o login, como antes | Sem isso, todo reinício com rede geraria um `client_restarted_offline` falso |
| I-02 | A retomada só vale para o usuário do Windows do ingresso mais recente desta API | Outro aluno que entre no mesmo computador não herda a coleta |
| I-03 | As chaves públicas que conferiram a blacklist ficam gravadas com ela | Sem elas, a blacklist não confere sem rede, e só os sinais gerais virariam alerta. As chaves são públicas |
| I-04 | A retomada grava `monitoring_started` sem HMAC | O professor vê o reinício mesmo sem outro evento no período |
| I-05 | "Sair da sessão" espera os pendentes por até 20 s. Falha passageira (`429`, `5xx`) tenta de novo nesse prazo; falta de rede ou recusa param, e o monitoramento segue. O heartbeat espera durante o pedido de saída | A resposta de um heartbeat em andamento não desfaz a saída |
| I-06 | A conferência de linhas faltando (`queue_records_missing`) soma os eventos apagados pela limpeza | Uma conexão que volte a valer não gera falso alerta |
| I-07 | A limpeza também tira a blacklist gravada com a conexão | Só o registro da conexão precisa ficar |

### 12.2 Testes automáticos

- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` e `cargo test --workspace --locked`: 288 testes, todos passando; eram 266. `argos-rules` continua sem crate do Windows.
- Os 22 novos:
  - **fila (6):** a limpeza espera o fim e as pendências; mantém os eventos recusados e conta o que apagou; sobrescreve o conteúdo e esvazia o WAL; regras da retomada (autorização, relógio com 5 s de tolerância, horário-limite); contexto antigo; usuário do Windows;
  - **núcleo contra o `argos-mock`, com a rede cortada numa porta na frente dele (11, `tests/exit_and_offline.rs`):** saída com os pendentes antes; saída sem rede; `503` e `409` na saída; saída só com a prova em andamento; print depois da saída e limpeza; retomada sem rede, sem HMAC e com a sequência contínua; retomada só sem rede e para o mesmo usuário; relógio atrás do último horário da API; sem retomada sem autorização ou depois do fim; CT-100 nas duas direções;
  - **páginas e estado (5):** página de confirmação; `/sair` só com a prova em andamento; saída sem confirmação da API; coleta retomada mostra a prova e pede login; "Sair da sessão" só com a prova em andamento.

### 12.3 Ensaio contra a pilha real

`python tests/t32/run_real_exit.py` em 09/12/2026, rodado duas vezes; a segunda confere também cada print na API e no MinIO: cliente Windows nativo (`protocol_probe`), API, Keycloak, PostgreSQL, RabbitMQ, MinIO, Serviço de Evidências e nginx reais, num projeto Docker isolado. Backend `develop` 9286fe3, argos-evidence `develop` 92eda3c, infra b4791e8. Usuários do realm de desenvolvimento, prints sintéticos e usuário do Windows inventado. A rede cai num proxy local entre o cliente e a pilha.

| Caso | Resultado |
| --- | --- |
| CT-079, `PT-PD-05`: os 4 eventos pendentes chegam antes da saída; participação `ended`; `participant_left` registrado; coleta recusada depois | PASS |
| P-02, CA-04 da SPEC-013: o print do alerta sai depois da saída; a API o mostra `received`, com o id e o SHA-256 declarados pelo cliente; o JPEG baixado pela API, que o lê no MinIO, tem o mesmo SHA-256; a chave do objeto é `sessoes/{sessão}/{participação}/{evidência}.jpg` | PASS |
| NFR-27, P-03: a limpeza apaga 5 linhas, o WAL fica vazio e só o registro da conexão fica na fila | PASS |
| RN-C: saída sem rede falha como falta de rede, e o monitoramento continua; a participação segue aprovada | PASS |
| `PT-PD-06` rede, RF-22: reinício sem rede retoma a coleta; 4 eventos sem HMAC, um deles com print, e o primeiro assinado na sequência seguinte; a API registra um `client_restarted_offline` com `unsigned_events` 4, sem `event_chain_broken` | PASS |
| P-04, CA-04 da SPEC-013: o print capturado sem rede sai quando a rede volta; mesma conferência do print da saída (`received`, SHA-256 na API e no JPEG baixado, chave no MinIO) | PASS |
| CT-100, prazo estendido sem rede: para no prazo antigo e volta com a rede | PASS |
| CT-100, prazo antecipado sem rede: a API aceita o evento anterior ao fim e recusa o posterior | PASS |
| `PT-PD-05`: a saída voluntária não vira `participant_disconnected` | PASS |
| Nenhum token, chave ou senha sintética na fila, nos temporários ou na saída do cliente | PASS |

Mais a subida do ambiente: 11 PASS na segunda rodada (10 na primeira, sem a conferência dos prints), nenhuma falha. Ao fim, o ensaio parou os contêineres do projeto isolado e preservou os volumes. O relatório ficou fora do repositório.

Para ver se a entrega 1 quebrou alguma coisa nas evidências, o ensaio da T25 (`python tests/t25/run_real_evidence.py`) rodou de novo com este cliente, no mesmo dia e sobre a mesma pilha da sua última rodada. Deu o mesmo resultado: 11 PASS, nenhuma falha. Continuam BLOCKED, pelos mesmos motivos, a captura real da tela, que roda na máquina do Murilo, e as recusas 401 a 503, cobertas pelos testes com o `argos-mock`.

### 12.4 Falta verificar, com o Murilo

- Na bandeja de verdade: o item "Sair da sessão" fica cinza fora da prova e abre a confirmação durante ela; a página e as mensagens.
- Reinício real do computador sem rede: desligar a rede, reiniciar, abrir o cliente sem login e ver a coleta voltar; religar a rede e entrar de novo. Mexe na máquina, por isso fica com o Murilo. O reinício real com o MSI é a CA-09, da entrega 3.

### 12.5 Limitações da entrega 1

- O token do Keycloak só existe em memória. Depois de um reinício sem rede, os eventos esperam o aluno entrar de novo; até lá, a API vê a ausência.
- Rede lenta logo depois do reinício: se a primeira consulta à API falha, a coleta retoma sem HMAC e a API registra `client_restarted_offline`, mesmo que a rede volte segundos depois. O registro é verdadeiro, porque o computador reiniciou, mas pode aparecer em reinícios com rede lenta.
- Se o aluno gravar um evento enquanto o heartbeat pede a chave nova, a chave é descartada e pedida de novo no heartbeat seguinte, como na T24.
- Até a entrega 2, a fila fica na pasta de `ARGOS_STATE_DIR`, na conta do aluno, e tudo roda num processo só.

### 12.6 Entrega 3: o que foi feito

Branch `feat/instalador-msi`, a partir do `develop` afbc122, que integra a entrega 1 pelo PR #32. Implementação no commit a287fbe e no [PR #33](https://github.com/Argos-Exam-Monitor-System/argos-client/pull/33) para `develop`, relacionado à #15, sem fechar a issue.

- **Comum** (`argos-common/src/update.rs`):
  - versão `X.Y.Z`;
  - conferência do arquivo de versão: assinatura DER, versão, `https`, SHA-256 e tamanho;
  - nomes do registro e do sinal de prova, iguais para o cliente e o atualizador;
  - chave pública em `update_public_key.txt`, hoje `SEM-CHAVE` (L-10).
- **Cliente:**
  - `settings.rs`: modo instalado, pelo registro, e de desenvolvimento, pelo ambiente, com a fila em `%LOCALAPPDATA%\Argos` (P-16, P-17);
  - `update.rs`: procura no login e trava do ingresso, com o aviso do atualizador e o limite de 10 minutos (P-20, P-23);
  - `monitoring_flag.rs`: o `Local\ArgosMonitoring`, mantido pelo monitoramento e, com prova que pode voltar, desde a abertura (`Agent::has_resumable`, P-24);
  - página do código: mostra o aviso da atualização, e o envio do código responde `503` sem sair da página;
  - `main.rs`: sem janela de console no build de release; configuração pelo `settings`.
- **Atualizador** (`crates/argos-update`, `argos-update.exe`):
  - `fetch`: arquivo de versão, assinatura e MSI, com limites de tamanho e de tempo;
  - `flow`: a volta do login, sem nada do Windows (P-22, P-23, P-27);
  - `system`: sessões, processos, `msiexec`, registro, pasta protegida e tarefa (P-25, P-26);
  - `task` e `log`;
  - `main`: a volta, `--instalar-tarefa` e `--remover`.
- **Instalador** (`installer/`): `argos.wxs`, `build-msi.ps1` (gera) e `check-msi.ps1` (confere as tabelas sem instalar).
- **CI:** job `MSI` no `ci.yml`, que gera, confere e guarda o MSI; `release.yml`, que gera o MSI e o arquivo de versão assinado na release publicada.
- **README:** instalação, atualização automática, criação da chave e publicação de uma versão.

### 12.7 Testes e conferências da entrega 3

- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` e `cargo test --workspace --locked`: 322 testes, todos passando; eram 288. `argos-rules` continua sem crate do Windows.
- Os 34 novos:
  - **arquivo de versão (7):** versão sem zero à esquerda; assinatura do `openssl` aceita, inclusive a de `s` alto; cada campo inválido recusado; versão igual ou menor não é atualização; tamanho e SHA-256 do MSI; chave inválida; endereço da assinatura;
  - **configuração (5):** instalado lê só o registro e ignora as variáveis de um aluno; instalação incompleta ou sem `https` recusada com o que corrigir; espelho do MSI; desenvolvimento igual ao de hoje; máquina real;
  - **trava do ingresso (5):** só versão nova recente trava; o aviso do atualizador libera na hora; o ingresso espera a procura, mas não para sempre; versão deste build; página do código e `POST` com versão pendente, e liberação quando a procura falha;
  - **sinal de prova (1):** o objeto existe só durante o monitoramento e é visto pelo nome `Session\{id}\ArgosMonitoring`, como o SYSTEM o procura. A prova que pode voltar entrou nos testes de retomada que já existiam;
  - **atualizador (16):** contra um servidor local com chave de teste, arquivo de versão assinado aceito e alterado, sem assinatura ou grande demais recusado; MSI com tamanho ou SHA-256 diferente apagado; `http` recusado quando instalado. Na volta, com a máquina falsa: instala e reabre; não instala versão igual ou menor; adia com prova antes e depois do download; falhas gravam o aviso e reabrem o cliente antigo; `1618` tenta de novo; sem instalação ou sem release, nada acontece; linha do log. Na máquina real: uma junção de pasta ou um arquivo no lugar da pasta são recusados, e a junção não é seguida; leitura das sessões e do registro sem falhar. Tarefa: XML e UTF-16 com BOM. Log: uma linha por volta e troca do arquivo grande.
- **Assinatura da release:** o trecho do `release.yml` rodou nesta máquina com uma chave descartável. O `openssl` conferiu a assinatura, o `argos-common` aceitou o arquivo de versão e recusou uma cópia alterada, e a chave temporária foi apagada pelo próprio trecho.
- **Conferência do MSI:** o `check-msi.ps1` rodou contra um MSI sintético, montado pela API do Windows Installer com as tabelas que o WiX deve gerar. Passou nas 23 conferências, e numa cópia sem a entrada de início acusou a falha e saiu com erro.
- **Build de release:** `cargo build --release --locked -p argos-client -p argos-update`, os dois executáveis que entram no MSI, sem aviso.
- **Limite da primeira rodada local:** o MSI de verdade não havia sido gerado; esta máquina não tem o SDK do .NET. O pacote real foi gerado posteriormente no CI e conferido também localmente, como registrado em 12.9. A instalação real continua pendente.

### 12.8 Falta verificar na entrega 3, com o Murilo

- Criar a chave de assinatura e o segredo, como no README, e fazer commit da chave pública.
- Na máquina de teste, com o MSI:
  - instalação com e sem `API_URL` e `KEYCLOAK_ISSUER` (CA-08);
  - login de uma conta comum: o cliente abre (CT-020); a conta não troca arquivos em `Program Files\ARGOS` (CT-090); uma variável `ARGOS_API_BASE_URL` não troca a API;
  - reinício durante a sessão (CA-09, CT-031) e logoff (CT-104);
  - atualização (CA-12): com uma release de teste, ou um espelho em `UPDATE_URL`, o ingresso trava, o cliente fecha e volta na versão nova, e o log registra; com prova em andamento, não instala;
  - desinstalação (CA-13).

### 12.9 Revisão para publicação do PR (09/12/2026)

- Escopo: entrega 3 da #15; alterações de infra e dashboard preservadas fora deste repositório. O `argos-logo-kit.zip` local não é usado pelo instalador e não entra no commit.
- `git fetch origin` e comparação de `HEAD` com `origin/develop`: base afbc122, sem commits divergentes na abertura da revisão; PR #32 confirmado como integrado.
- `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings` e `cargo test --workspace --locked`: PASS, 322 testes sem falhas. Depois da restauração dos padrões locais, formatação, clippy e os cinco testes de configuração foram conferidos novamente: PASS.
- Parser do PowerShell nos scripts `installer/*.ps1`, leitura do `argos.wxs` como XML e `git diff --check`: PASS.
- [CI do commit a287fbe](https://github.com/Argos-Exam-Monitor-System/argos-client/actions/runs/48455556863): job `MSI` PASS, pacote real de versão 0.1.0 publicado no artefato `msi`. O artefato foi baixado para `target/ci-msi` e `installer/check-msi.ps1 -Msi target/ci-msi/argos-client.msi -Version 0.1.0` passou nas 23 conferências sem instalar. SHA-256: `e56a2aaf6b3938c2562ba08e9b87db2177b3854089f25b46dd339c02871ae4c7`. O job `Windows` passou em formatação, clippy, 322 testes e cobertura; o CI não comprova instalação, reboot nem ausência da corrida abaixo.
- Os padrões sem instalação voltam a `localhost`, coerentes com o modo de desenvolvimento de 7.3 e o README. Produção é configurada pelo MSI ou explicitamente pelas variáveis no desenvolvimento.
- Comentários do sinal de prova e do mutex global corrigidos para descrever as permissões e a liberação do ingresso de P-23/L-11.
- Pendência para revisão humana: `argos-infra/docs/project/decisoes.md` em e7e9dd2 ainda não registra D-03/D-04 nem seus reflexos em `PT-PD-06` e `0312-MSI`. O PR do client deve destacar essa divergência; a atualização da fonte comum exige PR próprio no argos-infra, com revisão do Murilo. Não se considera essa pendência resolvida pela spec local.
- **Falha encontrada na revisão de CA-12:** `flow::attempt` consulta `exam_in_progress()` e depois chama `close_clients()` sem sincronizar com o início do monitoramento. O cliente publica `ArgosMonitoring` na varredura de `monitor::run`, e o ingresso pode ser liberado por P-20/P-23. Se uma prova começar entre a consulta e o fechamento, o atualizador pode encerrar esse cliente. Os testes atuais cobrem a prova existente antes e depois do download, mas não esse intervalo. Correção e teste de concorrência pendentes; CA-12 não está atendido e o PR não deve ser integrado até resolver esse ponto. A garantia RN-F permanece obrigatória.

## 13. Definition of Done

- [x] Spec aprovada por Murilo
- [x] Entrega 1 implementada, testada, registrada e integrada (PR #32); verificações manuais de 12.4 continuam pendentes
- [ ] Entrega 2 (opcional, D-03)
- [ ] Entrega 3 implementada, MSI gerado no CI, instalação e atualização testadas na máquina de teste
- [ ] Entrega 4: medições registradas
- [ ] Casos da issue marcados, ou "não verificado" com o motivo
- [ ] Decisões registradas em `argos-infra/docs/project`
- [ ] CI verde e PRs revisados por outra pessoa e integrados ao `develop`

## 14. Referências

- [Registro de decisões](https://github.com/Argos-Exam-Monitor-System/argos-infra/blob/develop/docs/project/decisoes.md): `PT-PD-05`, `PT-PD-06` (arquitetura e rede), `PT-PD-10`, `0312-MSI`, `0612-deploy-release`, `015-P-02`, `CLI-009-D-02`, `CLI-009-D-06`.
- [Requisitos](https://github.com/Argos-Exam-Monitor-System/argos-infra/blob/develop/docs/project/requisitos/requisitos.md): RF-16, RF-22, RF-24, RF-34, RNF-03, RNF-05, RNF-18, RNF-24, RNF-27, RNF-31, RNF-33.
- [Plano de testes](https://github.com/Argos-Exam-Monitor-System/argos-infra/blob/develop/docs/project/testes/plano-de-testes.md): casos da seção 5 citados na seção 5 desta spec.
- [SPEC-012](012-fila-local-blacklist-e-reenvio.md) (fila, P-04 e a fronteira com a T32) e [SPEC-013](013-prints-e-envio-de-evidencias.md) (prints, L-03 e L-04).
