# T24 — convenção de alerta por blacklist rejeitada

Status: implementação local aprovada na SPEC-012; **registro universal e PR próprio na infra pendentes**. Data: 06/12/2026. Esta proposta não substitui `argos-infra/docs/project`.

RNF-29 e `PT-PD-13` exigem rejeitar blacklist com assinatura inválida, manter a última válida (ou sinais gerais) e gerar alerta. O catálogo universal não tem `type` específico para essa ocorrência. A proposta P-03 da [SPEC-012](../specs/012-fila-local-blacklist-e-reenvio.md) usa o tipo existente, sem alterar o OpenAPI:

```json
{
  "type": "client_tampering_detected",
  "classification": "alert",
  "data": { "reason": "blacklist_signature_invalid" }
}
```

O evento tem UUID, sequência e HMAC normais da conexão. Só é emitido dentro do período autorizado; resposta de blacklist inválida não autoriza monitoramento por si só. A origem da falha continua indeterminada: não atribui fraude ao participante.

Não incluir chave, token, assinatura recebida, blacklist inteira ou dados pessoais no evento/log. Falha de rede ao obter a chave pública é indisponibilidade, não evidência suficiente de adulteração; manter o fallback e diagnóstico local. Repetições do mesmo conteúdo/versão recusado são deduplicadas nesta execução. Uma versão válida não é substituída nem a versão do próximo pedido avança devido à rejeição.

O PR independente no argos-infra deve revisar essa semântica, registrar sua origem na SPEC-012 do cliente e documentar a convenção em contratos de blacklist/eventos. Não há mudança automática na fonte universal, commit, push ou publicação de PR neste trabalho. RF-36/T25 continua exigindo integrar a captura associada aos alertas; esta entrega não a declara implementada.
