# Specs do cliente ARGOS

A fonte de verdade é [argos-infra/docs/project](https://github.com/Argos-Exam-Monitor-System/argos-infra/tree/develop/docs/project). Estas specs detalham apenas as issues do cliente. Seguir aprovação explícita antes de implementar e apresentar o resultado de cada issue a Murilo antes de iniciar outra.

| Issue | Tarefa | Spec | Status | Dependências e pendências |
| --- | --- | --- | --- | --- |
| [#8](https://github.com/Argos-Exam-Monitor-System/argos-client/issues/8) | T16-client · Vetor de teste HMAC (lado Rust) | [008](008-vetor-hmac.md) | EM REVISÃO | Spec aprovada, implementação e testes aplicáveis passaram; revisão de Murilo e CI remoto pendentes |
| [#12](https://github.com/Argos-Exam-Monitor-System/argos-client/issues/12) | T24 · Fila local, blacklist assinada, reenvio e argos-mock | [012](012-fila-local-blacklist-e-reenvio.md) | EM REVISÃO | Entrega incremental implementada; 114 testes Windows na primeira rodada. Complemento de 07/12: CT-030/CT-089 ampliados, 3 testes do auditor, 12 portáveis no Rust 1.95 e ensaio real 17 PASS/5 BLOCKED. Ajustes de 08/12: 128 testes Windows e ensaio real repetido com o mesmo resultado. T32, VM, expiração natural e CT-035 real continuam pendentes |

A avaliação de todas as tarefas e a ordem recomendada estão em [pendências do cliente](../avaliacao-pendencias-cliente.md). A seção 12 da SPEC-012 resume as rodadas de teste e distingue o alcance entregue dos bloqueios; a issue permanece aberta. Cada issue mantém escopo aprovado e revisão próprios. A próxima tarefa depende da revisão de Murilo.
