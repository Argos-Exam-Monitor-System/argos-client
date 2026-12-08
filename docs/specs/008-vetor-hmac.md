# SPEC-008 — T16-client · Vetor de teste HMAC (lado Rust)

## Metadados

| Campo | Valor |
| --- | --- |
| Repositório / issue | argos-client / [#8](https://github.com/Argos-Exam-Monitor-System/argos-client/issues/8) |
| Tarefa | T16-client · Vetor de teste HMAC (lado Rust) |
| Tipo / status | feat / EM REVISÃO |
| Versão / data | 0.5 / 06/12/2026 |
| Responsável / estimativa | Murilo (@murlokfs) / 1 SP, dificuldade média |
| Branch documental | docs/avaliar-pendencias-cliente |
| Branch de implementação / destino | feat/vetor-hmac / develop |
| Dependência formal | argos-backend#6 / T05, CLOSED; contrato e implementação disponíveis |
| Bases consultadas | cliente 906dcb4; infra 1c7c20a; backend 553db07; serviço de evidências na branch local feat/servico-evidencias, sem integração remota |
| Aprovação | Implementação do escopo desta spec aprovada por Murilo (@murlokfs) em 06/12/2026. A aprovação se restringe à issue #8; as demais issues exigem aprovação própria. |

## 1. Contexto

O cliente precisa produzir a mesma mensagem canônica e o mesmo HMAC do backend para assinar os eventos. A T24 depende formalmente desta issue. Na base `906dcb4`, `argos-common` continha somente `Classification`, sem cálculo, tipos ou teste do vetor. Esta spec define o escopo aprovado para implementar e validar essa compatibilidade.

O vetor normativo já está na infra e tem cópias no backend e no trabalho local de evidências. A fonte é a infra, não a cópia local ainda em revisão. Nenhum dos bloqueios da captura ou da fila impede preparar e validar este algoritmo.

## 2. Objetivo

Implementar em `argos-common` a forma canônica e o HMAC-SHA256 encadeado, com teste automático que reproduza exatamente os três eventos do vetor oficial e os resultados da implementação Java.

## 3. Escopo

- Copiar byte a byte `argos-infra/docs/project/contratos/vetor-hmac.json` para `docs/vetor-hmac.json`, mantendo a origem/commit documentados; preservar LF desse fixture por configuração declarativa se necessário.
- Implementar a montagem dos 12 campos do contrato e o cálculo do HMAC em hexadecimal minúsculo, aceitando a chave em memória.
- Usar JSON canônico RFC 8785 para `data`; manter `Classification` compatível com `argos-rules` e com o formato JSON `record` / `alert`.
- Centralizar dependências no catálogo do workspace e atualizar Cargo.lock. As dependências HMAC, SHA-256, hex, serde e JSON já estão previstas no planejamento do Cargo.toml; acrescentar somente suporte de canonicalização/data necessário ao contrato.
- Testes significativos do vetor e de alteração dos campos protegidos, principalmente `evidence_id` / `evidence_sha256`; documentar o alcance NFR-21 base.
- Atualizar a spec e os resultados com comandos, evidências e limitações. Não alterar o vetor para fazer um teste passar.

## 4. Fora do escopo

Fila, contador persistente, ingresso, heartbeat, assinatura da blacklist e envio à API (T24); captura/envio de JPEG (T25); serviço Windows/pipe/MSI (T32); alterações na API, infra ou no código do serviço de evidências; implantação e mudanças no workflow existente. Não adicionar coleta nem executar monitoramento real nesta issue.

## 5. Rastreabilidade

| Fonte | Relação |
| --- | --- |
| RNF-21; NFR-21 base | Integridade dos eventos, limitada aqui à compatibilidade da assinatura; detecção de remoção/reordenação e persistência pertencem às tarefas de fila/recepção. |
| `T16`, `0412-HMAC`, `0412-classification` | Forma canônica compartilhada e campos do print protegidos. |
| `PT-PD-06`, `015-P-01` | Chave somente em memória e cadeias por entrega; a operação da fila e a troca de chave ficam para T24/T32. |
| Issue #8; backend#6 e backend#12 | Contrato HTTP disponível e implementação Java do vetor; pré-requisito da issue cliente#12. |

## 6. Regras de negócio

1. Juntar, com `\n`, nesta ordem: HMAC anterior, id, connection_id, sequence, occurred_at, type, classification, blacklist_item, blacklist_version, data, evidence_id e evidence_sha256.
2. Campos opcionais ausentes entram vazios. Sem print, os dois campos finais entram vazios, preservando os separadores e os bytes finais do vetor.
3. `classification` usa `record` ou `alert`; data/hora em UTC com `Z` e sem fração de segundo; `data` usa JSON canônico RFC 8785.
4. Sequência inicial 1; HMAC anterior do primeiro evento são 64 zeros; HMAC-SHA256 com chave decodificada de base64, saída hex minúscula.
5. Chaves ficam apenas em memória; nunca em logs, arquivos de estado ou configuração versionada. A chave pública e sintética existente no vetor é exclusivamente fixture oficial de teste.
6. Campos de evidência são parte da mensagem assinada. Não adicionar campos, normalizações ou novos valores de type ao contrato por conta própria.

## 7. Requisitos técnicos

Preservar o workspace, a API pública existente de `Classification` e o isolamento do Windows: `argos-common` e `argos-rules` devem continuar portáveis. Não importar rede, Windows, SQLite ou MinIO no código de produção do crate para este trabalho.

Reutilizar conceitos do código local de evidências como referência, com conferência contra o contrato/Java; não considerar aquela branch a fonte normativa nem modificar outro repositório para completar esta issue. Usar dependências compatíveis com a toolchain declarada e os padrões do catálogo. Sem unwrap/expect no caminho de produção; erros de dados devem ser explícitos.

## 8. Critérios de aceitação

- CA-01: Os três eventos produzem mensagens canônicas e HMACs exatamente iguais aos do vetor oficial.
- CA-02: O arquivo copiado/versionado é idêntico ao da infra e ao Git blob do backend; divergências são registradas, sem regenerar o vetor. O checkout Windows do backend usa CRLF, mas seu blob Git já foi confirmado idêntico ao normativo; não alterar outro repositório por isso.
- CA-03: Alterar conteúdo protegido, inclusive o hash/id da evidência ou o HMAC anterior, altera o resultado e não valida o esperado original.
- CA-04: Classificador e demais testes do workspace continuam funcionando; formatação e Clippy não apresentam erros ou warnings.
- CA-05: NFR-21 é registrado somente como base criptográfica; o fluxo de fila, monitoramento e envio não é declarado concluído.
- CA-06: Resultado apresentado a Murilo antes de iniciar a T24; CI, revisão e integração seguem o fluxo existente, sem commit/push automático ou assinatura do agente.

## 9. Estratégia de testes

| Cenário | Resultado esperado | Estado |
| --- | --- | --- |
| Vetor oficial em cargo test -p argos-common --locked | Três mensagens e HMACs iguais | PASS: 9 testes do contrato no Windows e Linux |
| Comparar vetor normativo, cópia versionada do backend e fixture do cliente | Mesmos bytes/hash de arquivo, distinguindo CRLF do checkout Windows | PASS: bytes idênticos; hash registrado nos resultados |
| Alterar campo protegido ou elo anterior | Resultado distinto do esperado original | PASS: todos os campos; adulteração também detectada na API real |
| cargo fmt --all -- --check | Sem alterações necessárias | PASS |
| cargo clippy --workspace --all-targets --locked -- -D warnings | Sem warnings | PASS |
| cargo test --workspace --locked | Regressão aprovada | PASS: 91 testes |
| Verificação com a implementação Java vigente | Mesmo vetor e resultados, usando o teste real do backend | PASS: 54 testes Java, sem skips/falhas |
| Validação com ambiente real completo | Subir ambiente isolado e usar a API real na verificação aplicável; registrar os componentes ainda indisponíveis. Não substituir cliente/coleta/envio por mock para declarar E2E | PASS no escopo T16: 7 cenários; 3 limites BLOCKED detalhados nos resultados |
| NFR-21 completo, fila e envio de prints | Exige T24/T25 e componentes de recepção; esta issue comprova somente a base | BLOCKED |

A solicitação de testar em ambiente completo continua válida. O algoritmo tem testes determinísticos; disponibilidade das dependências não os substitui. O ensaio de fila/captura não cabe nesta issue e deve permanecer explícito como bloqueado, mesmo que o vetor passe.

## 10. Plano de implementação

- [x] Obter aprovação explícita desta spec.
- [x] Implementar forma canônica e HMAC no argos-common, mantendo os consumidores existentes.
- [x] Copiar vetor oficial e acrescentar testes positivos/negativos relevantes.
- [x] Executar checks do workspace e conferência Java/ambiente real aplicável.
- [x] Registrar resultados e preparar o diff para revisão de Murilo antes de iniciar outra issue.

## 11. Dependências e decisões pendentes

O algoritmo e o vetor já têm definição compartilhada; não requerem nova decisão de produto. Não resolver nesta issue as pendências de fila, captura ou autorização de coleta descritas na [avaliação](../avaliacao-pendencias-cliente.md).

A aprovação desta spec foi recebida; os testes aplicáveis à T16 passaram. Revisão humana, CI remoto e integração continuam pendentes. O envio completo do cliente ainda depende de T24/T25; relatórios não tem aplicação executável. O ensaio registrado usou a API 553db07, em que a consulta de eventos era `ExampleContract`. Na preparação posterior da SPEC-012, o backend foi atualizado para 01b0f3b, que já implementa essa consulta e a troca de computador. Essa atualização não muda as evidências históricas nem representa um novo teste executado da T16.

## 12. Registro de implementação e validação

Implementação entregue junto com a T24, na branch `feat/fila-local`. A tabela abaixo resume os resultados; os relatórios detalhados das rodadas não são versionados.

| Verificação | Observado | Status |
| --- | --- | --- |
| Biblioteca | Forma canônica, chave em memória, HMAC SHA-256, erros sem chave e classificação JSON compatível | PASS |
| Origem do vetor | Cliente, infra e blob Git do backend têm bytes idênticos; LF declarado em .gitattributes. Checkout do backend com CRLF preservado | PASS |
| Interoperabilidade real | PKCE, ingresso, aprovação, início, heartbeat, assinatura Rust, publicação, consumo Java e persistência; observação do banco somente leitura | PASS |
| Adulteração real | Conteúdo alterado depois de assinar gera event_chain_broken/invalid_hmac para a sequência 2 | PASS |
| Período | Participante já aprovado, sessão ainda não iniciada: heartbeat sem chave HMAC nem token de prova | PASS |
| Revisão e continuidade | Relatório apresentado; preparação da SPEC-012 autorizada por Murilo em 06/12/2026. CI remoto, revisão e integração continuam pendentes; sem commit/push ou fechamento automático | PENDENTE para integração |

## 13. Definition of Done

- [x] Spec aprovada e critérios técnicos atendidos; resultado preparado para revisão.
- [x] Checks, testes aplicáveis e evidências registrados sem declarar cobertura inexistente.
- [ ] CI remoto e revisão humana concluídos; integração no develop conforme processo.
- [x] Murilo recebeu o relatório da issue e autorizou a preparação da próxima separadamente.

## 14. Referências

- [Issue cliente#8](https://github.com/Argos-Exam-Monitor-System/argos-client/issues/8).
- [Decisões](https://github.com/Argos-Exam-Monitor-System/argos-infra/blob/develop/docs/project/decisoes.md), [forma canônica](https://github.com/Argos-Exam-Monitor-System/argos-infra/blob/develop/docs/project/contratos/eventos-e-integridade.md), [vetor normativo](https://github.com/Argos-Exam-Monitor-System/argos-infra/blob/develop/docs/project/contratos/vetor-hmac.json) e Plano de Testes v5.6 no argos-infra.
- [SPEC-012 do backend](https://github.com/Argos-Exam-Monitor-System/argos-backend/blob/develop/docs/specs/012-vetor-de-teste-hmac.md) e implementação Java vigente; decisões posteriores da infra prevalecem sobre descrições históricas locais.
