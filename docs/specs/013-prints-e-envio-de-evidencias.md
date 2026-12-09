# SPEC-013 — T25 · Prints, fila de prints e envio ao Serviço de Evidências

## Metadados

| Campo | Valor |
| --- | --- |
| Identificador | SPEC-013 |
| Repositório / issue | argos-client / [#13](https://github.com/Argos-Exam-Monitor-System/argos-client/issues/13) (T25), com a validação conjunta do argos-evidence ([#1](https://github.com/Argos-Exam-Monitor-System/argos-evidence/issues/1), T22, integrada) |
| Tarefa | Print da tela no alerta, fila própria de prints e envio ao Serviço de Evidências, testados contra o serviço real |
| Tipo / status | feat / EM REVISÃO |
| Versão / data | 0.1 / 09/12/2026 |
| Responsável | Murilo (@murlokfs) |
| Dependências formais | argos-evidence#1/T22 integrada; backend#15/T23 integrada (aviso, estados e `evidence_event_missing`); no cliente, T24 (fila e token da prova) e T11, T18 e T31 (pedido de print) integradas em `develop` |
| Branch de implementação / destino | feat/prints-e-envio-de-evidencias / develop |
| Bases conferidas | cliente d5073e2; infra 210d180; backend 5d99acd; evidências c9a51a2 |
| Aprovação | Aprovada pelo Murilo em 09/12/2026, na versão 0.1, com a resposta "ok" ao pedido de aprovação. As propostas P-01 a P-11 ficam aceitas como recomendadas |

## 1. Contexto

Os modos de coleta já dizem quando um alerta pede print (`Finding.capture`). Hoje o monitor descarta esse pedido e grava o evento sem evidência (comentário em `crates/argos-client/src/monitor.rs`). O resto do caminho já existe:

- o evento tem `evidence_id` e `evidence_sha256`, que entram no fim do HMAC (`0412-HMAC`);
- o token da prova chega em todo heartbeat e fica só em memória (T24);
- a fila local é um SQLite com os eventos, que sobrevive a reinício;
- o Serviço de Evidências recebe `POST /evidence/{evidence_id}` com o token da prova e o `X-Argos-Sha256`, grava no MinIO e avisa a API (T22);
- a API consome o aviso, liga a evidência ao evento e mantém os estados `pending`, `received`, `received_late`, `inconsistent` e `not_received` (T23).

Na SPEC-001 do argos-evidence, o envio pelo cliente real (CT-073 completo) e o ensaio do sistema inteiro estão BLOCKED à espera da T25. "Junto ao serviço de evidências" é entendido assim: fazer a T25 no cliente e fechar esses ensaios contra o serviço real. O serviço só muda se o ensaio achar defeito, e nesse caso em PR próprio no argos-evidence.

## 2. Objetivo

Ao final desta entrega, o cliente:

1. tira um print da tela inteira, com todos os monitores, quando um alerta pede, e só com o monitoramento autorizado;
2. grava o print junto com o evento que o declara, na mesma transação;
3. envia o print ao Serviço de Evidências, um por vez, depois que a API aceitou o evento, e continua depois de falha de rede, queda do serviço ou reinício;
4. para de tentar quando a autorização de envio acaba, 10 minutos depois do fim, e não deixa imagem no computador além do necessário.

## 3. Escopo

- **Captura:** todos os monitores numa imagem só, em JPEG com qualidade 80, até 1920 px de largura e até 2.000.000 bytes.
- **Identificação:** `evidence_id` (UUID) e SHA-256 gerados antes de gravar. Os dois vão no evento; o hash vai também no cabeçalho `X-Argos-Sha256` do envio (`0312-Q1`).
- **Fila de prints:** tabela própria no SQLite da fila, separada da tabela de eventos.
- **Envio:** rota, token, tratamento de cada resposta, `Retry-After`, ordem e prioridade dos eventos.
- **Prazos e limites:** reinício, fim do prazo de envio, limite de espaço e momento de apagar a imagem.
- **argos-mock:** ganha a rota do Serviço de Evidências, para os testes do cliente e para o monitor ao vivo.
- **Ensaio contra a pilha real:** mesmo arranjo da T24, com print sintético. Ensaio com a captura real feito por você.
- **Reflexo no argos-evidence:** atualização do registro da SPEC-001 com os casos que dependiam da T25, em PR próprio.

## 4. Fora do escopo

| Item | Onde fica |
| --- | --- |
| O serviço (T22) e os estados na API (T23) | Já integrados. Só ajuste se o ensaio achar defeito, em PR no repositório dono |
| Separar a captura (conta do aluno) do envio (serviço do Windows), como pede o `PT-PD-06` | T32. Aqui a captura e o envio rodam no processo atual, como a coleta |
| Limpeza geral dos eventos confirmados ao fim da sessão (RNF-27, NFR-27) | Limpeza da fila (T24/T32). Aqui só as imagens dos prints |
| Proteção dos arquivos da fila contra o próprio aluno | T32 |
| Legibilidade com dois monitores reduzidos a 1920 px (NFR-28, `PD-17`) | Teste manual seu. Os computadores do laboratório têm um monitor só (`PT-PD-17`) |
| Print de alerta do servidor | Não existe: alerta do servidor não tem print (`PD-01`) |

## 5. Rastreabilidade

| Fonte | Relação |
| --- | --- |
| RF-36, RN-13, RN-15, RNF-03 | Print no alerta, só no período autorizado |
| RF-38, RNF-07, RNF-15 | Fila durante a interrupção, reenvio sem duplicar e vínculo com o evento |
| RNF-13, RNF-14 | Envio só ao Serviço de Evidências, com o token da prova, sem credencial de armazenamento |
| RNF-22, `PT-PD-04` | Hash conferido pelo serviço (envio) e pela API (evento) |
| RNF-24, RN-18, `PT-PD-02`, `014-Q-08` | Envio até 10 min depois do fim, só de print de evento anterior ao fim |
| RNF-26, `PT-PD-07`, `CLI-007-P-11`, `CLI-009-P-02`, `CLI-009-P-04` | Quando o print sai e uma evidência por evento |
| RNF-27 | Remoção do que já foi confirmado (P-03) |
| RNF-28, `PT-PD-17` | Formato, largura e tamanho |
| `0312-Q1`, `0312-Q2`, `0412-HMAC`, `INF-I2`, `INF-I3` | Cabeçalho do hash, limite de envios por minuto, hash protegido pela cadeia, rota `/evidence` e corpo de até 3 MB no proxy |
| CT-054, CT-056, CT-073, EVD-001, EVD-002, EVD-005, EVD-006, EVD-007, EVD-016, EVD-018, EVD-021, NFR-14, NFR-26, NFR-28, TRN-15 | Casos da issue (seção 9) |
| EVD-019, EVD-022 | Janela oculta da captura e alertas simultâneos, cobertos de passagem |

## 6. Regras de negócio

1. O print sai só em alerta que pede captura, pelas regras já aprovadas: janela do item em foco, no máximo um a cada 2 min por item, nenhum no bloqueio de sessão. E só com o monitoramento autorizado (RN-15). Fora disso não há captura.
2. Uma evidência por evento. Nova captura do mesmo item é um novo evento (`PT-PD-07`). Imagens iguais em eventos diferentes são aceitas, porque o hash não é único.
3. O evento declara `evidence_id` e `evidence_sha256`, protegidos pelo HMAC.
4. O cliente nunca fala com o MinIO nem com o RabbitMQ: só com o Serviço de Evidências, pelo token da prova da conexão (RNF-14).
5. O envio vale até 10 min depois do fim e só para print de evento ocorrido antes do fim (RN-18).
6. O cliente envia o hash gravado na hora da captura, nunca recalculado do arquivo guardado. Assim, imagem alterada no disco é recusada pelo serviço (`422`), em vez de seguir com hash novo.

## 7. Requisitos técnicos

### 7.1 Organização

| Peça | O que muda |
| --- | --- |
| `argos-collectors` | `win_capture.rs` novo: captura e JPEG. A trait `Machine` ganha `capture()`, que devolve o JPEG com largura e altura, ou nada. A máquina falsa dos testes devolve um JPEG sintético |
| `argos-client/monitor.rs` | Ao ver `finding.capture`, pede uma captura e manda o print junto com a observação. Uma captura por varredura, dividida entre os achados dela (P-08) |
| `argos-client/agent` | `record` aceita o print. Evento e print são gravados na mesma transação. Novo envio de prints no mesmo laço do envio de eventos |
| `agent/store.rs` | Tabela `evidences` (7.3) |
| `agent/api.rs` | Chamada `POST /evidence/{id}` |
| `argos-mock` | Rota do Serviço de Evidências, com o mesmo contrato e falhas programáveis |
| `examples/live_monitor.rs` | Mostra o print recebido pelo `argos-mock` (só o tamanho, sem conteúdo). As dimensões aparecem no `capture_probe` |

As regras (`argos-rules`) não mudam: elas já decidem quando o print sai.

### 7.2 Captura

- **Área:** a tela virtual, que junta todos os monitores. A thread da captura declara reconhecimento de DPI por monitor, para a escala da tela não cortar a imagem.
- **Como:** cópia da tela pelo GDI para um bitmap de 32 bits; redução proporcional até 1920 px de largura (nunca amplia); JPEG com qualidade 80 pelo WIC, o componente de imagens do próprio Windows (P-01).
- **Tamanho:** acima de 2.000.000 bytes, o JPEG é refeito com qualidade 70, 60, 50 e 40. Se ainda não couber, o evento segue sem print (P-02).
- **Janela oculta da captura:** não aparece na imagem. É o esperado do EVD-019: o evento traz o processo e a posição da janela.
- **Falha da captura:** área de trabalho segura (UAC), sessão bloqueada ou erro do GDI. O evento segue sem print, e o log diz só que a captura falhou.
- **Tempo:** medido no ensaio, separado do tempo da varredura. Meta: menos de 300 ms por captura em 1920×1080.

### 7.3 Gravação

- `evidence_id` é um UUID v4. O SHA-256 é o dos bytes do JPEG, em hexadecimal minúsculo.
- Tabela `evidences`, no mesmo arquivo `events.sqlite3`:

| Coluna | Conteúdo |
| --- | --- |
| `id` | `evidence_id` |
| `connection` | Conexão do evento, que define o token usado no envio |
| `event_id` | Id do evento que declara o print |
| `sha256`, `size` | Hash e tamanho gravados na captura |
| `image` | O JPEG. Fica vazio quando a imagem é apagada (P-03) |
| `state` | 0 aguardando envio; 1 recebido; 2 recusado em definitivo; 3 descartado por espaço; 4 vencido |

- **Mesma transação:** o evento e o print entram juntos, ou nenhum dos dois. Ficam no mesmo arquivo porque, com WAL, uma transação entre dois arquivos SQLite não é atômica.
- **O print nunca derruba o evento:** se a gravação com o print falhar (por exemplo, disco cheio), o evento é gravado sem ele.
- **Evento que virou registro na gravação:** se a blacklist mudou entre a leitura e a gravação e o evento deixou de ser alerta, o print é descartado e o evento segue sem ele. Hoje esse evento seria recusado como inválido (P-11).
- **Limite de espaço:** soma das imagens guardadas de até 500 MB. Passou disso, as mais antigas ainda não enviadas são descartadas (P-05).

### 7.4 Envio

- **Endereço:** a mesma origem da API, no caminho `/evidence/{evidence_id}` (`INF-I2`: um domínio só). Em desenvolvimento sem proxy, `ARGOS_EVIDENCE_BASE_URL` substitui, com as mesmas regras do endereço da API: `https`, ou `http` só em `localhost`, sem usuário, senha, consulta ou fragmento (P-06).
- **Pedido:** `POST` com o JPEG no corpo e os cabeçalhos `Content-Type: image/jpeg`, `Authorization: Bearer <token da prova>` e `X-Argos-Sha256: <hash gravado>`. Sem seguir redirecionamento; 3 s para conectar e 30 s no total.
- **Ordem:** um print por vez, do mais antigo ao mais novo, da conexão atual, só depois que a API aceitou o evento que o declara (P-07).
- **Prioridade:** os eventos vão primeiro. O print sai na volta do laço de envio em que não houve evento a mandar.
- **Token:** o da conexão do print. Print de conexão anterior não sai, porque o token dela não existe mais em memória (L-02).
- **Respostas:**

| Resposta | O que o cliente faz |
| --- | --- |
| `201`, `200` | Recebido: estado 1 e imagem apagada (P-03). O `200` é o reenvio de um print já gravado, por exemplo quando a resposta anterior se perdeu (EVD-021) |
| `401` | Token recusado: espera o heartbeat trazer outro e tenta com ele. O mesmo token não é usado de novo para esse print |
| `429`, `503`, outros `5xx`, outros códigos, sem rede ou tempo esgotado | Tenta de novo depois do `Retry-After`, com espera crescente até 30 s, como nos eventos |
| `400`, `403`, `409`, `413`, `415`, `422` | Recusa definitiva: estado 2 e imagem apagada. Com o monitoramento autorizado, gera um evento de integridade (P-04, P-10) |

- **Prazo:** o envio para quando o horário estimado do servidor passa do horário-limite mais 10 min, que é o `exp` do token (`014-Q-08`). Os prints ainda pendentes dessa conexão vencem: estado 4 e imagem apagada. A API mostra "não recebida".
- **Reinício:** a fila sobrevive. No período da prova, o heartbeat traz um token novo da mesma conexão e o envio continua. Depois do fim, a API não entrega token novo, e o que não saiu antes do reinício não sai mais (L-01).

### 7.5 Dados e privacidade

- O print é a tela inteira do aluno. Ele vai só para a fila local e para o Serviço de Evidências, nunca para log, saída do cliente ou relatório de ensaio. O log traz só contagens e códigos de resposta.
- O token da prova nunca é gravado em disco nem em log.
- A imagem é apagada assim que o print é recebido, recusado, descartado ou vence (P-03). A linha fica, com id, hash e estado, até a limpeza geral da fila.
- Nos meus ensaios, o print é sintético: o próprio codificador gera o JPEG a partir de uma imagem desenhada, sem ler a tela. A captura real da sua tela só roda quando você executa (P-09).

### 7.6 argos-mock e monitor ao vivo

- O argos-mock ganha `POST /evidence/{id}`. Ele confere o token sintético, o `Content-Type`, o hash, o tamanho e o começo do JPEG, e responde `201`, `200`, `409` ou `422` como o serviço. Falhas programáveis: `503`, `429` com `Retry-After` e resposta perdida.
- O `live_monitor` mostra "print recebido pelo serviço", só com o tamanho, sem conteúdo. Largura, altura e tempo de cada captura aparecem no `capture_probe`, que não grava a imagem.

### 7.7 Ensaio contra a pilha real

- `tests/t25/` reaproveita o arranjo da T24: `compose.yaml` da infra, overlay de integração do argos-evidence e overlay da T24. API, Keycloak, PostgreSQL, RabbitMQ, MinIO, Serviço de Evidências, painel e proxy, todos reais, num projeto Compose isolado, com dados sintéticos e sem `down -v`.
- O cliente roda nativo no Windows, com o `Agent` real e prints sintéticos. O adaptador é o `protocol_probe` da T24, que ganha os comandos de print, em vez de um exemplo novo que repetiria o login e o ingresso.
- O ensaio confere:
  - o print baixado pela API (`GET /api/v1/evidence/{id}/content`) tem o mesmo hash, e a chave no MinIO é `sessoes/{sessão}/{participação}/{id}.jpg`;
  - o estado do print na API fica `received`;
  - o serviço caído e depois religado;
  - a resposta perdida;
  - o `429`;
  - o reinício do cliente;
  - o fim da sessão com print pendente e envio dentro dos 10 min (`received_late`);
  - o vencimento depois dos 10 min, com espera real;
  - a auditoria de que o cliente não tem credencial do MinIO nem do RabbitMQ.

## 8. Critérios de aceitação

- **CA-01.** Alerta que pede print, com o monitoramento autorizado, gera um evento com `evidence_id` e `evidence_sha256` e uma linha na fila de prints com o mesmo hash, na mesma transação.
- **CA-02.** Sem monitoramento autorizado (antes da aprovação, depois do fim, sessão bloqueada) não há captura (TRN-15).
- **CA-03.** O JPEG tem até 1920 px de largura e até 2.000.000 bytes e começa com a marca de JPEG. Com dois monitores, a imagem contém os dois.
- **CA-04.** O print chega ao Serviço de Evidências real, aparece no MinIO na chave da sessão e a API o marca como recebido.
- **CA-05.** Com o serviço fora ou sem rede, o print fica na fila. Quando o serviço volta, ele é enviado, ligado ao mesmo evento (EVD-005, EVD-006, CT-056).
- **CA-06.** Resposta perdida depois da gravação: o reenvio recebe `200` e não há segundo objeto (EVD-021).
- **CA-07.** O print sobrevive ao reinício do cliente no período da prova.
- **CA-08.** Print de evento anterior ao fim, enviado depois do fim e dentro dos 10 min, é aceito. Depois disso o cliente para e apaga a imagem, e a API mostra "não recebida" (EVD-016).
- **CA-09.** O cliente não tem credencial nem endereço do MinIO ou do RabbitMQ (CT-073, EVD-007, NFR-14).
- **CA-10.** Item que continua ativo gera um novo evento com print próprio só depois de 2 min (EVD-018, NFR-26). Já coberto pelas regras da T11 e da T18; aqui, conferido com o print.
- **CA-11.** Nenhum print, token ou endereço vai para log ou saída do cliente.
- **CA-12.** Formatação, clippy e testes verdes no CI.

## 9. Estratégia de testes

| Caso | Como é verificado | Quem roda |
| --- | --- | --- |
| CT-054, EVD-001, EVD-002 | Teste do monitor com máquina falsa (print sintético) e ensaio real com print sintético. Captura real da tela: ensaio com o provocador abrindo um item da blacklist | Eu; a captura real, você |
| CT-056, EVD-005, EVD-006 | Teste do agente com o argos-mock fora e de volta; ensaio real com o serviço parado e religado | Eu |
| CT-073, EVD-007, NFR-14 | Auditoria do executável, da fila e da configuração do cliente; o único destino do print é `/evidence` | Eu |
| EVD-016 | Ensaio real: fim da sessão com print pendente; envio dentro dos 10 min; vencimento depois dos 10 min | Eu |
| EVD-018, NFR-26 | Teste das regras (já existe) e teste do monitor com print em cada repetição | Eu |
| EVD-021 | argos-mock com resposta perdida; ensaio real com o proxy de falhas cortando a resposta | Eu |
| NFR-28 | Teste do codificador (largura, tamanho, formato); dois monitores e legibilidade, manual | Eu; os dois monitores, você |
| TRN-15 | Teste do monitor sem autorização; ensaio real antes da aprovação e depois do fim | Eu |
| Limite de espaço, recusa definitiva, `401`, `429`, `Retry-After`, prazo | Testes do agente com o argos-mock e relógio controlado | Eu |

Os casos marcados ficam na seção 12 com PASS, ou "não verificado" com o motivo.

## 10. Plano de implementação

1. Captura e JPEG em `argos-collectors`, com sonda de forma (largura, altura, bytes, tempo) que não grava a imagem.
2. Tabela de prints e gravação na mesma transação do evento, com testes da fila.
3. Envio, prazo, limite de espaço e limpeza da imagem no agente, com testes contra o argos-mock.
4. Ligação no monitor e no `live_monitor`.
5. Ensaio contra a pilha real (`tests/t25/`).
6. README, esta spec com resultados e limitações, e o registro da SPEC-001 no argos-evidence.
7. Commits em partes e PR para `develop` quando você pedir, mencionando a #13, sem assinatura minha.

## 11. Decisões e propostas

### Propostas (aceitas como recomendadas na aprovação de 09/12/2026)

| Id | Assunto | Recomendado | Alternativa |
| --- | --- | --- | --- |
| P-01 | Como capturar e gerar o JPEG | Só a biblioteca `windows`, que já está no projeto: GDI para copiar a tela e WIC para reduzir e gerar o JPEG. Nenhuma dependência nova, como na T18 | `xcap` e `image`, que o `Cargo.toml` já lista como planejadas para a T25: menos código com `unsafe`, mais crates no executável |
| P-02 | JPEG acima de 2 MB | Refazer com qualidade 70, 60, 50 e 40. Se não couber, evento sem print | Reduzir a largura em vez da qualidade |
| P-03 | Quando apagar a imagem | No `201` ou `200`, como pede a issue. A RNF-27 é lida como o prazo máximo: depois da confirmação e do fim, nada pode ficar | Guardar até o fim da sessão e apagar tudo junto |
| P-04 | Recusa definitiva do print | Evento `client_tampering_detected` com `reason` `evidence_refused` e `data` `{"reason", "evidence_id", "status"}`, só com o monitoramento autorizado. O `reason` novo vai para o contrato num PR de `docs/project` | Sem evento: só o estado na fila. A API mostra "não recebida" |
| P-05 | Limite de espaço | 500 MB de imagens guardadas. Passou, descarta as mais antigas não enviadas. O descarte fica registrado na fila (estado 3) e numa linha de log com a quantidade, sem ids. Sem evento, porque não é adulteração | Outro valor |
| P-06 | Endereço do serviço | Derivado do endereço da API: `/evidence` na mesma origem. `ARGOS_EVIDENCE_BASE_URL` só para desenvolvimento | Variável obrigatória |
| P-07 | Ordem entre evento e print | O print sai só depois que a API aceitou o evento. Evita o alerta `evidence_event_missing` por ordem de chegada. Consequência: com a API fora e o serviço no ar, o print espera | Enviar o print sem esperar o evento |
| P-08 | Vários alertas na mesma varredura | Uma captura só, com um `evidence_id` por evento (EVD-022) | Uma captura por alerta |
| P-09 | Captura real nos testes | Eu uso só print sintético. O ensaio com a captura real e o de dois monitores ficam com você | Eu rodo a captura real, imprimindo só largura, altura, bytes e tempo, sem gravar a imagem |
| P-10 | `403` do serviço | Recusa definitiva: no serviço, `403` quer dizer id já ligado a outra conexão. Diverge da issue (V-02) | Tratar como `401` |
| P-11 | Print declarado em evento que virou registro na gravação | O print é descartado e o evento segue sem ele | Recusar o evento, como hoje |

### Divergências registradas

| Id | Divergência | Encaminhamento |
| --- | --- | --- |
| V-01 | A issue diz "`201`/`200` apaga". A RNF-27 fala em remover depois da confirmação e do fim | P-03 |
| V-02 | A issue manda pegar o token renovado no `401` e no `403`. No serviço, o `403` é recusa definitiva | P-10 |
| V-03 | A issue manda gerar "evento de integridade" no `400`/`409`/`422`, sem `type` definido no contrato. O `413` e o `415` não aparecem | P-04 |
| V-04 | A issue pede limite de espaço sem dizer o valor | P-05 |
| V-05 | A RF-38 pede sincronizar depois do restabelecimento. Depois do fim, um reinício perde o token, que fica só em memória, e a API não entrega outro | L-01 |
| V-06 | Encerrar a sessão antes da hora não muda o horário-limite. O token da prova vale até o horário-limite + 10 min, mas a API só aceita o print até o encerramento + 10 min. Com encerramento antecipado, o cliente ainda pode enviar depois da janela da API. Pela leitura do código do backend, nesse caso o serviço grava, a API recusa o aviso como fora da janela e o print fica "não recebido". O heartbeat não traz a hora do encerramento, então o cliente segue o prazo do token | Já decidido: a D-01 da SPEC-001 do argos-evidence e a `014-Q-08` do backend dizem que o encerramento antecipado não revoga o token e que a API (T23) confere o prazo efetivo. Sem mudança no cliente; fica registrado como consequência |

### Reflexos em outros repositórios

- **argos-infra/docs/project:** o `reason` `evidence_refused`, se a P-04 for aceita, e as decisões desta spec, em PR próprio com a sua revisão.
- **argos-evidence:** registro da SPEC-001 (seções 9 e 12) com CT-073 completo e o ensaio do sistema inteiro, em PR próprio.
- **argos-backend:** nenhuma mudança prevista.

### Limitações conhecidas

- **L-01.** Reinício depois do fim: os prints não enviados antes do reinício não saem mais, porque o token fica só em memória e a API não emite outro depois do fim.
- **L-02.** Print de conexão anterior (troca de computador ou novo ingresso) não sai: o token é de outra conexão.
- **L-03.** Captura e envio rodam no processo da bandeja até a T32.
- **L-04.** A fila não tem proteção contra o próprio aluno até a T32. A imagem alterada é recusada pelo hash, mas a fila apagada só é percebida em parte.
- **L-05.** Dois monitores Full HD lado a lado viram 1920×540. A legibilidade (`PD-17`) fica para o seu teste manual.

## 12. Registro de implementação e validação

### 12.1 O que foi feito

- **Captura (`argos-collectors/src/win_capture.rs`):**
  - GDI copia a tela virtual inteira e reduz direto para até 1920 px de largura, com `HALFTONE`;
  - WIC gera o JPEG, de 80% até 40% de qualidade, até caber em 2.000.000 bytes;
  - a thread fica com DPI por monitor durante a captura;
  - nenhuma dependência nova (P-01, P-02).
- **Fila (`agent/store.rs`):**
  - tabela `evidences` no mesmo arquivo dos eventos;
  - o evento e o print entram na mesma transação, com o hash conferido na gravação;
  - limite de 500 MB, descartando os mais antigos que esperam envio (P-05);
  - estados: esperando, recebido, recusado, descartado e vencido. Fora "esperando", a imagem é apagada.
- **Agente (`agent/engine.rs`, `agent/api.rs`):**
  - `record_with_print` e `flush_prints`;
  - o print sai depois do evento aceito (P-07), na volta do envio em que não houve evento;
  - `401` espera outro token; recusas definitivas viram alerta `evidence_refused` (P-04, P-10); o resto tenta de novo com `Retry-After`;
  - vence em horário-limite + 10 min;
  - endereço na origem da API, com `ARGOS_EVIDENCE_BASE_URL` só para desenvolvimento (P-06).
- **Monitor:** uma captura por varredura, dividida entre os alertas dela, com o tempo medido à parte (P-08).
- **Ferramentas:**
  - `capture_probe` mostra a forma da captura real sem gravá-la;
  - o `live_monitor` mostra os prints e as capturas;
  - o `argos-mock` ganhou `POST /evidence/{id}` com falhas programáveis;
  - o `protocol_probe` ganhou `record_print` e `flush_prints`, com print sintético.
- **Ensaio real:** `tests/t25/run_real_evidence.py` e o overlay `tests/t25/compose.integration.yaml`. O overlay dá à API o usuário só de leitura do MinIO, que os overlays da T22 e da T24 não traziam: sem ele, o download do professor e a conferência de "recebida com atraso" e "não recebida" respondem `503`.

### 12.2 Comandos e resultados (09/12/2026)

| Comando | Resultado |
| --- | --- |
| `cargo fmt --all -- --check` | PASS |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | PASS, sem avisos |
| `cargo test --workspace --locked` | PASS, 266 testes, nenhum falhando. 21 são novos: 4 do codificador, 2 da fila, 1 da API, 2 do monitor e 12 do envio (`tests/prints.rs`) |
| `python tests/t25/run_real_evidence.py`, projeto `argos-t25-8020a890` | Exit 0: 11 PASS e 2 BLOCKED (12.3) |

O ensaio rodou sobre cópias do `develop` remoto, montadas fora dos diretórios de trabalho:
- infra d843036;
- backend 5d99acd;
- evidências c9a51a2;
- painel b473ee5;
- cliente d5073e2 com as mudanças desta spec.

Duas execuções anteriores falharam por causa do arranjo do ensaio, não do cliente nem do serviço:
- `argos-t25-dd281d5e`: a senha sintética sorteada começou com `-`, e o `mc` do provisionamento do MinIO a leu como opção. O ensaio passou a usar senhas hexadecimais. O executor da T24 sorteia do mesmo jeito e pode falhar de vez em quando: fica registrado aqui, sem mudança nesta spec.
- `argos-t25-21b55da3`: o download pela API respondeu `503` sem o usuário de leitura do MinIO. Daí veio o overlay da T25.

Os projetos ficaram parados, com os volumes preservados.

### 12.3 Ensaio contra a pilha real

| Caso | Resultado |
| --- | --- |
| Ambiente: cliente Windows nativo, API, Keycloak, PostgreSQL, RabbitMQ, MinIO, Serviço de Evidências, painel e proxy reais | PASS |
| TRN-15, CA-02: antes da aprovação e depois do fim, `record_print` é recusado e nada entra na fila | PASS |
| CA-01, CA-04, CT-054: print sintético de 640×360 (12.911 bytes) recebido. O evento traz `evidence_id` e `evidence_sha256`, e a API mostra `received` com o mesmo hash. O JPEG baixado pela API tem o mesmo SHA-256. A chave em `evidencias.storage_key` é `sessoes/{sessão}/{participação}/{id}.jpg` | PASS |
| CA-05, EVD-005, EVD-006, CT-056: com o serviço parado, o print fica na fila e a API mostra `pending`. Com o serviço religado, ele sai e fica `received` | PASS |
| CA-06, EVD-021: o proxy de falhas deixa o serviço gravar e devolve `503` ao cliente. O reenvio recebe `200` do serviço (sequência 201, 200) e a API mostra `received`. Não contei os objetos no MinIO; o `200` é a resposta idempotente do serviço, que não grava de novo (SPEC-001) | PASS |
| `429` com `Retry-After: 2`: uma nova tentativa imediata não sai. Depois de 2 s, sai e fica `received` | PASS |
| CA-07: o cliente reinicia com o print na fila; o print continua lá e sai depois do primeiro heartbeat | PASS |
| P-04, P-10: imagem alterada no SQLite sintético, com o cliente fechado. O serviço real responde `422`, o cliente apaga a imagem, e a API recebe `client_tampering_detected` com `reason` `evidence_refused`, o `evidence_id` e o `status` 422, como alerta. O print segue `pending` | PASS |
| CA-09, CA-11, CT-073, EVD-007, NFR-14, auditoria. Nenhuma credencial sintética do MinIO ou do RabbitMQ, nenhum dos 11 tokens da prova entregues e nenhum token do Keycloak aparece na pasta do cliente nem na saída dele (3 arquivos lidos, alcance completo). Nem a saída nem os executáveis `argos-client.exe` e `protocol_probe.exe` contêm `minio`, `rabbitmq`, `amqp`, `:9000` ou `:5672` | PASS |
| CA-08, EVD-016: dois prints de antes do fim esperam com o serviço parado. Depois do fim, um sai e a API mostra `received_late`. O outro não sai; 10 min depois do horário-limite, numa espera real, o cliente o marca vencido e apaga a imagem, e a API mostra `not_received` | PASS |
| Captura real da tela, dois monitores, NFR-28 | BLOCKED: roda na sua máquina (P-09) |
| `401`, `403`, `409`, `413`, `415` e `503` com `Retry-After` vindos do serviço | BLOCKED no ensaio real; cobertos pelos testes do agente com o `argos-mock` |

### 12.4 Casos da seção 9

| Caso | Situação |
| --- | --- |
| CT-054, EVD-001, EVD-002 | PASS com print sintético (teste do monitor e ensaio real). Captura real: PASS no `live_monitor`, rodado pelo Murilo em 09/12/2026. O endereço da blacklist com a janela atrás gerou o alerta sem print, como manda a regra. Com a janela em foco, saiu o alerta com print, e o JPEG da tela real, de 202 KB, foi recebido pelo `argos-mock` |
| CT-056, EVD-005, EVD-006 | PASS (teste do agente e ensaio real) |
| CT-073, EVD-007, NFR-14 | PASS (ensaio real) |
| EVD-016 | PASS (teste do agente com relógio controlado e ensaio real com espera de 10 min) |
| EVD-018, NFR-26, CA-10 | PASS: a regra de 2 min é a da T11 e da T18, e o teste do monitor confere um print por evento |
| EVD-021 | PASS (`argos-mock` e ensaio real) |
| NFR-28 | Codificador PASS (largura, tamanho e formato). Dois monitores e legibilidade: não verificado, com você |
| TRN-15 | PASS (teste do monitor e ensaio real) |
| Limite de espaço, recusa definitiva, `401`, `429`, `Retry-After`, prazo | PASS (testes do agente com o `argos-mock`). `429` e `422` também no ensaio real |
| Tempo da captura (meta: menos de 300 ms em 1920×1080) | Não verificado: depende da captura real (`capture_probe`, com você) |
| CA-12 | Local PASS; o CI remoto roda no PR |

### 12.5 Pendências

- Dois monitores e tempo da captura (`capture_probe`), rodados por você. A captura real com um item da blacklist já passou no `live_monitor`.
- `docs/project`: o `reason` `evidence_refused` (P-04) e as V-01 a V-05, em PR próprio na infra.
- argos-evidence: registro na SPEC-001 dos casos que dependiam da T25, em PR próprio.
- CI remoto e revisão humana do PR.

## 13. Definition of Done

- [x] Spec aprovada por Murilo
- [x] Captura, fila e envio implementados, com testes
- [x] Ensaio contra a pilha real executado, com resultados e limitações registrados
- [x] Casos da issue marcados, ou "não verificado" com o motivo
- [x] README e esta spec atualizados
- [ ] CI verde, PR revisado por outra pessoa e integrado ao `develop`

## 14. Referências

- [Contrato de evidências](https://github.com/Argos-Exam-Monitor-System/argos-infra/blob/develop/docs/project/contratos/evidencias.md), [eventos e integridade](https://github.com/Argos-Exam-Monitor-System/argos-infra/blob/develop/docs/project/contratos/eventos-e-integridade.md) e [registro de decisões](https://github.com/Argos-Exam-Monitor-System/argos-infra/blob/develop/docs/project/decisoes.md).
- [SPEC-001 e README do argos-evidence](https://github.com/Argos-Exam-Monitor-System/argos-evidence/blob/develop/docs/specs/001-servico-evidencias.md): rota, respostas, limites e ensaio.
- [SPEC-012](012-fila-local-blacklist-e-reenvio.md) (fila e token da prova), [SPEC-007](007-modos-processos-e-janelas.md) e [SPEC-009](009-navegador-integridade-e-ambiente.md) (quando o print sai).
