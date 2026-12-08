# Avaliação das pendências do cliente

Data: 06/12/2026. Base da avaliação: `develop` / `origin/develop` em `906dcb4`. Avaliação solicitada por Murilo antes de iniciar as pendências do cliente em paralelo ao trabalho de evidências. A avaliação de contratos foi conferida em paralelo por outro agente, somente em leitura. A tabela abaixo registra o estado encontrado antes da implementação. O escopo de implementação da SPEC-008 foi aprovado por Murilo (@murlokfs) em 06/12/2026. A T16 foi implementada na branch `feat/vetor-hmac` e está em revisão, com [resultados](testes/008-resultados.md) disponíveis.

Atualização: a T24 foi aprovada e implementada incrementalmente na branch `feat/fila-local`, preservando a T16 local. Está em revisão, com [resultados próprios](testes/012-resultados.md). A avaliação inicial abaixo é histórica; o estado atual da T24 está no último tópico e na [SPEC-012](specs/012-fila-local-blacklist-e-reenvio.md).

A fonte de verdade é [argos-infra/docs/project](https://github.com/Argos-Exam-Monitor-System/argos-infra/tree/develop/docs/project), no checkout `1c7c20a`. API consultada em `553db07`. O código do serviço de evidências continua separado na branch local `feat/servico-evidencias`, em revisão e com bloqueios documentados; sua existência local não comprova integração remota.

## Conclusão e primeira tarefa

Não é possível começar pelo envio de prints supondo que a fila, o ingresso e o heartbeat já existam. A primeira issue recomendada é **#8 / T16-client**, base criptográfica pequena e definida pelo contrato. Ela desbloqueia formalmente a **#12 / T24**, que fornece estado da sessão, credenciais em memória, fila e transporte. A **#13 / T25** usa essa base e precisa também de produtores reais de alertas e dos serviços de recepção.

Não foram localizadas specs no cliente atual. A [SPEC-008](specs/008-vetor-hmac.md) foi preparada em RASCUNHO para revisão; o protocolo do [AGENTS.md da infra](https://github.com/Argos-Exam-Monitor-System/argos-infra/blob/develop/AGENTS.md) exige aprovação explícita antes de implementar. A autorização da spec da T22 não foi reaproveitada como aprovação de uma issue diferente.

## Backlog verificado

| Issues / tarefa | Estado no GitHub | Evidência no checkout e consequência |
| --- | --- | --- |
| #1 a #3 / setup antigo | CLOSED | #2 descreve SQLite criptografado; #3 descreve fila, ACK/retry e transporte. Esses componentes não foram encontrados no código atual. Fechamento histórico não comprova implementação vigente; reavaliar a responsabilidade na T24, sem reabrir issues automaticamente. |
| #4 / T01 | CLOSED | Workspace com seis crates presente. |
| #5 / T03-client | CLOSED | main/develop e fluxo por PR descritos. Proteções remotas não foram novamente testadas com push ou alteradas. |
| #6 / T10 | CLOSED | Bandeja, login OIDC/PKCE, aviso e código presentes. A tela do código apenas altera o estado local para Waiting; não envia pedido à API, conforme escopo documentado da T24. |
| #7 / T11 | OPEN | Existe listagem básica de processos com pid, nome e pai, além de agrupamento de demonstração. Faltam metadados completos, eventos contínuos, janelas e classificação pelas regras reais da sessão. Não tratar a demonstração como monitoramento integrado. |
| #8 / T16-client | OPEN | argos-common contém somente Classification; faltam assinatura e cópia do vetor. O contrato canônico e o vetor já estão disponíveis. Primeira tarefa recomendada. |
| #9 / T18 | OPEN | Não foram encontrados coletores de navegador e integridade. Depende da T11; envolve validação real de Chrome/Edge no Windows. |
| #10 / T19 | OPEN | Provocador não tem cenários (SCENARIOS vazio). Sonda depende dos modos anteriores e de máquina/configuração de teste definida. |
| #11 / T31 | OPEN | Não foram encontrados coletores de extensões, monitores, dispositivos, gateway e proxy. Parte da situação inicial completa depende dela. |
| #12 / T24 | OPEN | Sem ingresso real, heartbeat, validação de blacklist, SQLite, envio/reenvio de eventos ou mock de protocolo. argos-mock só possui /health. T16 pendente; API/T15 está CLOSED e implementada. |
| #13 / T25 | OPEN | Sem capturador, fila de prints ou envio. A dependência formal cita T22, mas tecnicamente também exige estado, token, fila e coordenação da T24, além dos alertas dos coletores. |
| #14 / T40-client | CLOSED | Workflow Windows com fmt, Clippy, testes e cobertura presente. A execução CI do develop 906dcb4 está success; não foi disparada nova execução nem alterada a configuração/proteção. |
| #15 / T32 | OPEN | Serviço Windows, named pipe real, DACL, MSI e controles finais ainda não implementados. O ServiceLink atual entrega o token em memória no mesmo processo. |
| #16 / T41-client | OPEN | Mutação/relatório não identificados; executar depois de regras e testes representativos, sem assumir os testes atuais como cobertura do produto completo. A issue usa o nome antigo argos-regras; o crate atual é argos-rules. |
| #17 / T43-client | OPEN | README já aponta para fonte de verdade e arquitetura decidida; instalação/MSI, provocador e fluxo completo ainda dependem das implementações. |

Não há PR aberto do cliente na consulta realizada; os PRs de T10, agrupamento, documentação, workspace e CI estão integrados. Branches locais anteriores e o ZIP não rastreado `argos-logo-kit.zip` foram preservados.

## Sequência proposta

1. **#8 / T16-client:** implementar a forma canônica, vetor e teste de compatibilidade Java/Rust. Apresentar resultado e aguardar revisão.
2. **#12 / T24:** preparar e aprovar spec do ingresso/heartbeat, autorização de monitoramento, blacklist, credenciais em memória, fila e reenvio. A situação inicial real depende dos modos de coleta; não preencher dados inventados ou declarar o fluxo completo sem eles.
3. **#7 / T11, depois #9 / T18 e #11 / T31:** implementar os produtores reais de eventos e o inventário, aproveitando a autorização da T24. Essas tarefas podem ser planejadas como frente independente após suas specs, mantendo uma issue por aprovação. Executar a sonda #10 quando houver modos para provocar.
4. **#13 / T25:** captura e fila de prints integradas à T24, aos alertas e ao serviço de evidências; estado recebido na API depende da T23.
5. **#15 / T32:** concluir separação em contas, proteção, named pipe, MSI, reconexão/limpeza e medições de recursos. Restrições universais de período e autorização continuam obrigatórias nas etapas anteriores.
6. **#16 / T41 e #17 / T43:** qualidade de testes representativos e documentação final; correções necessárias ao uso acompanham cada issue, sem antecipar conclusão dessas tarefas.

Esta ordem é proposta técnica, não aprovação automática de várias issues. A T23 pertence à API e não foi incluída como implementação autorizada neste trabalho do cliente. O trabalho da T22 não foi considerado concluído nem aprovado por iniciar esta avaliação.

## Autorização de monitoramento — avaliação inicial

O backend só entrega credenciais no heartbeat quando a sessão está em andamento, a participação está aprovada e a conexão está aberta. A T24 deve usar esse contrato como origem do estado autorizado.

Hoje `ClientState::approved()` apenas muda Waiting para InExam; é um modelo local usado nos testes, ainda sem fluxo de API. Não usar essa transição isolada como autorização para iniciar coletores: aprovação antes do início da sessão deve continuar sem coleta e sem prints.

Na futura implementação, distinguir:

- Login e aceite: permitem seguir o fluxo de ingresso, não autorizam monitoramento contínuo.
- Participação pendente ou sessão criada: aguardam, sem começar coleta/prints.
- Sessão em andamento e participação/conexão autorizadas pelo heartbeat: habilitam a coleta conforme regras e período recebidos.
- Sessão nunca autorizada e cliente offline: não iniciar coleta.
- Perda de rede ou expiração do access token após autorização: preservar eventos e último período autorizado, pedir novo login quando necessário, sem ultrapassar o horário-limite. Não iniciar uma sessão nova offline.
- Encerramento ou prazo atingido: não fazer capturas novas; sincronização do que já foi capturado segue autorização e janela próprias. Não confundir monitoramento com envio de pendências.

Embora a issue T24 atribua parte da parada no horário-limite à T32, RNF-03/RNF-24 continuam valendo: a integração não pode habilitar coleta real sem limite temporal. A situação inicial pontual enviada no ingresso é prevista no contrato e deve ser distinguida do monitoramento contínuo e da captura de prints.

## Decisões a preparar nas specs seguintes

| Tema | Pendência / conflito | Tratamento |
| --- | --- | --- |
| Sequência após adulteração da fila | Registro de decisões alerta para contador derivado apenas do SQLite: apagar o fim pode reaproveitar números após reinício. | T24/T32 devem definir persistência/recuperação sem manter chave HMAC no disco. Não presumir solução aprovada. |
| Local e proteção da fila | Setup antigo #2 cita SQLCipher; o plano atual cita SQLite e diretório restrito ao serviço. Serviço/ACL reais são T32. | Conferir requisitos atuais antes de escolher criptografia e armazenamento; não considerar pasta comum do aluno equivalente à conta de serviço. |
| Estado do cliente | Aprovação da participação não equivale a sessão iniciada; troca de computador e conexão substituída têm respostas próprias. | A spec T24 deve separar os estados e seguir heartbeat/409/credenciais do contrato vigente. |
| Falha permanente de upload | T25 manda gerar evento para 400/409/422 e descarte, sem definir type autorizado. evidence_inconsistent é evento do servidor/T23. | Definir com o dono do contrato; não criar type nem atribuir manipulação ao aluno sem fonte. |
| Remoção do JPEG local | Issue T25 diz “201/200 apaga”; RNF-27 exige confirmação e encerramento. | Prevalece docs/project; registrar divergência na spec/PR e preservar confirmação sem apagar antes do momento permitido. |
| Limite de disco | T25 exige limite e descarte registrado, sem valor/critério definidos. | Proposta explícita antes da implementação, com rastreabilidade e efeito no evento original. |
| Reinício após o fim | Fila de prints persiste, token da prova fica em memória e API não emite token novo após fim. | Delimitar retomada e estado final; não prometer envio sem uma autorização que o sistema consiga obter. |
| JPEG e legibilidade | Qualidade 80, largura até 1920 e até 2 MB; falta detalhar tratamento de imagem ainda grande. | Definir estratégia sem descartar silenciosamente ou reduzir os critérios para fazer o teste passar. |
| Texto e termos | Aviso/base legal definitivos e regras de reconhecimento de itens ainda constam como pendentes na fonte de verdade. | Preservar identificação do aviso provisório e registrar o alcance real da detecção. |

## Verificações desta avaliação

| Comando / evidência | Resultado observado | Status |
| --- | --- | --- |
| git fetch origin --prune; git rev-parse origin/develop | Cliente continua em 906dcb4; sem atualização pendente do develop na consulta | PASS |
| Backlog completo de issues e PRs | Issues #1 a #17 avaliadas; dependências e diferenças registradas acima | PASS |
| cargo fmt --all -- --check | Formatação atual aprovada | PASS |
| cargo clippy --workspace --all-targets --locked -- -D warnings | Sem warnings | PASS |
| cargo test --workspace --locked | 82 testes aprovados: cliente 77, coletores 2, mock 1, regras 2; common e provocador ainda sem testes | PASS |
| Vetor da infra / backend / evidências | Git blob do backend e cópia de evidências iguais ao vetor normativo; working tree do backend difere somente por CRLF | PASS |
| CI existente do develop | Execução [47464053158](https://github.com/Argos-Exam-Monitor-System/argos-client/actions/runs/47464053158) concluída com success no head 906dcb4; não é teste das futuras alterações da T16 | PASS |
| Monitoramento integrado, captura e ensaio completo do cliente | Não executados, porque ainda não há implementação desse fluxo nem spec aprovada | BLOCKED |

Os testes existentes incluem uma sondagem do próprio processo pelo coletor Windows; isso não é sessão de avaliação, captura de tela ou prova de coleta autorizada integrada. Não foi feito teste de proteção de processo, desligamento de rede da máquina, instalação de MSI ou coleta do navegador/dispositivos nesta avaliação.

O vetor normativo tem SHA-256 `EC8B686582FC03FBFEC4E65DEF48D1F9191A336936B302ACF3C6D478F8F2B87C`. O arquivo de trabalho do backend usa CRLF e tem outro hash, mas `git show HEAD:docs/vetor-hmac.json` reproduz exatamente os bytes normativos. Não modificar o backend para corrigir somente a aparência dessa comparação; a T16 deve preservar os bytes do fixture versionado, com tratamento declarativo de finais de linha no cliente se necessário.

Nenhum commit, push, assinatura ou fechamento de issue foi executado. A SPEC-008 teve sua implementação autorizada e o relatório foi apresentado. A preparação da #12 foi autorizada separadamente; a autorização não se estende automaticamente às demais issues.

## Atualização da T24 — entrega incremental em revisão

Em 06/12/2026 Murilo aprovou o escopo e as propostas locais P-01 a P-07 da [SPEC-012](specs/012-fila-local-blacklist-e-reenvio.md). A implementação incremental está **EM REVISÃO**, sem commit, push ou integração. A autorização não se estende às outras issues e não declara atendidos os critérios bloqueados.

Os checkouts de infra e backend foram atualizados por avanço direto para `e06fef7` e `01b0f3b`, preservando a alteração local de postgres e o trabalho da T16. A API agora inclui T54 (troca e retorno à conexão ativa) e T21 (consulta real de eventos). A consulta de exemplo identificada na base antiga não bloqueia mais o planejamento da T24; os resultados da T16 permanecem históricos, sem novo PASS atribuído ao backend atualizado.

Foram implementados inventário inicial pontual, ingresso real, autorização por heartbeat, prazo offline na mesma execução, verificação ES256, classificação, fila transacional, sequência independente das pendências e retentativas. A tela aguarda `201` e não autoriza coleta por aprovação local. `202` confirma transmissão sem apagar payload antes do fim. Snapshot real está implementado, mas o ensaio integrado usou somente inventário sintético.

Passaram formatação, Clippy, 114 testes no Windows e 12 de bibliotecas portáveis no Linux. O ensaio final `argos-t24-a477021b` executou o núcleo nativo contra API, IAM, PostgreSQL, RabbitMQ, MinIO, evidências, dashboard e proxies reais: **17 PASS e 5 BLOCKED**. Incluiu falha real do broker, ausência real de publisher confirm, PKCE, troca de computador, reinício de processo, recuperação da fila e envio de evento anterior depois do encerramento. O relatório registra as falhas encontradas e corrigidas, inclusive a estimativa de relógio que datava um evento depois do fim.

Permanecem bloqueados reboot/tempo confiável offline e proteção de produção da T32, inventário em VM Windows sintética, expiração natural de 5 h e o cenário real de CT-035, incompatível com a alteração de preset permitida pela API/PT-PD-08. Prints e relatórios completos continuam fora do alcance disponível. A convenção local de alerta tem proposta preparada para PR próprio na infra; CI remoto, revisão e integração estão pendentes. A issue não está completa e nenhuma próxima tarefa foi iniciada.

Em 07/12, a continuidade da mesma issue concluiu o alcance antes parcial de CT-030 e CT-089: 60,228 s de indisponibilidade com o par central de presença e busca durante a sessão em arquivos/temporários/saída e Registro. Passaram 3 testes do auditor e 12 testes das bibliotecas portáveis em Rust 1.95.0. O novo ensaio real terminou com 17 PASS/5 BLOCKED e preservou os cinco bloqueios anteriores; os resultados completos estão no [complemento](testes/012-complemento-resultados.md). O código Rust permaneceu igual ao testado na primeira rodada, cujas evidências não foram regeneradas.
