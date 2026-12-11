# Deslogar da conta no cliente ARGOS

## Metadados

| Campo | Valor |
| --- | --- |
| Repositório | argos-client |
| Issue | Ainda não criada; complemento da interface T10 e da autenticação consumida pela T24/T32 |
| Status | EM REVISÃO — implementação, testes e build concluídos; revisão humana pendente |
| Versão / data | 0.1 / 10/12/2026 |
| Origem | Pedido de Murilo nesta conversa: criar o botão de deslogar abaixo da exibição do nome e da matrícula |
| Aprovação | Murilo autorizou explicitamente a implementação em 10/12/2026, após revisar o comportamento, com a mensagem “implemente pra eu ver” |
| Dependências | SPEC-012, SPEC-015, contrato comum de identidade e decisões PT-PD-05, PT-PD-14 e CLI-015-P-01/P-02 |

## 1. Problema e resultado esperado

Uma conta de coordenador consegue autenticar no cliente e chegar à página do código,
mas não tem o papel `participante` necessário ao ingresso. O cliente não oferece
uma ação para limpar esse login e escolher outra conta sem reiniciar o programa.

Adicionar o botão **Deslogar**, imediatamente abaixo do nome e da matrícula no
cabeçalho das páginas locais. Ao concluir a saída, mostrar uma página sem identidade
e com uma ação explícita **Entrar com outra conta**. Não iniciar outro login
automaticamente, para evitar a reutilização imediata do SSO.

## 2. Escopo

- Formulário POST local no cabeçalho, com o estilo e o foco de teclado existentes.
- Limpar nome, matrícula, access token, refresh token, tentativa OIDC pendente,
  aceite do aviso e código local; exigir novo login e novo aceite para outro ingresso.
- Limpar também a autenticação do agente e o último token entregue pelo canal em
  memória; preservar filas, sequência e dados existentes.
- Solicitar ao Keycloak a revogação do refresh token pelo endpoint OAuth2 padrão,
  por HTTPS e no corpo, sem tokens em URLs, arquivos ou logs. As sessões SSO do
  Keycloak e do SUAP podem continuar abertas no navegador; a interface não promete
  encerrar essas sessões e exige interação explícita na próxima entrada.
- Se o Keycloak estiver indisponível, concluir a saída local e informar que a saída
  do servidor não pôde ser confirmada. Não recolocar as credenciais no cliente.
- O próximo login deve exigir interação explícita (`prompt=login`) para permitir a
  escolha da conta, inclusive quando o SSO remoto ainda existir.
- Preservar cookie local, Host, Origin, PKCE, escape HTML e as políticas de segurança
  existentes. GET não executa logout.

## 3. Limites de participação e concorrência

- A ação fica disponível antes do pedido de ingresso, nas páginas de aviso,
  recusa do aviso e código, com uma identidade autenticada.
- Participação pendente, conexão aguardando troca, prova em andamento ou pendências
  ainda vinculadas à autenticação impedem a troca de conta. A interface explica a
  indisponibilidade, e o servidor local também rejeita um POST direto nessa situação.
- Não usar logout como saída da prova: manter o fluxo aprovado de “Sair da sessão”,
  a confirmação da API e as regras de pendências de PT-PD-05/CLI-015-P-01/P-02.
- Serializar a saída com o ingresso e a autenticação do agente. Um pedido de ingresso
  em curso não pode terminar com a identidade já removida ou trocada.
- Renovação de token ou callback OIDC iniciados antes da saída não podem restaurar
  o login nem substituir um login posterior. Usar identificação da tentativa/geração
  e validar novamente o estado ao concluir operações assíncronas.
- Não adicionar autorização para abandonar pedidos pendentes; essa decisão continua
  aberta nas fontes comuns. Falhas ao verificar as condições bloqueiam a saída.

## 4. Plano técnico

1. Acrescentar a ação e a indicação de disponibilidade ao contexto do cabeçalho,
   ao template base e ao CSS.
2. Acrescentar a rota POST e a página de saída, reutilizando as proteções locais.
3. Implementar a limpeza coordenada da autenticação no App, Agent e InProcessLink,
   com as verificações de participação e concorrência descritas acima.
4. Acrescentar ao módulo de login a revogação do refresh token e a opção de
   exigir interação no login seguinte, sem dependências novas.
5. Executar os testes focados, a regressão do crate e o build do executável; registrar
   resultados e limitações nesta spec. Entregar o diff para revisão humana.

## 5. Critérios e verificação

| Caso | Resultado esperado |
| --- | --- |
| Cabeçalho autenticado | Botão abaixo do nome e da matrícula, com rótulo Deslogar |
| Logout antes do ingresso | Nome e matrícula removidos; tokens e tentativa pendente removidos de todos os consumidores locais |
| Entrada posterior | Nova tentativa PKCE, interação explícita e novo aceite do aviso |
| Sem autenticação | Não exibir ação de logout de uma conta inexistente |
| Logout por GET, cookie inválido ou Origin externo | Nenhuma alteração de autenticação |
| Ingresso simultâneo, participação pendente ou monitoramento | Logout recusado, sem interromper nem alterar a participação |
| Callback ou renovação antigos terminam depois do logout | Login continua encerrado |
| Keycloak indisponível | Credenciais locais continuam removidas; falha remota explicada sem expor dados |
| Dados persistentes | Nenhuma fila, evento, print ou contador removido pelo logout |

Testes somente com identidades, tokens e endpoints sintéticos. Testes de autenticação
e concorrência são necessários porque a mudança altera o ciclo de vida das credenciais.

## 6. Fora do escopo

Alterar papéis ou contas no Keycloak, mudar o backend ou contratos de ingresso,
corrigir a mensagem genérica de 403 neste mesmo conjunto, mudar o fluxo do SUAP,
adicionar logout à bandeja, alterar a saída de uma participação pendente, publicar
release, instalar/reiniciar o cliente em uso, fazer deploy ou merge. Commit, push
da branch e abertura do PR foram autorizados posteriormente pelo pedido de Murilo
“crie o pr disso ai”, nesta conversa.

## 7. Registro de progresso

- [x] Diagnóstico do fluxo de código e autenticação em produção, registrado separadamente.
- [x] Escopo e plano técnico preparados para revisão.
- [x] Aprovação explícita desta spec pelo Murilo.
- [x] Implementação, testes e build.
- [ ] Revisão humana do diff.

Nenhum arquivo de produto foi alterado durante a preparação desta spec.

## 8. Implementação e validação

Branch `feat/deslogar-conta-cliente`, criada a partir da base local da entrega MSI,
preservando o arquivo não rastreado preexistente e as alterações da infraestrutura.
A autorização “implemente pra eu ver” retoma a implementação após a revisão do
comportamento, sem autorizar instalação no cliente em uso ou publicação.

O cabeçalho agora contém um formulário POST `deslogar`; a página `desconectado`
retira a identidade e oferece a nova entrada explícita. App, Agent e InProcessLink
limpam as credenciais em memória. A revogação remota usa o endpoint padrão, e uma
falha não restaura o login local. O login posterior acrescenta `prompt=login` ao PKCE.

Uma geração da autenticação impede a restauração por callback, renovação ou visão
do agente obtidos antes da saída. O ingresso é revalidado após obter a trava do
agente. Participações abertas e eventos/prints pendentes do dono são consultados
na fila antes da limpeza; não há remoção de dados ou alteração da participação.

| Comando / cenário | Resultado observado |
| --- | --- |
| `cargo test --offline --locked -p argos-client --bin argos-client -j 1 logout -- --test-threads=1` | Seis testes HTTP iniciais PASS: limpeza, falha remota, Host/Origin/cookie e método, bloqueio e concorrência de refresh/callback |
| `cargo test --offline --locked -p argos-client --lib --bin argos-client --tests -j 1 -- --test-threads=2` | PASS, incluindo regressões de ingresso, heartbeat, saída, monitoramento e prints |
| `cargo test --offline --locked -p argos-client --lib --bin argos-client -j 1 -- --test-threads=2`, após o último ajuste | 24 testes da biblioteca e 94 do executável PASS, incluindo fila anterior, ingresso aguardando trava e visão antiga do agente |
| Playwright, Edge headless, páginas renderizadas pelos testes | PASS em 1000 e 390 px: botão habilitado abaixo da identidade, sem overflow; saída sem identidade e link de entrada explícita |
| Inspeção das imagens desktop e mobile | PASS; padrão visual preservado |
| `cargo build --release --offline --locked -p argos-client --bin argos-client -j 1` | PASS; executável em `target/release/argos-client.exe` |
| `cargo fmt --all -- --check` e `git diff --check` | PASS com a configuração Git existente do repositório |
| `cargo clippy --offline --locked -p argos-client --all-targets -j 1 -- -D warnings` | PASS antes da preparação do PR |
| Compilação inicial de todos os alvos em paralelo | Falhou por falta de memória no compilador; a execução serial acima passou, sem alterar dependências |

Comandos Cargo executados da raiz com `--manifest-path argos-client/Cargo.toml`.
Evidências locais ignoradas pelo Git em `target/logout-preview/`: páginas com
identidade sintética, screenshots e log da última execução unitária. Nenhuma
credencial real foi usada nestes testes. A verificação visual é uma prévia das
páginas renderizadas, não uma instalação ou homologação do MSI.

Faltam a revisão humana do diff e a instalação/validação no executável instalado,
que não fazem parte desta autorização. A etapa de implementação não fez commit,
push, release ou deploy; o pedido posterior de abertura do PR autoriza somente o
commit das alterações deste escopo, o push da branch e o PR para `develop`.

Referência técnica conferida: [endpoints OIDC do Keycloak](https://www.keycloak.org/securing-apps/oidc-layers).
Usar o endpoint padrão de revogação; o logout direto com refresh token é documentado
pelo Keycloak como formato legado não recomendado para novas aplicações.

### Recuperação do cache de desenvolvimento

Após a implementação, o operador relatou `cached cgu ... should have an object
file, but doesn't` em `cargo build`. Foram isolados, por renomeação dentro de
`target/debug/incremental`, somente os dois caches `argos_client-*` modificados na
tentativa que falhou. Os conteúdos antigos foram preservados com prefixo
`incompleto-`; fontes, dependências compiladas e dados do aplicativo não foram
removidos. Não havia outro Cargo/rustc executando na verificação inicial.

`cargo build --offline --locked -j 1`, na raiz do cliente: PASS, perfil dev em
19,11 s. O build anterior em paralelo já havia esgotado a memória; usar uma tarefa
por vez evita essa concorrência, sem alterar configuração permanente do projeto.
