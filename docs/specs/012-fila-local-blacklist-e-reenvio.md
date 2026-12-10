# SPEC-012 — T24 · Fila local, blacklist assinada, reenvio e argos-mock

## Metadados

| Campo | Valor |
| --- | --- |
| Identificador | SPEC-012 |
| Repositório / issue | argos-client / [#12](https://github.com/Argos-Exam-Monitor-System/argos-client/issues/12) |
| Tarefa | T24 · Fila local, blacklist assinada, reenvio e argos-mock |
| Tipo / status | feat / EM REVISÃO — entrega incremental, com critérios obrigatórios bloqueados |
| Versão / data | 0.4 / 07/12/2026 |
| Responsável / planejamento | Murilo (@murlokfs); Sprint 7 · 04/12; 8 SP; dificuldade alta, conforme issue |
| Dependências formais | backend#14/T15 integrada; cliente#8/T16 implementada localmente, ainda sem commit/CI remoto/integração |
| Branch de implementação / destino | feat/fila-local / develop; inclui a dependência T16 ainda não integrada |
| Bases conferidas | cliente 906dcb4 com T16 local; infra e06fef7; backend 01b0f3b, incluindo T54 e T21 |
| Outros componentes conferidos | dashboard b779cb9; relatórios 5fe1a60, ainda sem aplicação executável; evidências na implementação local feat/servico-evidencias, preservada sobre ea98cad após atualização do workflow remoto |
| Aprovação | Escopo e propostas locais aprovados por Murilo (@murlokfs) em 06/12/2026. Integração incremental conforme P-07; retomada offline após reboot e proteção de produção permanecem dependentes da T32. A aprovação não dispensa PR próprio para convenções universais. |

As propostas locais `P-01` a `P-07` foram aprovadas para esta implementação: inventário pontual real, contador transacional fora das pendências, convenção local para alerta, retomada online com barreira para reboot offline sem tempo confiável, cache/retentativa limitados, preservação na saturação e integração incremental com T32. Não constituem decisões universais: mudanças em contratos compartilhados exigem PR próprio no argos-infra e revisão de Murilo. Critérios ainda dependentes da T32 não serão declarados atendidos.

Em 07/12/2026 foi autorizada a continuidade das verificações desta mesma issue, sem ampliação de escopo. A rodada complementar cobriu CT-030, CT-089 e o mínimo Rust das bibliotecas portáveis; o resumo de todas as rodadas está na seção 12.

## 1. Contexto

Na base anterior à T24, a bandeja já fazia login OIDC com PKCE, registrava o aceite e validava o formato do código. `submit_code` mudava o estado local para `Waiting` sem chamar a API. `approved()` mudava a tela para `InExam` sem consultar a sessão. A implementação desta entrega substitui essas transições locais pela resposta real do ingresso e pelo estado autorizado do heartbeat; `approved()` fica restrita aos testes.

`ServiceLink` entrega o access token em memória por `InProcessLink`. Serviço Windows e named pipe reais pertencem à T32. Antes desta entrega, `argos-mock` só tinha `/health`; não havia fila SQLite, ingresso HTTP, heartbeat, verificação de blacklist ou remetente de eventos. A T16 fornece a assinatura canônica; a T24 acrescenta sequência, persistência e entrega de chaves.

O backend atualizado já implementa ingresso, heartbeat, entrega de credenciais, consumo de eventos, troca de computador e consulta real de eventos. A limitação de consulta de exemplo registrada no ensaio da T16 pertence à base antiga `553db07`; ela não se aplica ao código atual `01b0f3b`. Os resultados históricos da T16 não comprovam testes contra essa nova base.

O inventário anterior de processos continha PID, nome e pai. O ingresso exige também extensões, monitores, rede e proxy, agora implementados no provider Windows pontual, ainda pendente de ensaio em VM sintética. Preencher informações com listas vazias por ausência de implementação produziria um inventário falso. A retomada após reinício também exige estado persistente protegido e uma política explícita de tempo, pois tokens e chave não podem ser gravados.

## 2. Objetivo

Conectar o cliente à API real e preservar a identidade, a ordem e a assinatura dos eventos até a confirmação de recebimento, mantendo autorização de monitoramento, blacklist válida e estado de retomada. Validar o comportamento com testes determinísticos no `argos-mock` e com o cliente Windows e os serviços reais em ambiente isolado.

## 3. Escopo

- Ingresso real após login e aceite, com identificação estável do computador e situação inicial verdadeira; erros de campo apresentados com escape nas páginas existentes.
- Heartbeat sorteado entre 3 e 5 segundos, atualização de estados, horário central, prazo, blacklist e credenciais em memória.
- Verificação ES256 da blacklist pelo `kid` do JWKS da API; manutenção da última versão válida e sinais gerais embutidos conforme o contrato.
- Aplicação das regras verificadas aos eventos recebidos dos produtores, preservando `classification` e a versão usados na assinatura; sem antecipar os novos modos de coleta contínua.
- Estado de autorização separado da etapa visual e da disponibilidade de login/rede. Nenhuma coleta contínua em sessão criada, participação pendente ou conexão aguardando troca.
- SQLite para eventos e estado da conexão, sequência contínua, assinatura T16, confirmação durável e retomada sem guardar segredos.
- Lotes de até 50 eventos, uma requisição de eventos por vez, disparo periódico e imediato para item da blacklist, retentativa com sorteio e respeito a `Retry-After`.
- `argos-mock` mínimo para ingresso, heartbeat, JWKS e eventos, com falhas controladas para CI; injeção de relógio e transporte para testes.
- Interfaces para inventário, produtores de eventos e futuro serviço; integração às páginas/bandeja e registro dos limites da execução provisória no mesmo processo.
- Documentação, rastreabilidade e resultados por caso, sem iniciar a issue seguinte ao terminar esta entrega.

## 4. Fora do escopo

Captura/upload de JPEG, política de disco de prints e tratamento de suas falhas (T25); novos modos de monitoramento contínuo de processos/janelas/navegador/dispositivos (T11/T18/T31); instalador MSI, conta virtual, named pipe e DACL de produção, proteção de processos e limpeza física final (T32); saída voluntária completa (T32); mudanças de API, contratos universais e infraestrutura de produção; publicação, commit, push ou encerramento automático de issues.

A barreira de prazo não pode ser adiada: embora a issue atribua a parada à T32, RF-24, RNF-03, RNF-24 e `PT-PD-10` já limitam qualquer produtor habilitado pela T24. A T32 completa a execução protegida e a instalação, não autoriza coleta fora do período.

## 5. Rastreabilidade

| Fonte | Relação com esta entrega |
| --- | --- |
| RF-06, RF-17, RF-18, RF-19 | Computador, aceite, ingresso e situação inicial real |
| RF-22, RF-23, RF-24, RF-25 | Retorno, troca autorizada, período e blacklist |
| RF-37, RF-38 | Transmissão e preservação dos eventos |
| RNF-03, RNF-06, RNF-07, RNF-08 | Autorização temporal, resiliência, idempotência e horário central |
| RNF-20, RNF-21, RNF-24, RNF-27, RNF-29, RNF-31 | API como fronteira; integridade, prazo, retenção local, assinatura e presença |
| RN-06, RN-07, RN-08, RN-19, RN-22 | Autorização, encerramento, análise humana e sinais gerais |
| `PT-PD-06`, `PT-PD-10`, `PT-PD-13`, `PT-PD-14`, `0312-MSI` | Segredos em memória, reinício, prazo offline, fallback e separação de contas |
| `014-Q-07` a `014-Q-12`, `015-P-01`, `015-Q-01/02/05/10/14`, `0412-classification`, `0412-HMAC` | Heartbeat, assinatura, períodos de chave, eventos e sequência |
| `028-P-01/02`, `028-Q-01/03/05` | Mesma conexão no retorno; nova conexão pendente na troca; antiga substituída |
| Casos oficiais | Todos os casos da issue estão discriminados na seção 9; casos adicionais de autorização e prazo também são obrigatórios |

## 6. Regras de negócio

1. Login e aceite permitem o ingresso. Não autorizam monitoramento contínuo. O inventário inicial pontual previsto em RF-19 ocorre após o aceite e não inclui prints, URLs em acompanhamento ou captura contínua.
2. A primeira autorização exige heartbeat válido com `session_status = in_progress`, `participation_status = approved`, prazo futuro e credenciais coerentes com a conexão. A versão inválida da blacklist não elimina a autorização: aplica-se `PT-PD-13`.
3. Participação aprovada em sessão `created`, participação `pending` ou troca ainda não autorizada permanecem sem monitoramento. A nova máquina não reaproveita o estado autorizado da antiga.
4. Depois de autorizado, o cliente pode continuar durante perda de rede ou falha de renovação do login, usando a última autorização e o último prazo. Não se inicia sessão nova offline. Encerramento, recusa, substituição ou prazo atingido revogam a autorização local.
5. Eventos recebem UUID, sequência da conexão e horário derivado do sistema central uma única vez. Retentativas preservam todos os campos, inclusive HMAC e vínculos de evidência, sem reassinar, renumerar ou reclassificar.
6. Cada entrega de chave inicia novo período em `last_sequence + 1`, com HMAC anterior de 64 zeros. Sem chave após reinício autorizado offline, eventos novos ficam sem HMAC; não se guarda nem se reconstrói a chave anterior no cliente.
7. `last_sequence` é o último número gerado, incluindo eventos confirmados e trechos sem HMAC. Não é o máximo da fila pendente nem o último enviado. `blacklist_version` no pedido é a última versão verificada, ou 0.
8. Um `202` confirma a aceitação do lote pelo broker, sem significar aprovação da integridade pelo consumidor. Qualquer resposta ambígua ou falha mantém os registros para reenvio idempotente.
9. Sair da fila de transmissão significa marcar como confirmado. RNF-27 exige também encerramento antes da remoção física; limpeza final fica na T32.
10. Nenhum token, refresh token ou chave HMAC vai a SQLite, Registro do Windows, configuração, parâmetros de processo, logs ou temporários. O cliente não recebe credenciais de RabbitMQ, PostgreSQL ou MinIO.
11. Alertas são fatos para análise humana; falha criptográfica, perda de conexão e recuperação da fila não permitem atribuir fraude automaticamente.

## 7. Requisitos técnicos

### 7.1 Organização e dependências

Preservar o workspace e a portabilidade de `argos-common`/`argos-rules`. DTOs e verificação criptográfica compartilháveis ficam em `argos-common`; estado, HTTP, persistência e coordenação em módulos próprios do cliente; inventário Windows em `argos-collectors`, atrás de traits; servidor de testes em `argos-mock`.

Reutilizar `reqwest`, Tokio, serde, UUID, chrono, base64 e T16. Ativar SQLite e identificação de máquina já previstos no catálogo apenas conforme a implementação aprovada. Acrescentar `p256` com suporte ECDSA para ES256, centralizado no catálogo e com versão compatível com Rust 1.95 e lockfile. Não introduzir framework, broker ou mecanismo de atualização do cliente.

Cliente HTTP reutilizável, redirecionamentos desativados, timeouts limitados e URLs fixas de configuração: proposta `ARGOS_API_BASE_URL` incluindo `/api/v1`, com padrão local `http://localhost:8080/api/v1`. HTTP somente em loopback; demais destinos exigem HTTPS validado. JWKS em `/.well-known/jwks.json` da origem configurada da API, sem usar `jku` ou endereços recebidos da blacklist. Não ampliar a exposição do servidor local da T10.

### 7.2 Ingresso e inventário

`POST /api/v1/enrollments`, bearer do participante. Corpo: `code`, `notice_accepted_at`, `computer_id_hash`, `hostname`, `windows_user`, `os`, `initial_state`. A identidade institucional é validada pela API; não vem de matrícula digitada ou do nome de exibição do JWT.

`initial_state` tem os campos obrigatórios `programs`, `browser_extensions`, `vscode_extensions`, `monitors`, `network.interfaces` e `proxy`. Preservar opcionais do contrato, sem substituir falha de coleta por ausência do item. O provider precisa diferenciar inventário realmente vazio, recurso não instalado e erro de leitura. A proposta de divisão com os coletores está em `P-01`.

O inventário de extensões e proxy usa o contexto do aluno, não o perfil da conta de serviço. Limitar a leitura aos metadados necessários do inventário, sem coletar histórico, cookies, credenciais ou dados de outros usuários. Não iniciar o snapshot antes do aceite.

Somente após `201` e persistência dos ids passa a aguardar. A resposta contém `participation_id`, `connection_id` e `status`, sem `session_id`; não inventar esse campo. Código não precisa ser persistido para retomada da mesma conexão.

`422` com `errors[].field = code`: voltar ao formulário com a mensagem da API, sem registrar o código. Falha de rede/5xx preserva o pedido para tentativa pelo participante; repetição não pode disparar POSTs concorrentes. Não repetir silenciosamente um ingresso de participação já aprovada, pois isso também pode cancelar um pedido de troca pela regra `028-Q-01`.

Conexão ativa no mesmo computador pode retornar `approved`; a tela continua aguardando o heartbeat que confirme o início. Conexão nova de participação já aprovada retorna `pending` até o professor autorizar. Não tratar o antigo `409` de ingresso como regra vigente.

### 7.3 Heartbeat, autorização e horário

`POST /api/v1/connections/{id}/heartbeat` com `last_sequence`, `blacklist_version` e `has_credentials`. Um heartbeat por vez, inícios sorteados entre 3 e 5 segundos quando a rede responde, sem depender do remetente de lotes. Timeouts e consultas JWKS não podem bloquear a interface ou atrasar o prazo local.

| Estado / resposta | Comportamento |
| --- | --- |
| Sessão criada ou participação pendente | Aguardar; sem produtores contínuos, sem prints |
| Sessão em andamento, participação aprovada e primeira entrega de credenciais válida | Habilitar produtores até o prazo; atualizar status e ícone |
| Mesmo estado autorizado com credenciais já presentes | Manter a chave; substituir apenas o token de prova mais recente e aplicar prazo/blacklist válidos |
| `finished`, participação `rejected`/`ended`, ou prazo atingido | Desabilitar produtores; preservar e sincronizar pendências autorizadas |
| Heartbeat `409` | Conexão substituída; desabilitar, preservar pendências e informar o estado, sem ingresso automático |
| `401` ou access token vencido | Pedir renovação/novo login; continuar somente o período previamente autorizado; manter eventos |
| `403`/`404` | Suspender autorização, preservar dados e informar falha; não trocar usuário/conexão automaticamente |
| Rede, timeout ou 5xx | Continuar apenas com autorização anterior e até seu prazo; nunca promover estado pendente |

Calcular o tempo a partir de `server_time` e avanço monotônico, conservando os instantes de envio e recebimento do heartbeat. O limite inferior da estimativa data `occurred_at`; o superior encerra a autorização, sem autorizar coleta além do prazo por causa do tempo de transporte. Fixar microssegundos antes da assinatura para compatibilidade com a persistência da API. Atualizar a âncora com novas respostas, sem alterar eventos já registrados. Prazo antecipado já vencido interrompe imediatamente; extensão só vale quando recebida. `finished` é o valor HTTP da sessão encerrada; `ended` pertence ao estado da participação.

Persistir somente metadados necessários para reconhecer conexão, proprietário, prazo e estado anterior; nunca segredos. A política para reconstruir tempo confiável e autorização depois de reiniciar offline está em `P-04`. A retomada online usa os ids existentes e novo login quando necessário, sem pedir código nem aprovação adicionais. Outro usuário não herda autorização local; a API continua sendo a fronteira de autorização.

### 7.4 Blacklist ES256

Validar a assinatura sobre os bytes UTF-8 do JSON canônico de `{"version": n, "items": [...]}`. Preservar `items` como árvore JSON integral antes de converter para tipos de regras: não omitir `null`, acrescentar defaults ou ignorar campos na mensagem assinada. Reutilizar a canonicalização IEEE 754/UTF-16 compatível com Java da T16.

Aceitar somente chave EC P-256 de assinatura ES256, com `kid` correspondente e ponto público válido. `signature` deve decodificar base64url sem padding para exatamente 64 bytes `R || S`; não usar formato DER. Verificar a versão assinada contra a versão anunciada e não regredir a última versão válida. Mesma versão e conteúdo diferente não substituem a lista aceita.

Cache de JWKS e tratamento de versão/rejeição precisam de testes para alteração de assinatura, conteúdo, versão, `kid`, curva, algoritmo e codificação. Proposta `P-05` limita cache e atualizações. Falha de rede ao buscar JWKS não é prova de adulteração: manter fallback e diagnóstico de indisponibilidade.

Lista inválida não atualiza a versão informada no próximo heartbeat. Manter a última lista validada da conexão; sem nenhuma, sinais gerais embutidos. A emissão do alerta exigido por RNF-29 usa o mapeamento aprovado localmente em `P-03`, pois o catálogo atual não tem um `type` específico para rejeição de blacklist. O registro universal continua dependente de PR próprio.

Aplicar a lista verificada em `argos-rules`, mantendo funções puras e portáveis. A função anterior `classify(bool)` não lê `rules`: `classify_event` amplia a classificação conforme a tabela do contrato de eventos (`name`, `original_name`, `signer`, `command_line`, `url` e `extension_id`, conforme o type), com sinais gerais sempre alerta e título da janela como registro. Não classificar como reconhecido um item sem regra nem alterar a versão de um evento já enfileirado. Produtores contínuos completos permanecem nas suas issues; os testes podem fornecer observações sintéticas identificadas como teste.

### 7.5 Fila, sequência e entrega de chave

SQLite com transações, WAL, sincronização durável e escrita coordenada por conexão. Validar evento antes de atribuir sequência. Gravar incremento do contador e evento na mesma transação; erro de disco não pode avançar contador só em memória nem produzir confirmação falsa.

Proposta `P-02`: estado `stream_state` fora do conjunto de registros pendentes, com `last_generated_sequence`, mantido mesmo quando os eventos são confirmados. Não calcular sequência por `MAX(events.sequence)` nem por quantidade de linhas. Em recuperação, conferir metadados e continuidade; não refazer silenciosamente uma fila corrompida, reduzir o contador ou apagar o arquivo para começar de novo.

Cada evento conserva UUID, conexão, sequência, horário, campos assinados, HMAC opcional e estado de transmissão. Confirmados ficam fora da consulta de pendentes, mas permanecem até a limpeza autorizada. Esquema não contém colunas de tokens ou chaves. Separar estado por conexão/proprietário e impedir dois escritores da mesma fila; instância única por usuário da T10 não basta para duas contas Windows.

A entrega de chave precisa ser coordenada com a geração de eventos: o `last_sequence` usado no pedido fixa o início do período. Não permitir que eventos sejam assinados com a chave antiga a partir desse limite, nem usar a nova chave depois de um trecho sem HMAC no mesmo período sem abrir nova cadeia. Resposta de entrega perdida é ambígua: não presumir que a API não criou o período. O desenho e o teste dessa janela são obrigatórios antes de considerar a fila correta.

Eventos já duráveis não são reassinados com a chave nova. Pendências anteriores continuam com suas assinaturas originais; eventos novos usam o novo período. Reinício elimina a chave em memória e pede nova entrega com `has_credentials = false`. A T16 permanece com o mesmo vetor.

Se a fila estiver cheia, corrompida ou sem permissão, apresentar falha e preservar o que for recuperável; sem descarte automático ou promessa de armazenamento ilimitado. Política de capacidade/contrapressão está em `P-06`.

### 7.6 Envio e retentativa

Até 50 eventos por lote, em ordem de sequência, para `POST /api/v1/connections/{id}/events`. Uma requisição de eventos por vez; heartbeat é independente. Disparo a cada aproximadamente 2 segundos ou imediato quando um item da blacklist produzir evento, respeitando a espera já exigida por sobrecarga/indisponibilidade.

| Resposta | Tratamento |
| --- | --- |
| `202` e confirmação coerente com o lote | Transação local marca apenas os ids enviados como confirmados; não apaga o contador nem faz limpeza física antecipada |
| Resposta perdida, timeout, desconexão ou 5xx | Manter o lote com os mesmos ids, sequência e assinatura; reenvio idempotente |
| `429` / `503` | Respeitar `Retry-After`, além da espera crescente sorteada; sem outra requisição de eventos concorrente |
| `401` | Renovação/novo login; manter fila e não usar token da prova para a API |
| `403` / `404` / `409` | Preservar lote e reconciliar autorização/conexão; não repetir em laço curto nem descartar pendências da antiga conexão |
| `422` com `errors[].field` apontando `events[i]` do lote | Separar da fila só os eventos apontados, preservando payload, sequência, HMAC e diagnóstico sanitizado; não reenviá-los nem alterar horário/HMAC para conseguir aceitação. Os demais eventos seguem para envio |
| `400`, `422` sem índice de evento válido ou confirmação ilegível/incoerente | Preservar payload e diagnóstico sanitizado; suspender o lote para análise, sem alterar horário/HMAC para conseguir aceitação |

Proposta de espera: base 1 segundo, teto 30 segundos, sorteio por tentativa; a espera efetiva nunca é inferior ao `Retry-After` válido. Interpretar segundos e data HTTP. Sucesso reinicia a espera. Os valores locais são escolhas de implementação, não novos parâmetros da API.

Depois do fim, manter envio de eventos ocorridos no período permitido, conforme `015-Q-02` e CT-095. Conexão substituída recebe `409` e não aceita pendências; não migrar esses eventos para a nova conexão. Limpeza ou descarte desse caso exige tratamento separado, preservando o diagnóstico e as regras de retenção local.

### 7.7 Fronteira com T32 e proteção dos dados

O destino de produção continua sendo `C:\ProgramData\Argos`, restrito a `NT SERVICE\ArgosAgent` e administradores, conforme `0312-MSI`. `InProcessLink`, diretório do aluno ou um teste temporário não cumprem essa proteção. Não conceder permissão ampla para contornar a ausência do serviço.

Preparar interfaces substituíveis para o serviço e testes em diretórios temporários isolados, mas registrar execução provisória como desenvolvimento. CT-089 verifica a ausência de chave em disco; não equivale à proteção da memória contra o aluno. Inicialização automática do Windows, pipe, permissões instaladas e reinício real do computador dependem de T32/ambiente Windows de teste, conforme `P-07`.

### 7.8 Mock e ensaio com serviços reais

Mock em loopback, com fixtures sintéticas e comportamento programável para `201`, `200`, `202`, `429`, `503`, resposta perdida, indisponibilidade, blacklist inválida e troca de estado. Controles de falha pertencem somente ao mock/testes, não às rotas do cliente distribuído. Não simular esse servidor no ensaio declarado real.

No ensaio real, executar o código de protocolo/fila da aplicação Windows, não apenas um script que reproduza as chamadas. Usar PKCE real e API `01b0f3b` ou commit posterior registrado, PostgreSQL, RabbitMQ, Keycloak, MinIO, evidências, dashboard e proxy isolados. Confirmar eventos e alertas por `GET /sessions/{id}/events` com token de professor, sem acesso do cliente ao banco ou broker.

O issuer OIDC deve ser o mesmo para Windows e API, com descoberta e validação reais. O decoder atual da API usa descoberta por issuer; não presumir suporte a substituir apenas a URL JWKS. Uma opção de teste é proxy OIDC no namespace de rede da API, com mesma URI localhost e porta livre publicada só em loopback do host, sem alterar o arquivo hosts ou desabilitar TLS/validação. Validar esse arranjo antes do ensaio e registrar a configuração efetiva.

Falhas de rede/broker/IAM devem afetar somente o projeto de teste. Reinício de processo pode ser automatizado; reinício do Windows exige VM/máquina de teste disponível, sem reiniciar o computador de trabalho. Relatórios ainda sem executável e capturas da T25 ficam explicitamente BLOCKED, sem declarar E2E completo.

## 8. Critérios de aceitação

- CA-01: Dado login e aceite, o código válido envia inventário real e persiste os ids do `201`; `422` de código retorna ao formulário sem expor o código nos logs.
- CA-02: Sessão criada, ingresso pendente e troca pendente nunca habilitam produtores. A autorização real habilita somente até o prazo recebido; fim, recusa e substituição desabilitam.
- CA-03: Heartbeat usa a sequência gerada e a versão verificada; atualiza estado e prazo, conserva credenciais apenas em memória e não concorre com outra entrega de chave incompatível.
- CA-04: A blacklist real da API verifica em ES256/JCS; assinatura, conteúdo ou versão adulterados não substituem a última válida e geram a sinalização aprovada, com fallback dos sinais gerais.
- CA-05: Queda de rede, `429`, `503`, timeout e perda do `202` preservam os mesmos eventos. Reenvio não duplica registros na API e só confirma os ids aceitos.
- CA-06: Processo reiniciado retoma conexão e sequência sem código ou nova aprovação, mediante login quando necessário. Nova chave abre período correto; caminho offline segue a política aprovada sem guardar chave.
- CA-07: Remoção do fim das pendências não reduz o contador nem reaproveita sequência. Alteração/remoção detectável é sinalizada, sem prometer proteção contra restauração integral de arquivo fora do modelo aprovado.
- CA-08: `202` retira registros apenas da transmissão; payload confirmado é preservado antes do fim. Nenhuma falha permanente é convertida em descarte silencioso.
- CA-09: Somente HTTP autenticado comunica eventos; cliente não possui credenciais nem conexões diretas aos componentes internos. Logs, SQLite e temporários não contêm segredos.
- CA-10: Testes do mock/CI e ensaio real usam o protocolo e a fila implementados, com casos oficiais e limites registrados. Caso bloqueado não é marcado como aprovado.
- CA-11: Resultados apresentados a Murilo ao fim desta issue; aguardar aprovação antes da próxima. Commit, CI remoto, revisão e integração seguem o processo existente.

## 9. Estratégia de testes

Os testes locais e o ensaio real dos componentes disponíveis foram executados. Os estados abaixo distinguem o alcance observado dos casos completos ainda bloqueados; os critérios não foram reduzidos para acomodar as limitações. Nenhum resultado histórico da T16 é reaproveitado como aprovação da T24. Houve rodadas em 06/12, 07/12 e 08/12/2026; os relatórios, runtimes e manifestos não são versionados, e o resumo está na seção 12.

| Caso oficial / cenário | Verificação planejada | Estado |
| --- | --- | --- |
| CT-024 | Login/aceite, inventário real, `201` e ids; `422` volta para o código | PASS no protocolo e fixtures; inventário real e fluxo visual completo BLOCKED para VM |
| CT-030 | Queda e retorno com mesma conexão; eventos do servidor de desconexão/retorno | PASS: 60,228 s sem transporte; par central, horários, classificações, mesma conexão e participação aprovada conferidos por HTTP |
| CT-031 | Retomada sem novo código/aprovação; sequência e nova chave após reinício | PASS no reinício online do processo; reboot/offline BLOCKED: T32 |
| CT-034 | Blacklist assinada real, JCS e ES256; sem leitura de exemplo | PASS: assinatura real da API verificada no Rust |
| CT-035 | Nova versão recebida e aplicada; versão inválida não avança o pedido | PASS no mock; cenário real BLOCKED: alteração de preset durante sessão diverge de PT-PD-08 e da API atual |
| CT-055 | Evento produzido pelo cliente, `202`, consumo e consulta real | PASS: núcleo nativo, observação sintética, consumo Java e GET real |
| CT-056 | SQLite preserva e reenvia eventos durante interrupção | PASS para eventos; prints BLOCKED: T25 |
| CT-074 / NFR-20 | Cliente só fala HTTP autenticado; sem segredos ou acesso AMQP | PASS no código e ensaio; proteção de produção permanece T32 |
| CT-095 | Eventos anteriores ao fim aceitos depois; nenhuma nova coleta fora do prazo | PASS no ensaio final, após correção do relógio; sem alterar janela da API |
| CT-097 | Remover fim das pendências, reiniciar e verificar contador, lacuna e alerta | PASS na remoção de linhas e lacuna real; rollback integral/reboot BLOCKED: T32 |
| MQ-007 | Parar apenas o broker isolado; API `503`, fila intacta e recuperação real | PASS: broker real parado e recuperado |
| MQ-010 | Ausência de publisher confirm mantém lote; distinguir falha do confirm de perda do HTTP `202` | PASS: basic.ack real suprimido, API 503 e reenvio idempotente |
| NFR-06 | Queda, retorno e preservação; sem afirmar cobertura da fila de prints | PASS para eventos; prints BLOCKED: T25 |
| NFR-07 | Perder resposta depois de aceito e reenviar mesmo lote; uma persistência por id | PASS: 202 ambíguo no mock e entrega AMQP real repetida sem duplicação |
| NFR-21 | Vetor T16, mutação, sequência, troca de chave concorrente e reinício | PASS no núcleo; proteção completa/rollback de arquivo BLOCKED: T32 |
| NFR-29 | Rejeição, alerta aprovado e última lista válida/sinais gerais | PASS no mock e API real com P-03 local; registro universal em PR pendente |
| CT-089 | Procurar chave sintética conhecida no SQLite, arquivos, temporários e Registro; não imprimir a chave | PASS no alcance da execução atual: busca ativa e após fechar, SQLite/WAL, TEMP/TMP exclusivo, saída e HKCU/chaves Argos HKLM; sem segredos ou erros de leitura. Proteção da conta de produção permanece T32 |
| CT-098 | IAM indisponível após autenticação: monitoramento autorizado continua até o prazo | PASS: Keycloak real parado, token previamente validado |
| CT-099 | Expiração/renovação falha, novo login, mesma conexão e fila intacta | PASS com estado de expiração injetado e novo PKCE real; expiração natural de 5 h BLOCKED |
| CT-033 / RN-06 | Aprovação antes do início e troca pendente: zero eventos contínuos | PASS no núcleo e API real |
| CT-017 / CT-100 / NFR-24 | Prazo atualizado online, último prazo offline, relógio central e parada | PASS na mesma execução; reboot offline BLOCKED: T32 |
| Dados/limpeza | Confirmação antes do fim não remove payload; sem chave no estado de retomada | PASS; limpeza física de produção pertence à T32 |
| Regressão | `cargo fmt --all -- --check`; `cargo clippy --workspace --all-targets --locked -- -D warnings`; `cargo test --workspace --locked`; CI/cobertura existente | PASS na primeira rodada: 114 Windows, 12 Linux; complemento: 3 testes Python e 12 portáveis com Rust 1.95. CI remoto/cobertura pendentes |
| Ambiente real | Cliente Windows + serviços, sem substituir o cliente por adaptador sintético | PASS no núcleo de produção via adaptador nativo, 17 PASS/5 BLOCKED; snapshot/observações sintéticos, sem E2E visual/hardware |
| Prints e relatórios completos | Fluxos de T25/T23 e aplicação de relatórios ainda indisponíveis | BLOCKED, fora do escopo |

Para MQ-010, usar injeção/falha controlada de rede no caminho real de confirmação AMQP em ambiente isolado, sem modificar a API para responder sucesso artificial. Se o ambiente não permitir produzir essa falha, registrar BLOCKED. Derrubar somente a resposta HTTP do lote comprova idempotência, não ausência de publisher confirm.

## 10. Plano de implementação

- [x] Conferir issue, cliente, contratos e dependências; atualizar checkouts limpos de backend/infra preservando alterações locais.
- [x] Preparar esta spec e registrar divergências, propostas e critérios de teste.
- [x] Aprovar esta versão e decidir P-01 a P-07; registrar decisões universais por PR próprio quando necessário.
- [x] Isolar a implementação da T24, preservando a entrega local da T16 e seu vetor.
- [x] Implementar DTOs, HTTP reutilizável, estado autorizado e relógio central; testar negativos de período/proprietário.
- [x] Implementar provider de inventário conforme escopo aprovado e ingresso integrado às páginas.
- [x] Implementar ES256/JWKS, blacklist verificada e fallback/alerta aprovado.
- [x] Implementar SQLite, contador independente das pendências, períodos HMAC e recuperação transacional.
- [x] Implementar remetente, confirmação lógica e retentativas; ampliar argos-mock e testes significativos.
- [x] Integrar status/login e pontos de entrada dos produtores; verificar barreira de prazo e segredos.
- [x] Executar checks e ensaio real isolado dos componentes disponíveis, incluindo reinício do processo; registrar limites de reboot/T32 e demais casos bloqueados.
- [x] Atualizar spec e evidências para revisão de Murilo; nenhuma outra issue iniciada. A aprovação da entrega permanece pendente.

## 11. Dependências e decisões pendentes

| Item | Proposta concreta / decisão necessária | Estado |
| --- | --- | --- |
| P-01 · Inventário inicial | Implementar na T24 o snapshot pontual real exigido pelo ingresso: processos disponíveis, extensões Chrome/Edge e VS Code, monitores, interfaces e proxy. Reusar coletores existentes e manter módulos Windows separados; monitoramento contínuo permanece em T11/T18/T31. Falha em campo obrigatório bloqueia o ingresso com opção de tentar novamente; lista vazia só quando confirmada como vazia. Alternativa: depender primeiro do provider completo de T11/T31, mantendo ingresso real e conclusão da T24 bloqueados até sua entrega. | APROVADA: snapshot pontual implementado; ensaio em VM pendente |
| P-02 · Contador e remoção da fila | Contador em `stream_state`, fora do conjunto de pendências, transacional com a criação do evento, sem `MAX` ou reset ao confirmar. Detectar inconsistência e preservar diagnóstico. Isso cobre remoção de registros sem restauração do estado inteiro; rollback/substituição integral do arquivo exige proteção/recuperação adicional de T32. Se a exigência for contador em arquivo/armazenamento fisicamente separado, definir também o protocolo de commit/recuperação entre os dois antes de implementar, para não gerar lacunas em quedas normais. | APROVADA: contador separado das linhas pendentes; rollback integral depende de T32 |
| P-03 · Alerta de blacklist rejeitada | O catálogo não define `type` próprio. Proposta: usar o existente `client_tampering_detected`, `classification = alert`, `data.reason = blacklist_signature_invalid`, sem chave, lista completa ou acusação ao participante; deduplicar pela ocorrência da versão/conteúdo rejeitado. Confirmar semântica com o dono do contrato e registrar convenção em PR próprio na infra, ou aprovar outro mapeamento. Não criar type arbitrário nem reutilizar evento do servidor. | APROVADA LOCALMENTE; alerta testado; PR universal pendente |
| P-04 · Retomada offline e tempo | Na mesma execução, usar âncora central + relógio monotônico. Depois de reinício online, validar a mesma conexão por heartbeat. Para reinício offline, exigir contexto anteriormente autorizado, integridade do estado e mecanismo aprovado para preservar tempo/prazo; fila por si só não autoriza retomada. Não tratar UTC local ajustável como relógio central confiável. Definir integração com T32 e teste de reboot; sem mecanismo, sincronizar pendências e aguardar validação para habilitar produtores, registrando CT-031/CT-097 parcial. | APROVADA: retorno online implementado; reboot offline permanece BLOCKED |
| P-05 · Cache JWKS e espera | Cache em memória por até 5 minutos; `kid` desconhecido permite uma atualização, limitada a uma busca a cada 5 segundos; falha mantém fallback. Eventos: espera base 1 segundo, teto 30 segundos, sorteio e mínimo imposto por Retry-After. Heartbeat independente do backoff do lote. Valores configuráveis nos testes, sem alterar o contrato da API. | APROVADA E IMPLEMENTADA |
| P-06 · Capacidade da fila | Proposta: sem descarte automático nem limite artificial que elimine eventos; ler no máximo um lote de 50 por vez, sem carregar toda a fila em memória. Em falha de disco/SQLite cheio, recusar a confirmação local de novos eventos, preservar os existentes e expor a falha à interface/coordenação dos produtores. Retentativa limitada não pode consumir CPU em laço curto. Não prometer armazenamento ilimitado nem afirmar persistência dos fatos que não puderam ser gravados. Limites operacionais de disco e recuperação de produção devem ser validados com T32, sem importar política de descarte de prints. | APROVADA: sem descarte; falha de armazenamento sinalizada |
| P-07 · Conta e serviço de produção | Implementar protocolo/fila atrás da fronteira existente e testar em ambiente isolado; não considerar InProcessLink/diretório do aluno equivalentes à conta virtual. O aceite final de proteção, inicialização e reboot depende da T32. Aprovar integração incremental com esses casos explicitamente bloqueados, ou antecipar o mínimo de serviço/ACL em spec própria antes da conclusão da T24. | APROVADA: desenvolvimento integrado; conta/pipe/MSI de T32 pendentes |
| Cliente#8 | Código local testado e disponível; CI remoto/integração ainda pendentes. Continuidade para preparar T24 autorizada, sem tratar isso como merge da T16. | DISPONÍVEL LOCALMENTE |
| API/T15, T20, T54, T21 | Código de dependências consultado em 01b0f3b; ingresso, heartbeat, troca e consulta exercitados no ensaio real. | TESTADA NO ESCOPO DO ENSAIO |
| CT-035 real | O plano pede troca de regras durante sessão; PATCH só permite trocar preset antes do início, e editar preset não altera sessões existentes conforme PT-PD-08. Não mudar critério nem backend nesta issue. | BLOCKED para o cenário literal; revisão universal pendente |
| Treze regras do catálogo | Fonte universal ainda pede confirmação em instalações reais; não inventar reconhecimento de itens sem regra. | PENDÊNCIA EXTERNA conhecida; não declarar detecção completa |

Divergências registradas: a exclusão de parada na issue não dispensa RNF-24; a saída da fila após `202` não autoriza apagar payload antes do fim; SQLCipher mencionado nas issues antigas de setup não equivale a implementação presente nem substitui a proteção por conta de serviço. Não acrescentar criptografia de banco ou armazenamento de chaves no disco sem uma necessidade e decisão aprovadas.

## 12. Registro de implementação e validação

| Verificação | Observado | Estado |
| --- | --- | --- |
| Issue #12 e dependências | Escopo e 20 casos oficiais listados; API/T15 fechada e contratos disponíveis | PASS: inspeção documental |
| Atualização da infra | Avanço direto 1c7c20a → e06fef7; alteração local de postgres preservada | PASS: operação Git, sem teste funcional novo |
| Atualização do backend | Avanço direto 553db07 → 01b0f3b, checkout limpo; T54/T21 agora presentes | PASS: operação Git, sem teste funcional novo |
| Outros repositórios | Dashboard 20c9429 → b779cb9; relatórios fd5fbb7 → 5fe1a60; evidências d61e49a → ea98cad. Atualizações apenas de workflow de deploy; implementação local de evidências preservada | PASS: operações Git, sem deploy ou teste funcional novo |
| Cliente | Origin/develop continua 906dcb4; alterações da T16 e ZIP local preservados | PASS: inspeção do estado |
| Aprovação desta spec | Escopo incremental e P-01 a P-07 aprovados por Murilo em 06/12/2026; sem aprovação automática dos bloqueios ou das outras issues | PASS: autorização de implementação registrada |
| Código T24 | Ingresso, inventário pontual, heartbeat, autorização/prazo, ES256/JWKS, classificação, SQLite, HMAC, remetente e mock implementados | EM REVISÃO; limites da seção 9 preservados |
| Checks Windows | Formatação, Clippy com warnings negados e 114 testes passaram; parser PowerShell sem erros | PASS local; CI remoto pendente |
| Bibliotecas portáveis | 9 testes de common e 3 de regras passaram no Linux em rust:1-trixie | PASS; não constitui matriz MSRV |
| Ambiente real T24 | Primeira rodada argos-t24-a477021b e complemento argos-t24-29780e0c: núcleo nativo contra API/IAM/banco/broker/MinIO/evidências/dashboard/proxies; cada rodada com 17 PASS, 5 BLOCKED, código 0 | PASS no alcance executável; não é conclusão de todos os casos oficiais |
| Complemento CT-030/CT-089 | Interrupção real de 60,228 s com eventos centrais; busca sem correspondências em arquivos/temporários/saída e 35.521 chaves / 77.498 valores do Registro | PASS no alcance documentado em 07/12; sem exportação de valores pessoais |
| Mínimo Rust portável | 12 testes common/rules em Linux com rustc 1.95.0; fontes Rust do ensaio anterior preservados | PASS para essas bibliotecas; matriz Windows não executada |
| Falha temporal corrigida | Ensaio anterior mostrou ocorrência cerca de 10,3 ms após encerramento; limites separados de ocorrência/prazo e microssegundos corrigidos, com regressão e CT-095 real aprovado | PASS no ensaio final; API inalterada |
| Evidências | Relatório, runtime e manifesto sanitizados das rodadas de 06/12 e 07/12 produzidos localmente | Não versionados, por decisão do Murilo em 08/12/2026; valem os resumos desta tabela |
| Revisão documental | Diff sem erros, 14 seções, 20 casos oficiais, links locais, hashes e vetor normativo conferidos; artefatos sem JWT/PEM | PASS; avisos de conversão LF/CRLF do Git não alteram o vetor |
| Ajustes após revisão independente, 08/12/2026 | `422` com `errors[].field = events[i]…` separa só os eventos apontados (payload e HMAC preservados) e a fila segue; eventos pendentes de conexão anterior são enviados após novo ingresso; contexto encerrado restaurado no início não conduz a tela; heartbeat sem reter o estado durante a chamada e `409` tratado como conexão substituída; prazo vencido com sessão aberta continua consultando; pedido de ingresso abandonado libera o formulário; inventário lido por chamadas do Windows (`win_snapshot.rs`), sem `powershell.exe`, com saída igual à do script anterior na máquina de desenvolvimento. fmt, clippy, 128 testes Rust e 3 Python aprovados | PASS local. `tests/t24/run_real_api.py` reexecutado em 08/12/2026 com o código ajustado, projeto `argos-t24-90812904`: exit 0, 17 PASS e os mesmos cinco BLOCKED. O ensaio usa inventário sintético e não cobre o `422` com índices nem a leitura nativa do inventário, verificados só nos testes locais. A tabela da seção 7.6 foi ajustada em 08/12/2026, por decisão do Murilo, para separar o `422` que aponta os eventos recusados dos casos em que o lote inteiro fica suspenso |

### 12.1 Correção do limite de manifestos de extensões — 10/12/2026

Correção solicitada e autorizada por Murilo nesta conversa após o diagnóstico do
`503` local no ingresso. O `package.json` do GitLens 19.7.0 tinha 1.109.043 bytes,
acima do limite de 1 MiB do inventário. O mesmo teto no acompanhamento da T31
também impedia reconhecer essa extensão durante a sessão.

Na branch `fix/manifestos-extensoes-grandes`, o inventário e o acompanhamento usam
o mesmo limite de 8 MiB, definido em `extensions::MANIFEST_LIMIT`. A leitura
continua limitada a esse teto mais um byte para detectar excesso, com validação
de JSON e preservação da restrição de caminhos do inventário. Falhas continuam
impedindo um inventário incompleto. A versão do workspace passa a 0.1.1 para o
MSI corrigido substituir a instalação 0.1.0, com as mesmas URLs do Registro.
Nenhuma dependência de aplicação, contrato HTTP ou configuração de produção mudou.

Foram acrescentados quatro testes sintéticos: inventário com manifesto exatamente
no novo limite, recusa de um byte acima, recusa de JSON inválido e acompanhamento
de uma extensão com manifesto maior que 1 MiB. Uma sonda ignorada na suíte padrão
(`this_machine_yields_a_complete_inventory`) permite executar o inventário real
somente por solicitação do operador, sem imprimir seus dados nem enviá-los à API.

| Verificação | Resultado |
| --- | --- |
| `cargo fmt --all -- --check` | PASS |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | PASS na versão 0.1.1 |
| `cargo test --workspace --locked` | PASS antes da mudança de versão. A primeira repetição na 0.1.1 falhou durante o build por falta de espaço em disco, sem resultado de testes; a repetição com `CARGO_INCREMENTAL=0` e `-j 1` passou: 326 testes, zero falhas e uma sonda real ignorada por padrão |
| `cargo test -p argos-collectors this_machine_yields_a_complete_inventory --locked -- --ignored --nocapture` | PASS nesta máquina após a correção, com o GitLens instalado; sem saída do inventário ou envio à API |
| `cargo build --release --locked -j 1 -p argos-client -p argos-update` | PASS, executáveis otimizados 0.1.1 |
| `installer/build-msi.ps1 -Output target/msi/argos-client-0.1.1.msi` | PASS, WiX 7.0.1 do pacote oficial NuGet executado em diretório temporário com o runtime .NET já instalado; sem instalação global de ferramentas |
| `installer/check-msi.ps1 -Msi target/msi/argos-client-0.1.1.msi -Version 0.1.1` | PASS, 23 conferências. SHA-256 do MSI: `7530626218b9e6b357d36f4c712b7a392014316b77e8585c602f79d3ce0fb105` |
| `objdump -p target/release/argos-client.exe` e `argos-update.exe` | Imports somente de DLLs do Windows; sem dependência de DLL do MinGW junto ao MSI |
| `git diff --check` | PASS |

A sonda local comprova a coleta; o ingresso autenticado em produção e a instalação
do novo MSI ainda precisam de verificação humana. Os bloqueios anteriores da T24
e as pendências da T32 permanecem registrados nas respectivas specs.

Na continuação de 10/12, Murilo autorizou reaplicar esta correção na branch
`feat/instalador-msi` ("1 faça, 2 faça"), junto da correção concorrente de CA-12.
O stash original foi preservado. A validação conjunta passou em formatação, clippy
e 336 testes, com uma sonda real ignorada, e gerou um novo MSI 0.1.1, com atualizador
versionado e reserva entre prova e instalação. O pacote anterior da tabela acima
foi substituído pelo novo artefato: hash, comandos e limitações estão na
[SPEC-015, seção 12.11](015-protecao-horario-limite-e-instalador.md#1211-correções-autorizadas-de-ca-12-e-gitlens-10122026).

## 13. Definition of Done

- [ ] Spec e decisões necessárias aprovadas; divergências compartilhadas registradas no repositório dono.
- [ ] Escopo implementado, sem dados fictícios no inventário de produção ou coleta fora do período.
- [ ] Casos aplicáveis executados, com evidências sanitizadas, incluindo cliente real e serviços completos disponíveis.
- [x] Limites de T32 e demais dependências registrados; não declarar a issue completa enquanto critérios obrigatórios permanecerem bloqueados.
- [ ] Checks e CI remoto aprovados; documentação atualizada e revisão humana concluída.
- [ ] Integração em develop conforme processo; sem commit/push/assinatura ou fechamento automático.
- [ ] Relatório apresentado a Murilo e aprovação de continuidade recebida antes da próxima issue.

## 14. Referências

- [Issue #12](https://github.com/Argos-Exam-Monitor-System/argos-client/issues/12), [SPEC-008](008-vetor-hmac.md) e [avaliação das pendências](../avaliacao-pendencias-cliente.md).
- [Proposta local de alerta](../contratos/012-alerta-blacklist-proposta.md).
- Fonte de verdade em [argos-infra/docs/project](https://github.com/Argos-Exam-Monitor-System/argos-infra/tree/e06fef70920430bbd4f8022363a3d6b1e58b9f7a/docs/project): registro de decisões, contratos de identidade, blacklist e eventos/integridade, requisitos, arquitetura e Plano de Testes v5.6.
- Backend [01b0f3b](https://github.com/Argos-Exam-Monitor-System/argos-backend/tree/01b0f3bf3b4bc2298960013386a88340bff29d2a): specs 013 (ingresso), 014 (heartbeat), 015 (eventos), 028 (troca) e 018 (consulta/SSE); OpenAPI e DTOs/rotas de implementação.
- [AGENTS.md da infra](https://github.com/Argos-Exam-Monitor-System/argos-infra/blob/e06fef70920430bbd4f8022363a3d6b1e58b9f7a/AGENTS.md): aprovação explícita da spec antes de implementar; preservação de dados e revisão humana.
