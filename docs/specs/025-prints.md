# SPEC-025 · Prints dos alertas (T25)

Issue: [#13](https://github.com/Argos-Exam-Monitor-System/argos-client/issues/13). Fonte de verdade: `argos-infra/docs/project` (RF-36, RNF-26, RNF-27, RNF-28, `PT-PD-17`, `CLI-007-D-04`) e o contrato do Serviço de Evidências (`POST /evidence/{evidence_id}`).

## Escopo

- Captura da tela inteira quando a regra pede (`Finding::capture`, já decidido nas T11, T18 e T31).
- Codificação em JPEG dentro dos limites do RNF-28.
- Fila local dos prints, junto da fila de eventos, e envio ao Serviço de Evidências.
- Tratamento das respostas do serviço e do espaço em disco.

Fora do escopo: serviço Windows, ACL do diretório e MSI (T32); mudanças no Serviço de Evidências, na API ou na infra.

## Como funciona

| Etapa | Comportamento |
| --- | --- |
| Captura | `BitBlt` da tela virtual (todos os monitores) com `CAPTUREBLT`, com a thread em DPI por monitor, para pegar os pixels reais com escala diferente de 100%. Limite de 8 telas 4K; acima disso não captura. |
| JPEG | Redução para 1920 px de largura, se maior, e qualidade 80, 70, 60, 50 e 40 até caber em 2 MB. Se não couber, o alerta segue sem print. |
| Gravação | O `evidence_id` (UUID v4) e o SHA-256 do JPEG entram no evento antes da assinatura HMAC. Evento e print são gravados na mesma transação do SQLite: não há evento apontando para print perdido nem print sem evento. |
| Evento que não é alerta | O print é descartado e o evento segue sem evidência (o contrato só aceita evidência em alerta). |
| Falha de captura | O alerta é gravado sem evidência. O evento vale mais que a imagem. |
| Envio | Um print por vez, do mais antigo ao mais novo, e só quando a fila de eventos não tem o que enviar. Usa o token de prova do heartbeat, `Content-Type: image/jpeg` e `X-Argos-Sha256`. |
| Endereço | `/evidence/` na mesma origem da API, como o proxy publica o serviço. `ARGOS_EVIDENCE_BASE_URL` muda isso (HTTPS, ou HTTP só em loopback). |

## Respostas do serviço

| Resposta | O que o cliente faz |
| --- | --- |
| 201 ou 200 | Apaga a imagem e registra o envio. |
| 429, 503 ou rede | Mantém o print e espera: o `Retry-After`, se vier, ou espera exponencial de 250 ms até 30 s. |
| 401 ou 403 durante a sessão | Espera a renovação do token pelo heartbeat. |
| 401 ou 403 depois da sessão | Não haverá outro token: o print sai da fila como vencido. |
| 400, 409, 413, 415 ou 422 | Recusa definitiva: apaga a imagem e grava `client_tampering_detected` com `data.reason = "evidence_rejected"`, o `evidence_id` e o código HTTP, para o professor ver que aquele alerta ficou sem print. |

## Decisões desta spec

| Id | Decisão |
| --- | --- |
| D-01 · Espaço em disco | A fila de prints guarda até 200 MB (cerca de 100 prints no limite de 2 MB). Acima disso os mais antigos saem e cada descarte fica registrado em `print_log`. O evento do print descartado continua na fila de eventos. |
| D-02 · Prazo de envio | Depois do fim da sessão, o cliente continua enviando com o último token até 10 minutos depois do horário-limite. Depois disso, ou ao reabrir o cliente com a participação já encerrada, os prints pendentes saem como vencidos. |
| D-03 · Remoção local | A imagem é apagada logo após o 201/200, antes do fim da sessão. O RNF-27 pede remoção após a confirmação e o encerramento; apagar antes guarda menos dados da tela do participante no computador. Só fica o registro (id, resultado, código, horário), sem a imagem. |
| D-04 · Alerta de recusa | Usa o `type` existente `client_tampering_detected`, como já feito para a blacklist recusada (SPEC-012, P-03). Precisa ser registrado em `argos-infra/docs/project`. |

## Testes

| Caso | Onde | Situação |
| --- | --- | --- |
| JPEG dentro de 1920 px e 2 MB, cores BGRA→RGB e redução | `argos-collectors` (4 testes) | PASS no Linux |
| Captura real da tela | `win_capture` (1 teste) | Só no Windows (CI) |
| Print vai com o alerta e é enviado uma vez | `agent_contract` | PASS |
| Print de evento que não é alerta é descartado | `agent_contract` | PASS |
| 503 mantém o print e espera; `Retry-After` respeitado | `agent_contract` (2 testes) | PASS |
| 413 apaga o print e gera o alerta de recusa | `agent_contract` | PASS |
| Vence 10 min depois do horário-limite; envia dentro da folga | `agent_contract` (2 testes) | PASS |
| Print sobrevive ao reinício do cliente | `agent_contract` | PASS |
| Fila cheia descarta o mais antigo, com registro; evento sem o print certo não grava nada | `store` (1 teste) | PASS |
| CT-054, EVD-001, EVD-002: print de todos os monitores e com escala diferente de 100% | Manual, no Windows | Pendente |
| Print no foco mostra a janela do programa (SPEC-007, D-01) | Manual, no Windows | Pendente |
