# SPEC-015 — T32 · Proteção, horário-limite, instalador MSI, LOAD-005 e LOAD-006

## Metadados

| Campo | Valor |
| --- | --- |
| Identificador | SPEC-015 |
| Repositório / issue | argos-client / [#15](https://github.com/Argos-Exam-Monitor-System/argos-client/issues/15) (T32) |
| Tarefa | Cliente pronto para a prova: protegido, instalado pelo administrador, usado pelo aluno sem administrador e leve |
| Tipo / status | feat / EM REVISÃO — entrega 1 implementada; entregas 2 a 4 pendentes |
| Versão / data | 0.1 / 09/12/2026 |
| Responsável | Murilo (@murlokfs) |
| Dependências formais | T24 (#12) e T25 (#13) integradas em `develop`; T10 (bandeja e páginas locais). No backend, já em `develop`: `POST /participations/{id}/leave` (`PT-PD-05`) e o aceite de eventos sem HMAC com `client_restarted_offline` (`015-P-02`) |
| Entregas | Quatro, cada uma com branch e PR próprios para `develop`, mencionando a #15 (D-01). A issue só fecha depois da quarta |
| Branch da primeira entrega | feat/saida-limpeza-e-reinicio-offline |
| Bases conferidas | cliente a7082b7; infra d843036; backend 5d99acd |
| Aprovação | Aprovada pelo Murilo em 09/12/2026, na versão 0.1, com a resposta "ok" ao pedido de aprovação. As decisões D-01 e D-02 são dele; as propostas P-01 a P-08 e P-10 a P-15 ficam aceitas como recomendadas, e a P-09 foi substituída pela D-02 |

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
2. Divisão em serviço ARGOS e agente de tela, com a chave HMAC e a fila fora do alcance do aluno.
3. Instalador MSI, com permissões e início automático.
4. Medição de CPU e memória.

## 3. Escopo

### Entrega 1 — Saída, limpeza e reinício sem rede

- "Sair da sessão" na bandeja, como na `PT-PD-05`.
- Limpeza local depois do fim e da confirmação do envio (RNF-27).
- Retomada depois de reinício sem rede, com eventos sem HMAC e sequência contínua (`PT-PD-06` rede, RF-22).
- Testes de CT-100 (`PT-PD-10`), NFR-03 e NFR-24 com o processo reiniciado.

Dá para testar sem instalador: o reinício é do processo, com a API fora do ar.

### Entrega 2 — Serviço ARGOS e agente de tela

- Serviço ARGOS na conta virtual `NT SERVICE\ArgosAgent`, com a chave HMAC, a fila, o heartbeat e o envio de eventos e prints.
- A bandeja e o agente de tela na conta do aluno, falando com o serviço por um named pipe local.
- O bloqueio contra encerrar o cliente vem do ambiente do laboratório (D-02). O cliente cuida das quedas: se o agente de tela for encerrado, suspenso ou travar sem logoff nem desligamento, o serviço grava alerta e a API mostra a desconexão.

### Entrega 3 — Instalador MSI e permissões

- MSI por máquina (WiX `perMachine`), instalado pelo administrador.
- Serviço com início automático; bandeja aberta no login de qualquer usuário.
- Programa em `Program Files` e fila em `C:\ProgramData\Argos`, só para a conta do serviço e os administradores.
- Configuração de produção (endereço da API e do Keycloak) gravada pelo instalador, fora do alcance do aluno.

### Entrega 4 — Medições

- LOAD-005: sessão de 1 hora, com meta de 2% de CPU e 150 MB de memória, somando os dois processos.
- LOAD-006: Chrome e Edge abertos, com e sem o cliente.

## 4. Fora do escopo

- Saída de participante com pedido ainda pendente: segue em aberto no registro de decisões. O menu só aparece para participação aprovada.
- Troca de usuário do Windows, troca de rede e proxy (`CLI-009-D-06`).
- Bloqueio aplicado pelo próprio cliente no processo do aluno (D-02, V-04): quem impede o usuário comum de encerrar o cliente é o ambiente do laboratório. O serviço, em outra conta, já fica fora do alcance do aluno.
- Assinatura digital (certificado) do executável e do MSI.
- Atualização automática do cliente.
- Mudanças na API: nenhuma prevista.

## 5. Rastreabilidade

| Caso | Entrega |
| --- | --- |
| CT-079 · Fim da participação | 1 |
| NFR-27 · Limpeza local | 1 |
| CT-031 · Retorno após reinício do computador (lógica; reboot real na 3) | 1 e 3 |
| CT-100 · Horário-limite alterado com o cliente offline | 1 |
| NFR-03 · Limite temporal da coleta; NFR-24 · Horário-limite | 1 |
| CT-050, CT-101, CT-102 · Encerrar pelo Gerenciador de Tarefas, `taskkill /f`, `Stop-Process -Force` | 2: o serviço resiste; no agente de tela, o bloqueio vem do ambiente do laboratório (D-02) e o cliente gera alerta. Conferido com o MSI na 3 |
| CT-103 · Suspender o processo | 2: no agente de tela, o bloqueio vem do ambiente do laboratório (D-02); o cliente sinaliza a suspensão |
| CT-088 · Leitura, escrita de memória e injeção de código; NFR-18 · Proteção do processo | 2: a chave HMAC e a fila ficam no serviço, fora do alcance; no agente de tela, a proteção vem do ambiente do laboratório (D-02) |
| CT-104 · Logoff, reinício ou desligamento | 2 e 3 |
| CT-020 · Cliente inicia com o login do Windows | 3 |
| CT-090 · Trocar o executável; NFR-33 · Sem privilégios de administrador | 3 |
| LOAD-005, LOAD-006, NFR-05 | 4 |

## 6. Regras de negócio

- **RN-A.** Coleta só no período autorizado (RNF-03), inclusive na retomada sem rede.
- **RN-B.** A chave HMAC só existe na memória do serviço. O processo do aluno nunca a recebe (`PT-PD-06` arquitetura).
- **RN-C.** "Sair da sessão" só para o monitoramento depois de a API confirmar. Sem rede, o monitoramento continua (`PT-PD-05`).
- **RN-D.** A limpeza só apaga o que a API confirmou, e só depois do fim (RNF-27).
- **RN-E.** Toda interrupção do cliente chega ao professor: como alerta do serviço ou como desconexão na API em 15 s (RNF-18, RNF-31).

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

### 7.2 Entrega 2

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

**Conteúdo do MSI (P-11):**
- Por máquina, com atualização que substitui a versão anterior.
- `C:\Program Files\ARGOS\` com os dois executáveis. O usuário comum só lê e executa (CT-090).
- **Serviço:** `ArgosAgent`, início automático, conta `NT SERVICE\ArgosAgent`. Reinicia sozinho se cair.
- **Fila:** `C:\ProgramData\Argos\`, com controle total só para o SYSTEM, os administradores e `NT SERVICE\ArgosAgent`. Usuário comum sem acesso.
- **Início no login:** `HKLM\...\Run` abre o `argos-client.exe` no login de qualquer usuário (CT-020, RF-16).
- **Configuração de produção:** em `HKLM\SOFTWARE\Argos`, gravada a partir de propriedades do instalador (P-12), por exemplo `msiexec /i argos.msi API_URL=... KEYCLOAK_ISSUER=...`.
- **Desinstalação:** para e remove o serviço, a entrada de início e a pasta `C:\ProgramData\Argos` (P-13).

**Ferramenta (P-14):**
- WiX Toolset, já escolhido na `0312-MSI`, com versão fixa.
- O CI gera o MSI em cada PR e o publica como artefato.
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
- **CA-05** (E2). A chave HMAC e a fila não existem no processo do aluno. O processo do serviço não pode ser encerrado, suspenso, lido, depurado nem receber código de usuário comum.
- **CA-06** (E2). O cliente não aplica bloqueio próprio no processo do aluno (D-02). Sem a política do laboratório, uma conta comum tenta encerrar o agente de tela pelo Gerenciador de Tarefas, pelo `taskkill /f` ou pelo `Stop-Process -Force`, suspendê-lo pelo Process Explorer ou fechá-lo com `WM_QUIT`. Em todos os casos:
  - o serviço continua rodando;
  - o alerta `screen_agent_stopped` chega à API em segundos;
  - a API mostra a desconexão.

  É a parte de sinalização de CT-050, CT-101, CT-102, CT-103 e CT-088. A parte "operação negada" vem do ambiente do laboratório e é conferida numa máquina configurada como a do laboratório.
- **CA-07** (E2). Com logoff ou desligamento, não há alerta: só a desconexão, e o retorno automático no próximo login (CT-104).
- **CA-08** (E3). O MSI instala como administrador; o aluno usa sem administrador. O cliente abre no login (CT-020), e os arquivos da instalação não podem ser trocados por usuário comum (CT-090, NFR-33).
- **CA-09** (E3). Reinício real do computador durante a sessão: o cliente volta sozinho, sem novo código nem aprovação, e sem falso alerta de lacuna (CT-031).
- **CA-10** (E4). LOAD-005 com média de até 2% de CPU e 150 MB, e LOAD-006 medido com e sem o cliente. Os números ficam registrados.
- **CA-11.** Formatação, clippy e testes verdes no CI em cada entrega; na 3, o MSI também é gerado no CI.

## 9. Estratégia de testes

| Caso | Como é verificado | Quem roda |
| --- | --- | --- |
| CA-01, CT-079 | Teste do agente com o `argos-mock` (`leave` com `200`, `409` e sem rede); teste da página e do menu; ensaio contra a API real (`participant_left`) | Eu |
| CA-02, NFR-27 | Teste da fila: o que é apagado e o que fica; busca de um marcador sintético no arquivo e no WAL depois da limpeza | Eu |
| CA-03, CT-031 (lógica) | Teste do agente com relógio controlado e reinício do processo com o `argos-mock` fora; ensaio contra a API real com o proxy parado (`client_restarted_offline`) | Eu |
| CA-04, CT-100 | Teste do agente com o prazo estendido e antecipado durante a queda | Eu |
| CA-05, CA-06, CA-07 | Testes do protocolo do pipe e do sinal de vida, inclusive o silêncio com o pipe aberto. Ensaio com o serviço no modo console, encerrando e suspendendo o agente. Os ataques com o Gerenciador de Tarefas, `taskkill`, `Stop-Process` e Process Explorer vão numa conta comum, com o MSI instalado | Eu; os ataques numa conta comum, o Murilo |
| CA-08, CA-09, CT-020, CT-090, CT-104 | Máquina de teste com o MSI: instalação, login de conta comum, troca de arquivo, logoff e reboot durante a sessão | O Murilo |
| CA-10 | Roteiro de medição | O Murilo |
| CA-11 | CI | Eu |

## 10. Plano de implementação

Cada entrega termina com os testes, o registro nesta spec e um PR para `develop` quando o Murilo pedir, mencionando a #15, sem assinatura minha.

1. **Entrega 1:** contexto com o último horário da API; retomada sem rede; limpeza; saída na bandeja e na página; testes; ensaio contra a API real.
2. **Entrega 2:**
   - interface do núcleo e as duas implementações;
   - protocolo do pipe;
   - `argos-service.exe` com o laço do serviço do Windows e o modo console para testes;
   - sinal de vida do agente;
   - presença e alerta do agente;
   - testes e ensaio.
3. **Entrega 3:** projeto WiX, configuração por HKLM, geração no CI e roteiro de instalação para a máquina de teste, com os requisitos do ambiente do laboratório (D-02).
4. **Entrega 4:** roteiro de medição e registro dos números.

Ao fim de cada entrega, as decisões que afetam outros repositórios vão para `argos-infra/docs/project` em PR próprio.

## 11. Decisões e propostas

### Decisão já tomada

| Id | Decisão |
| --- | --- |
| D-01 | A T32 sai em quatro entregas, nesta ordem: saída, limpeza e reinício sem rede; serviço e agente de tela; MSI; medições. Decidido pelo Murilo em 09/12/2026 |
| D-02 | O bloqueio contra o usuário comum encerrar o cliente vem do ambiente de implantação dos laboratórios, não do cliente. O cliente cuida das quedas: serviço em outra conta com a chave e a fila, sinal de vida do agente, alerta, desconexão e retomada (P-07, P-08). Decidido pelo Murilo em 09/12/2026 |

### Propostas

| Id | Assunto | Recomendado | Alternativa |
| --- | --- | --- | --- |
| P-01 | Confirmação do "Sair da sessão" | Página local, como as demais (`CLI-C1`). Testável como as outras páginas e mostra o resultado: saída feita, ou sem rede e monitoramento seguindo | Caixa de diálogo do Windows |
| P-02 | Pendências na saída | Os eventos precisam zerar antes do `leave`. Os prints pendentes continuam saindo depois, dentro do prazo do token, sem segurar a saída | Esperar também os prints |
| P-03 | Limpeza | Apagar os eventos confirmados e os prints resolvidos da conexão encerrada, com `secure_delete` e o WAL esvaziado. Manter o registro da conexão e os eventos recusados | Apagar o arquivo inteiro da fila |
| P-04 | Horário depois de reinício sem rede | Usar o relógio do computador, com as condições de 7.1. Premissa: pelo padrão do Windows, só administradores e `LOCAL SERVICE` têm o direito "Alterar a hora do sistema", então o aluno sem administrador não muda o relógio (a troca de fuso não altera o UTC). A premissa precisa ser confirmada na política do laboratório | Manter a barreira de hoje: sem rede depois do reinício, não coleta até o primeiro heartbeat (diverge da `PT-PD-06` rede) |
| P-05 | Forma do serviço | Dois executáveis no mesmo pacote, com o serviço feito só com a crate `windows` | Um executável com `--servico`; ou a crate `windows-service`, que seria dependência nova |
| P-06 | Pipe | Mensagens JSON com tamanho na frente, até 4 MB. Pipe criado pelo serviço como primeira instância e com permissão restrita. Conferência dos dois lados: caminho do `argos-client.exe` instalado e processo do serviço ARGOS | Só a permissão do pipe, sem conferir os processos |
| P-07 | Presença | Heartbeat só com o agente de tela conectado: sem agente, a API mostra desconectado em 15 s | O serviço mantém o heartbeat e só grava alerta quando o agente cai |
| P-08 | Alerta do agente que parou | `client_tampering_detected` com `reason` `screen_agent_stopped`, quando o pipe fecha ou fica 3 s sem sinal de vida, só fora de logoff e desligamento e com a coleta autorizada. O `reason` novo vai para o contrato num PR de `docs/project` | Sem alerta próprio: só a desconexão |
| P-09 | Proteção do processo do aluno | Substituída pela D-02 | — |
| P-10 | Modo de desenvolvimento | Manter o processo único de hoje com `ARGOS_STATE_DIR`, para desenvolver e testar sem instalar. O cliente instalado usa sempre o serviço | Exigir o serviço também no desenvolvimento |
| P-11 | Reinício do serviço | Recuperação do Windows: reinicia o serviço na falha, em até 3 tentativas, com 5 s de espera | Sem recuperação automática |
| P-12 | Configuração de produção | Endereços da API e do Keycloak em `HKLM\SOFTWARE\Argos`, pelas propriedades do MSI. As variáveis de ambiente valem só no modo de desenvolvimento | Arquivo de configuração em `ProgramData` |
| P-13 | Desinstalação | Remove a pasta `C:\ProgramData\Argos` com a fila (RNF-27) | Manter a fila depois de desinstalar |
| P-14 | Ferramenta do MSI | WiX Toolset com versão fixa, instalado no job do CI, que gera e publica o MSI | `cargo-wix` |
| P-15 | Medição | Contadores do Windows por PowerShell, a cada 5 s, os dois processos somados. LOAD-006 com 10 min sem e 10 min com o cliente | Ferramenta externa de perfil |

### Divergências registradas

| Id | Divergência | Encaminhamento |
| --- | --- | --- |
| V-01 | O LOAD-006 e a issue falam em medir o "painel" lateral de IA, que saiu do escopo pela `CLI-009-D-02` | Medir só a leitura de endereço |
| V-02 | A `PT-PD-06` (rede) diz que os eventos seguem depois de reinício sem rede. A P-04 da SPEC-012 deixou essa retomada bloqueada até existir um jeito seguro de saber a hora | P-04 desta spec, registrada em `docs/project` |
| V-03 | O plano de testes marca CT-079 e CT-100 como "Pendente de decisão" (PD-05 e PD-10), mas as decisões `PT-PD-05` e `PT-PD-10` já existem | Seguir as decisões; o texto do plano é revisado em `docs/project` |
| V-04 | A RNF-18 pede que o cliente impeça o usuário comum de encerrar, suspender, ler a memória e injetar código. A `PT-PD-06` previu DACL no processo do agente de tela. Pela D-02, esse bloqueio vem do ambiente do laboratório | Registrar em `docs/project` a premissa como requisito do ambiente do laboratório, no lugar da DACL do agente de tela |
| V-05 | A CT-104 espera ver a ausência em 15 s, mas com o serviço vivo o heartbeat continuaria depois do logoff | P-07 |

### Reflexos em outros repositórios

- **argos-infra/docs/project**, em PR próprio com a revisão do Murilo:
  - o `reason` `screen_agent_stopped`;
  - a regra da hora depois de reinício sem rede (P-04);
  - a presença ligada ao agente (P-07);
  - a premissa do laboratório: o ambiente impede o usuário comum de encerrar o cliente (D-02, V-04);
  - a limpeza (P-03);
  - os detalhes da saída (P-01, P-02);
  - o texto de CT-079 e CT-100 no plano de testes.
- **argos-backend:** nenhuma mudança prevista. A rota de saída e o aceite de eventos sem HMAC já existem.

### Limitações conhecidas

- **L-01.** Se o ambiente do laboratório falhar, o aluno consegue encerrar, suspender, ler a memória e injetar código no agente de tela (D-02):
  - ele não pega a chave HMAC nem mexe na fila, que ficam no serviço;
  - encerrar, suspender ou travar o agente vira alerta e desconexão;
  - um código injetado no agente, porém, pode mandar observações falsas ao serviço ou esconder as verdadeiras, sem alerta.
- **L-02.** Mudar o relógio na BIOS antes de um reinício sem rede não é detectado pela P-04. Exige acesso físico ao firmware.
- **L-03.** O serviço atende só o agente da sessão ativa do console. Troca rápida de usuário fica fora (`CLI-009-D-06`).
- **L-04.** O MSI e os executáveis não são assinados digitalmente. O administrador vê o aviso do Windows ao instalar.
- **L-05.** A instalação, o reboot e os ataques numa conta comum só são verificados numa máquina de teste, pelo Murilo.
- **L-06.** Eventos recusados em definitivo, por exemplo de uma conexão substituída, ficam na fila: a RNF-27 só autoriza apagar depois da confirmação.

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

## 13. Definition of Done

- [x] Spec aprovada por Murilo
- [ ] Entrega 1 implementada, testada, registrada e integrada
- [ ] Entrega 2 implementada, testada, registrada e integrada
- [ ] Entrega 3 implementada, MSI gerado no CI e instalação testada na máquina de teste
- [ ] Entrega 4: medições registradas
- [ ] Casos da issue marcados, ou "não verificado" com o motivo
- [ ] Decisões registradas em `argos-infra/docs/project`
- [ ] CI verde e PRs revisados por outra pessoa e integrados ao `develop`

## 14. Referências

- [Registro de decisões](https://github.com/Argos-Exam-Monitor-System/argos-infra/blob/develop/docs/project/decisoes.md): `PT-PD-05`, `PT-PD-06` (arquitetura e rede), `PT-PD-10`, `0312-MSI`, `015-P-02`, `CLI-009-D-02`, `CLI-009-D-06`.
- [Requisitos](https://github.com/Argos-Exam-Monitor-System/argos-infra/blob/develop/docs/project/requisitos/requisitos.md): RF-16, RF-22, RF-24, RF-34, RNF-03, RNF-05, RNF-18, RNF-24, RNF-27, RNF-31, RNF-33.
- [Plano de testes](https://github.com/Argos-Exam-Monitor-System/argos-infra/blob/develop/docs/project/testes/plano-de-testes.md): casos da seção 5 citados na seção 5 desta spec.
- [SPEC-012](012-fila-local-blacklist-e-reenvio.md) (fila, P-04 e a fronteira com a T32) e [SPEC-013](013-prints-e-envio-de-evidencias.md) (prints, L-03 e L-04).
