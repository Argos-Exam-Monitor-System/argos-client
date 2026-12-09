# SPEC-009 — T18 e T31 · Navegador, integridade e ambiente

## Metadados

| Campo | Valor |
| --- | --- |
| Identificador | SPEC-009 |
| Repositório / issues | argos-client / [#9](https://github.com/Argos-Exam-Monitor-System/argos-client/issues/9) (T18) e [#11](https://github.com/Argos-Exam-Monitor-System/argos-client/issues/11) (T31), as duas em parte |
| Tarefa | Endereço da aba ativa no Chrome e no Edge; depurador, relógio e bloqueio da sessão do Windows; extensões do navegador e do VS Code; monitor adicional e armazenamento removível |
| Tipo / status | feat / EM REVISÃO |
| Versão / data | 0.3 / 08/12/2026 |
| Responsável | Murilo (@murlokfs) |
| Dependências formais | cliente#7/T11 integrada em `develop` (laço de varredura, regras e captura) |
| Branch de implementação / destino | feat/modos-navegador-e-dispositivos / develop |
| Bases conferidas | cliente 5da8cff; infra 3d5364d; backend 052572a |
| Aprovação | Aprovada pelo Murilo em 08/12/2026, na versão 0.3. O escopo e as decisões D-01 a D-06 são dele; as propostas P-01 a P-09 ficam aceitas como recomendadas |

Histórico: 0.1 cobria endereço web, extensões do navegador e dispositivos externos. A 0.2 inclui, a pedido do Murilo, depurador, relógio e fuso, bloqueio e troca de sessão do Windows, extensões do VS Code durante a sessão, troca de rede e proxy (D-05). A 0.3 retira, também a pedido dele, a troca de usuário, a troca de rede e o proxy, que ficam para outro momento (D-06).

## 1. Contexto

A T11 entregou o laço de varredura de 1 segundo, as regras sem dependência do Windows e o caminho de um achado até a fila. O cliente enxerga programas e janelas, mas não enxerga o que está aberto no navegador, as extensões em uso, o que foi ligado ao computador, nem alteração de relógio ou bloqueio de sessão.

Boa parte da base já existe e é reaproveitada:

- os tipos de evento desta spec já estão no catálogo do cliente (`CLIENT_EVENT_TYPES`) e da API;
- `classify_event` já decide alerta por endereço, por id de extensão e por sinal geral, igual à API;
- o inventário inicial (T24) já lê extensões, monitores, interfaces de rede e proxy;
- o horário de cada evento já é calculado pelo horário da API e um contador monotônico (`ClockBounds`), sem usar o relógio do computador;
- o agendamento de captura por item (`CaptureSchedule`) já limita o print a um a cada 2 minutos.

## 2. Objetivo

Durante o monitoramento autorizado, o cliente:

1. lê o endereço da aba ativa de cada janela do Chrome e do Edge e reconhece página da blacklist;
2. percebe depurador no próprio processo, alteração de relógio ou de fuso e bloqueio da sessão do Windows;
3. sabe quais extensões estão habilitadas no Chrome e no Edge e instaladas no VS Code, no ingresso e durante a sessão;
4. percebe monitor adicional e armazenamento removível.

## 3. Escopo

- **Endereço web:** aba ativa de todas as janelas do Chrome e do Edge, inclusive janela atrás de outra, minimizada, anônima/InPrivate e em modo aplicativo. Evento a cada mudança; alerta quando bate com a blacklist pelo domínio ou por termo contido no endereço (D-03).
- **Integridade:** depurador anexado ao cliente; relógio ou fuso alterados; sessão do Windows bloqueada. Todos são sinais gerais: sempre alerta.
- **Extensões:** habilitadas do Chrome e do Edge, lidas do arquivo de preferências do perfil (D-04); instaladas do VS Code e do VS Code Insiders. As do ingresso vão na situação inicial; as que aparecem durante a sessão geram evento, que é alerta quando o id está na blacklist.
- **Dispositivos externos:** monitor adicional gera alerta (sinal geral); pendrive ou disco externo gera registro.
- **Situação inicial:** revisão da parte de extensões do navegador.
- **Provocador:** cenários `navegador`, `depurador`, `fuso` e `bloqueio`.

## 4. Fora do escopo

| Item | Situação |
| --- | --- |
| Painel lateral de IA (Gemini no Chrome, Copilot no Edge) | Fora, por decisão (D-02). RF-28 e CT-043 ficam não atendidos |
| Troca rápida de usuário do Windows (`windows_session_switched`) | Fora, por decisão (D-06). Fica para outro momento; CT-084 não atendido |
| Troca de rede (`network_changed`) e proxy (`proxy_changed`) | Fora, por decisão (D-06). Ficam para outro momento; RF-32 e CT-048 não atendidos. A situação inicial continua informando rede e proxy como hoje |
| Evento `virtual_machine_detected` (cliente rodando dentro de máquina virtual) | O contrato de eventos atribui à T18, mas a issue #9 não lista e não foi pedido. Fica fora; divergência registrada (P-09). Máquina virtual aberta como programa continua sendo alerta pela T11 |
| Impedir que um depurador seja anexado | T32 (proteção do processo). Aqui só a detecção |
| Custo de CPU e memória com Chrome e Edge abertos (LOAD-006) | T32. Aqui só o tempo de cada leitura |
| A captura de tela em si | T25. O cliente marca quais eventos pedem captura |
| Conexão com domínio da blacklist (CT-049) e serviço auxiliar de rede | Fora, como nas issues |

As issues #9 e #11 continuam abertas para os itens retirados.

Itens das issues que já funcionam e ganham só o teste que faltar: navegador não suportado (Firefox e Opera, pelo modo Processos da T11 e o item 414 do catálogo) e usuário do Windows no pedido de ingresso (a comparação com o SUAP é da API).

## 5. Rastreabilidade

| Origem | O que pede | Nesta entrega |
| --- | --- | --- |
| RF-27 | Endereço da aba ativa de cada janela e reconhecimento dos sites e URLs da blacklist | Atendido |
| RF-28 | Painel lateral de IA | Não atendido, por decisão (D-02) |
| RF-30 | Extensões de navegador e do VS Code da blacklist, no ingresso e durante a sessão | Atendido |
| RF-31 | Monitor adicional e armazenamento removível | Atendido |
| RF-32 | Troca de rede e ativação ou alteração de proxy | Fora desta entrega (D-06) |
| RF-34 | Depurador, alteração do relógio, troca ou bloqueio da sessão do Windows | Depurador, relógio e bloqueio atendidos. Troca de sessão fora (D-06) |
| RF-36 | Captura de tela ao registrar alerta | O cliente pede a captura; quem captura é a T25 |
| RNF-08 | Ordem dos eventos independente do relógio do computador | Já atendido pela T24; esta entrega acrescenta o alerta |
| RN-19 | Sinais gerais sempre ativos | Atendido para os sinais desta spec |
| `PT-PD-12` | Monitor adicional, troca de rede e proxy são sinais gerais | Monitor adicional atendido. Rede e proxy fora (D-06) |

Casos do plano de testes: seção 9.

## 6. Regras de negócio

- **RN-A.** O cliente só lê o navegador, os arquivos de extensões, os dispositivos e o estado da sessão durante o monitoramento autorizado. O inventário inicial, depois do aceite do aviso, continua como na T24.
- **RN-B.** Cada janela do navegador tem um endereço atual. Mudou, gera `browser_url_changed`. Fechar a janela não gera evento.
- **RN-C.** O endereço é alerta quando o domínio é igual a um domínio da blacklist ou subdomínio dele, ou quando o endereço contém um termo da blacklist, sem diferenciar maiúsculas. Caso contrário é registro.
- **RN-D.** Leitura com a barra de endereço em edição é descartada: o que está ali é o texto digitado, não a página aberta.
- **RN-E.** Extensão habilitada do navegador é a que consta no perfil sem motivo de desativação e não é embutida no próprio navegador.
- **RN-F.** Os sinais gerais desta spec (depurador, relógio, bloqueio de sessão e monitor adicional) são sempre alerta, com ou sem blacklist. Armazenamento removível é sempre registro.
- **RN-G.** Cada sinal gera um evento quando a situação aparece, e não a cada varredura enquanto ela dura.
- **RN-H.** O print segue a regra da T11 para o endereço (janela em foco, no máximo um a cada 2 minutos por item). Os demais alertas pedem captura no próprio evento, menos o bloqueio de sessão, em que não há tela para capturar.

## 7. Requisitos técnicos

### 7.1 Organização

A separação da T11 continua: coletores não conhecem as regras, as regras não conhecem o Windows, e `argos-client/src/monitor.rs` leva os dados de um para o outro.

| Onde | O que entra |
| --- | --- |
| `argos-collectors` | `win_browser.rs` (janelas e barra de endereço), `win_integrity.rs` (depurador, relógio, fuso e sessão), `extensions.rs` (arquivo de preferências do navegador e pastas do VS Code, sem nada de Windows), `win_devices.rs` (monitores e unidades). A trait `Machine` ganha as leituras novas |
| `argos-rules` | `browser.rs`, `integrity.rs`, `extensions.rs`, `devices.rs`. `Modes::scan` passa a receber uma estrutura com todas as leituras da volta. `classify_event` troca "começa com" por "contém" na regra `urls` |
| `argos-client` | `monitor.rs` lê as fontes novas e faz o mapeamento |
| `argos-provoker` | cenários novos |

Nenhuma dependência nova. Da crate `windows` entram só recursos adicionais nos coletores.

Frequência das leituras, com os custos medidos na seção 7.9:

| Leitura | Frequência |
| --- | --- |
| Endereço do navegador | 1 s, em thread própria |
| Depurador, relógio, fuso e sessão | 1 s |
| Monitores e unidades | 1 s |
| Extensões (navegador e VS Code) | 5 s |

### 7.2 Endereço web

**Como é lido.** A barra de endereço do Chrome e do Edge é um elemento de interface com a classe `OmniboxViewViews`, igual nos dois e independente do idioma. O cliente lê o valor dela pela UI Automation, a interface que os leitores de tela usam.

1. A cada varredura, lista as janelas de topo com a classe `Chrome_WidgetWin_1` cujo processo é `chrome.exe` ou `msedge.exe` (pelo nome do arquivo ou pelo nome original do executável, o que cobre o navegador renomeado).
2. Para cada janela nova, procura a barra de endereço só dentro da interface do navegador, sem entrar no conteúdo da página, com limite de profundidade e de elementos. A referência encontrada fica guardada por janela.
3. Nas varreduras seguintes, relê só o valor e o estado de edição pela referência guardada. Referência inválida é descartada e procurada de novo.
4. Janela sem barra (ferramentas do desenvolvedor destacadas, vídeo flutuante) não é procurada de novo por 30 segundos.

**Thread própria.** A leitura roda em uma thread dedicada, criada com o cliente e acionada pela varredura. A varredura espera a resposta por até 300 ms; sem resposta, segue sem os dados do navegador naquela volta e não empilha outro pedido. Assim um navegador travado não atrasa a leitura de processos. As chamadas da UI Automation têm tempo-limite de 1 segundo.

**Propriedades lidas.** Só classe, tipo do elemento, valor e estado de edição. O cliente não pede identificador de automação, nome, texto da página nem padrões de leitor de tela, para não fazer o navegador ligar a acessibilidade do conteúdo da página, que pesa.

**Normalização** (função pura em `argos-rules`):

| Valor da barra | Endereço enviado |
| --- | --- |
| vazio, ou barra em edição | nada (leitura descartada) |
| `chatgpt.com/c/abc?x=1#topo` | `https://chatgpt.com/c/abc?x=1` |
| `www.exemplo.com/chat` | `https://www.exemplo.com/chat` |
| `https://exemplo.com/a`, `http://exemplo.com/a` | igual |
| `chrome://settings`, `edge://settings`, `file:///...`, `about:blank` | igual |
| texto que não forma endereço | nada |

- Sem protocolo, o cliente completa com `https://`. O Chrome esconde `https://` e `www.`; o Edge esconde só `https://`. O `www.` não é reposto nem retirado: vai como o navegador mostra.
- Usuário e senha embutidos no endereço são retirados. O trecho depois de `#` é retirado (P-03).
- O endereço é cortado em 2.048 caracteres.

**Evento `browser_url_changed`.**

| Campo de `data` | Significado |
| --- | --- |
| `browser` | `chrome` ou `edge` |
| `url` | Endereço normalizado |
| `pid` | Processo dono da janela |
| `focused` | `true` quando a janela estava em foco na leitura |
| `already_open` | `true` na primeira varredura do monitoramento, para a página que já estava aberta |
| `still_active` | `true` no evento de captura repetida (seção 7.6) |

Sai um evento por janela quando o endereço normalizado difere do último enviado para ela. Trocar de aba conta como mudança.

**Classificação.** `classify_event` continua comparando `domains` pelo domínio e passa a comparar `urls` por trecho contido no endereço, sem diferenciar maiúsculas; termo vazio é ignorado. Mudou a versão da blacklist, os endereços abertos são reavaliados: o que passou a ser alerta gera evento novo com `already_open = true`.

### 7.3 Integridade

Leituras baratas, feitas a cada varredura. Cada uma gera evento quando a situação aparece.

**Depurador (`debugger_attached`).** O cliente pergunta ao Windows se há depurador ligado ao próprio processo (`IsDebuggerPresent` e `CheckRemoteDebuggerPresent`). Passou a haver, alerta. `data`: `already_attached = true` quando já havia no início do monitoramento.

**Relógio (`clock_changed`, `kind = "clock"`).** A cada varredura o cliente compara quanto andou o relógio do computador com quanto andou o contador monotônico, que ninguém ajusta. Diferença acima de 5 segundos entre duas varreduras é alteração do relógio (P-06). `data`: `shift_seconds`, positivo quando o relógio foi adiantado.

**Fuso (`clock_changed`, `kind = "timezone"`).** O identificador do fuso do Windows é lido junto; mudou, alerta. `data`: `from`, `to`, `offset_minutes_from` e `offset_minutes_to`. A entrada e a saída do horário de verão, que não mudam o identificador, não geram evento.

**Bloqueio (`windows_session_locked`).** O cliente consulta o estado da própria sessão do Windows. Passou a bloqueada, alerta. O desbloqueio não tem tipo de evento no catálogo e não gera nada.

O horário e a ordem desses eventos, como de todos os outros, vêm do horário da API e da sequência, não do relógio alterado.

### 7.4 Extensões

**Navegador: fonte.** Arquivo `Secure Preferences` (e `Preferences`, quando a lista estiver nele) de cada perfil em `%LOCALAPPDATA%\Google\Chrome\User Data` e `%LOCALAPPDATA%\Microsoft\Edge\User Data`. Só a chave `extensions.settings` é interpretada. Cada entrada traz a origem (`location`), os motivos de desativação (`disable_reasons`) e o manifesto.

**Navegador: habilitada** é a entrada com origem diferente de componente do navegador (5 e 10) e sem motivo de desativação (`disable_reasons` vazio ou ausente, e `state` diferente de 0 nos perfis antigos). Isso inclui a extensão carregada em modo desenvolvedor, que o inventário por pasta não enxergava.

**VS Code: fonte.** Pastas `~/.vscode/extensions` e `~/.vscode-insiders/extensions`, pela leitura que o inventário já faz: uma pasta por extensão, com `package.json`, descontadas as marcadas em `.obsolete`. O VS Code não grava em arquivo simples se a extensão está desabilitada, então aqui vale a instalada (P-08).

**Situação inicial.** O inventário do ingresso passa a usar a leitura das habilitadas para o navegador (P-07). O VS Code não muda. O formato do pedido não muda.

**Durante a sessão.** A cada 5 segundos o cliente confere data e tamanho dos arquivos de preferências e a lista de pastas do VS Code, e relê só o que mudou. Id que não estava presente e passou a estar gera evento. Arquivo ilegível numa volta (o programa está gravando) é tentado de novo na seguinte, sem dar extensão por removida.

**Eventos `browser_extension_detected` e `vscode_extension_detected`.**

| Campo de `data` | Significado |
| --- | --- |
| `browser` | `chrome` ou `edge` (só no evento do navegador) |
| `extension_id` | Id da extensão; no VS Code, `editor.nome` |
| `name` | Nome do manifesto, quando não for um marcador de tradução |
| `version` | Versão do manifesto |
| `source` | `store`, `developer` (modo desenvolvedor), `command_line` ou `external` (só no evento do navegador) |
| `already_installed` | `true` quando a extensão da blacklist já estava lá no início do monitoramento ou na troca de versão da blacklist |

É alerta quando `extension_id` está em `extension_ids` de um item da blacklist, e registro caso contrário. Desabilitar ou remover não gera evento; voltar gera.

### 7.5 Dispositivos externos

**Monitor adicional (`monitor_connected`).** A cada varredura o cliente conta as saídas de vídeo ativas pela configuração de vídeo do Windows, que conta também a tela duplicada. Aumentou, alerta.

| Campo de `data` | Significado |
| --- | --- |
| `monitors` | Quantidade de monitores ativos agora |
| `previous` | Quantidade na leitura anterior |
| `already_connected` | `true` quando já havia mais de um monitor no início do monitoramento |

**Armazenamento removível (`removable_storage_connected`).** A cada varredura o cliente lê as letras de unidade. Para letra nova, pergunta ao Windows o tipo: unidade removível, ou disco fixo ligado por USB, cartão ou FireWire. Gera registro.

| Campo de `data` | Significado |
| --- | --- |
| `drive` | Letra da unidade, como `E:` |
| `kind` | `removable` (pendrive, cartão) ou `external` (disco externo) |
| `bus` | `usb`, `sd` ou `other` |
| `already_connected` | `true` quando já estava conectado no início do monitoramento |

Rótulo, número de série, tamanho e conteúdo da unidade não são lidos.

### 7.6 Captura

- **Endereço:** regra da T11 (`CLI-007-P-11`), com o mesmo agendamento por item. O alerta sai na hora, com ou sem foco. O pedido de captura sai quando a janela daquele endereço está em foco: no próprio evento, se já estava, ou em um evento novo com `still_active = true` quando ela ganha foco. Enquanto o endereço continua aberto e a janela em foco, nova captura no máximo a cada 2 minutos por item.
- **Extensão, monitor, depurador e relógio:** pedem captura no próprio evento, uma vez. Não têm janela própria.
- **Bloqueio de sessão:** sem captura. A tela do usuário não está disponível nesse momento.

### 7.7 Provocador

| Cenário | O que faz | Quem roda |
| --- | --- | --- |
| `navegador <chrome\|edge> <endereço> [atras] [anonima] [segundos]` | Abre o navegador com perfil temporário no endereço dado. `atras` abre uma segunda janela por cima; `anonima` usa janela anônima ou InPrivate. Ao terminar, encerra só o que abriu e apaga o perfil temporário | Ensaio e você |
| `depurador <pid> [segundos]` | Anexa-se como depurador ao processo indicado e solta, sem encerrá-lo | Ensaio e você |
| `fuso [segundos]` | Troca o fuso do Windows e devolve o anterior ao terminar | Você. Mexe em configuração da máquina |
| `bloqueio` | Bloqueia a sessão, como Win + L | Você |

Extensão, monitor, pendrive e relógio (que exige administrador) não têm cenário: simular exigiria alterar o perfil real do navegador, ter o aparelho ou ter privilégio. São testes manuais (seção 9).

### 7.8 Segurança e dados

- O endereço pode trazer dado pessoal (termo de busca, nome em caminho de arquivo). Segue só para a fila local e para a API; não vai para log nem para a saída do cliente. Os tipos que o carregam não implementam `Debug`.
- O aviso de monitoramento já informa a coleta do endereço da aba ativa, das extensões e dos monitores e pendrives.
- Do arquivo de preferências só se usa a lista de extensões. Histórico, cookies, senhas e favoritos não são lidos.
- Os testes na máquina real conferem só a forma dos eventos.
- Nenhuma variável de ambiente muda as pastas lidas pelo cliente. As pastas são parâmetro só nos testes.

### 7.9 Resultado das sondas de 08/12/2026

Windows 11, Chrome 158.0.8127.108 e Edge 158.0.4370.61. Navegadores com perfil temporário e página sintética local. Scripts descartáveis, fora do repositório.

| Verificação | Chrome | Edge |
| --- | --- | --- |
| Classe da barra de endereço | `OmniboxViewViews` | `OmniboxViewViews` |
| Busca da barra pela classe | 3,8 ms | 3,4 ms |
| Releitura pela referência guardada | 0,46 ms | 0,24 ms |
| Leitura do estado de edição | 0,07 ms | 0,11 ms |
| Janela atrás, minimizada, anônima/InPrivate e modo aplicativo | lê | lê |
| Esconde `http(s)://` | sim | sim (mostra em página de erro) |
| Esconde `www.` | sim | não |
| Barra em edição | devolve o texto digitado, com o estado de edição ligado | idem |
| Nova guia | valor vazio | valor vazio |
| Endereço completo no conteúdo da página | apareceu em uma rodada e não na outra | não apareceu |
| Percorrer a interface inteira | 244 ms (44 elementos) | 177 ms (55 elementos) |

| Outras leituras | Resultado |
| --- | --- |
| Estado da sessão do Windows | 0,08 ms por consulta; distingue bloqueada e desbloqueada, ativa e desconectada |
| Arquivo de preferências | 26 KB (Chrome) e 52 KB (Edge); `disable_reasons` é lista, vazia quando habilitada; `state` não aparece mais no Chrome 158 |
| Pastas de extensões do VS Code | 26 pastas, listadas em 0,3 ms; há `.obsolete` e `extensions.json` |

Conclusões: a barra é a fonte do endereço e a referência tem de ser guardada, porque percorrer a interface a cada segundo custaria centenas de milissegundos; o conteúdo da página não é fonte confiável.

## 8. Critérios de aceitação

- **CA-01.** Página da blacklist aberta no Chrome e no Edge gera alerta com o endereço, na janela da frente e na de trás.
- **CA-02.** O mesmo vale em janela anônima e InPrivate.
- **CA-03.** Página fora da blacklist gera registro com o endereço.
- **CA-04.** Termo da blacklist contido no endereço gera alerta, inclusive quando está nos parâmetros.
- **CA-05.** Texto digitado na barra não gera evento.
- **CA-06.** Página da blacklist já aberta no início do monitoramento gera alerta com `already_open`.
- **CA-07.** Depurador anexado ao cliente gera alerta, uma vez.
- **CA-08.** Relógio alterado além da tolerância gera alerta com o deslocamento; fuso trocado gera alerta com o fuso anterior e o novo. O horário e a ordem dos eventos não acompanham a alteração.
- **CA-09.** Sessão bloqueada gera alerta, sem pedido de captura.
- **CA-10.** Extensão habilitada no navegador durante a sessão gera evento; com id da blacklist, alerta. Extensão desabilitada e extensão embutida não geram evento.
- **CA-11.** Extensão instalada no VS Code durante a sessão gera evento; com id da blacklist, alerta.
- **CA-12.** A situação inicial lista as extensões habilitadas do Chrome e do Edge, inclusive em modo desenvolvedor.
- **CA-13.** Aumento na quantidade de monitores gera alerta. Mais de um monitor no início gera alerta com `already_connected`.
- **CA-14.** Unidade removível nova gera registro, sem rótulo nem número de série.
- **CA-15.** Fora do monitoramento autorizado nada é lido.
- **CA-16.** Navegador que não responde não atrasa a varredura de processos.
- **CA-17.** `argos-rules` continua sem dependência do Windows.
- **CA-18.** Nenhum endereço aparece em log ou na saída do cliente.

## 9. Estratégia de testes

| Nível | O que cobre |
| --- | --- |
| Regras, com dados falsos (`argos-rules/tests`) | Normalização do endereço; mudança por janela; alerta por domínio e por termo; `already_open`; reavaliação na troca de versão; captura com foco e intervalo; depurador; relógio dentro e fora da tolerância; fuso; bloqueio de sessão; extensão nova, desabilitada e embutida; monitor a mais; unidade nova |
| Coletores | Arquivo de preferências em pasta temporária (habilitada, desabilitada, componente, modo desenvolvedor, arquivo ilegível); pastas do VS Code em pasta temporária; forma das leituras reais de sessão, fuso, monitores e unidades |
| Cliente (`tests/monitor.rs`), com máquina falsa | Eventos chegando à fila; navegador sem resposta não segura a varredura; nada lido fora do monitoramento |
| Ensaio na máquina real (`examples/`) | Cliente real, `argos-mock` e provocador: CA-01 a CA-07 nos dois navegadores, tempo da varredura com as janelas abertas e checagem de que a leitura não liga a acessibilidade do conteúdo da página |
| Manual, por você | `chatgpt.com` no Chrome e no Edge, na frente e atrás; janela anônima; Win + L; mudar o fuso; mudar o relógio (com administrador); instalar ou habilitar uma extensão no navegador e no VS Code; segundo monitor; pendrive |

Casos do plano de testes:

| Caso | Cobertura |
| --- | --- |
| CT-040 · Site da blacklist na aba ativa | Regras + ensaio + manual. O print depende da T25 |
| CT-041 · URL da blacklist em site liberado | Regras + ensaio, pelo termo contido |
| CT-042 · Janela anônima | Ensaio + manual |
| CT-082 · Site da blacklist em janela sem foco | Regras + ensaio + manual |
| CT-043 · Painel lateral de IA | NÃO ATENDIDO, por decisão (D-02) |
| CT-051 · Depurador anexado ao cliente | Detecção: regras + ensaio. A negação da anexação é da T32 |
| CT-106 · Relógio e fuso alterados | Regras + manual (`fuso` pelo provocador; relógio com administrador) |
| NFR-08 · Ordenação | Já atendido pela T24; conferido no teste manual do CT-106 |
| CT-107 · Sessão bloqueada | Regras + manual |
| CT-084 · Troca de usuário do Windows | NÃO ATENDIDO nesta entrega, por decisão (D-06) |
| CT-006, TRN-05A · Usuário do Windows diferente do SUAP | Já atendido; teste de que o campo vai no pedido |
| CT-096 · Navegador não suportado | Já atendido pela T11; teste de regras |
| CT-046 · Extensão de IA no navegador | Regras + coletores + manual. Alerta condicionado ao id no catálogo (L-04) |
| CT-083 · Extensão do VS Code | Regras + coletores + manual |
| CT-047 · Monitor adicional e pendrive | Regras + manual |
| CT-048 · Troca de rede e proxy | NÃO ATENDIDO nesta entrega, por decisão (D-06) |
| CT-026, CT-078 · Situação inicial | Coletores, na parte revista (extensões do navegador) |

## 10. Plano de implementação

1. Regras: estrutura única de leituras em `Modes::scan`; endereço; integridade; extensões; dispositivos; troca da regra `urls` para termo contido. Testes com dados falsos.
2. Coletores: thread do navegador; integridade; extensões (com o inventário inicial passando a usá-la); monitores e unidades.
3. Ligação ao agente em `monitor.rs`, com os testes da máquina falsa.
4. Provocador: cenários da seção 7.7.
5. Ensaio na máquina real e medições.
6. Revisão do código, README e esta spec com os resultados.

Uma branch, com commits separados por modo. Commits e PR só a pedido, sem assinatura de ferramenta, com menção às issues #9 e #11; pode sair em um PR ou em dois, como você preferir na hora.

## 11. Dependências e decisões

### Decisões tomadas (Murilo, 08/12/2026)

| Id | Decisão |
| --- | --- |
| D-01 | A entrega junta partes das issues #9 e #11 numa spec só |
| D-02 | O painel lateral de IA do navegador é ignorado. RF-28 e CT-043 ficam não atendidos |
| D-03 | Página da blacklist é reconhecida pelo domínio ou por termo contido no endereço. A regra `urls` deixa de ser "começo do endereço" |
| D-04 | Extensão ativa do navegador é a habilitada. Desabilitada e embutida não geram evento |
| D-05 | Entram também depurador, relógio e fuso, bloqueio e troca de sessão do Windows, extensões do VS Code durante a sessão, troca de rede e proxy |
| D-06 | Troca de usuário, troca de rede e proxy saem desta entrega e ficam para outro momento. Altera a D-05 |

### Propostas (aceitas como recomendadas na aprovação de 08/12/2026)

| Id | Assunto | Recomendado |
| --- | --- | --- |
| P-01 | O que já existe no início do monitoramento | Mesma ideia do `already_running` da T11. Página aberta: evento com `already_open`, alerta se for da blacklist. Extensão: só a da blacklist, com `already_installed`. Mais de um monitor e depurador: alerta com `already_connected` e `already_attached`. Pendrive: registro com `already_connected` |
| P-02 | Print do alerta de endereço | Regra da T11: só com a janela em foco, no máximo a cada 2 minutos por item |
| P-03 | Parte do endereço enviada | Endereço inteiro com os parâmetros, que são evidência (termo de busca), sem usuário e senha e sem o trecho depois de `#`, que costuma carregar credencial de sessão. Corte em 2.048 caracteres |
| P-04 | Print dos outros alertas | Captura no próprio evento, menos no bloqueio de sessão |
| P-05 | Desbloqueio da sessão | Sem evento: o catálogo não tem tipo para isso |
| P-06 | Tolerância do relógio | 5 segundos entre duas varreduras. Abaixo disso é ajuste normal do serviço de hora do Windows |
| P-07 | Situação inicial de extensões do navegador | Passa a usar a leitura das habilitadas, para o professor ver a mesma lista que o monitoramento usa |
| P-08 | Extensões do VS Code | Vale a instalada. O estado "desabilitada" fica num banco interno do VS Code, que o cliente não lê |
| P-09 | Cliente rodando dentro de máquina virtual (`virtual_machine_detected`) | Fora desta entrega. Registrar a divergência entre o contrato de eventos, que atribui à T18, e a issue #9, que não lista |

### Reflexos em outros repositórios

A D-03 só fica completa quando os três lados mudam. Os dois PRs abaixo foram abertos em 09/12/2026 e aguardam revisão.

| Repositório | Mudança |
| --- | --- |
| argos-backend | `Blacklist.matchesUrl`: `urls` por trecho contido, ignorando termo vazio, e o domínio comparado sem o ponto final, com os testes. O item livre de site do preset é gravado como o navegador mostra o endereço: sem protocolo, sem `www.` no começo, sem ponto final no domínio, sem o trecho depois de `#` e sem barra no fim. Enquanto isso não entra, o alerta por termo que não está no começo do endereço chega marcado como divergência de classificação. [PR #57](https://github.com/Argos-Exam-Monitor-System/argos-backend/pull/57) |
| argos-infra (`docs/project`) | Contrato de eventos: `browser_url_changed` passa a dizer "trecho contido"; campos de `data` dos eventos desta spec. Registro das decisões D-01 a D-06 e da P-09. [PR #70](https://github.com/Argos-Exam-Monitor-System/argos-infra/pull/70) |

### Limitações conhecidas

- **L-01.** Termo do catálogo escrito com `http://` ou `www.` não bate no Chrome, que esconde o `www.` e mostra a página `http://` como `https://`. O item livre de site do preset não tem esse problema: a API tira o protocolo e o `www.` ao montar a blacklist da sessão (backend, PR #57). Regra de domínio não é afetada, e o domínio com ponto final (`chatgpt.com.`) é comparado sem ele, no cliente e na API.
- **L-02.** Página `http://` sai como `https://`, porque o navegador não mostra o protocolo.
- **L-03.** Perfil do navegador em pasta fora do padrão (`--user-data-dir`) não tem as extensões lidas. A leitura do endereço não é afetada, e a linha de comando do navegador aparece no evento de processo da T11.
- **L-04.** As quatro extensões de navegador do catálogo (Sider, Monica, Merlin e MaxAI) estão sem id. O cliente detecta a extensão, mas ela só vira alerta quando o catálogo tiver os ids. Pendência do backend, já registrada nas decisões do projeto. As do VS Code têm id e alertam.
- **L-05.** O Chrome grava o arquivo de preferências com atraso de alguns segundos; a extensão habilitada pode levar esse tempo para ser percebida.
- **L-06.** Celular ligado sem letra de unidade (modo de transferência de mídia) não é percebido.
- **L-07.** A contagem com tela duplicada não pôde ser conferida: a máquina de desenvolvimento tem um monitor só.
- **L-08.** A leitura do endereço depende da classe `OmniboxViewViews`. Mudança no Chrome ou no Edge pode quebrá-la; o risco já consta na estratégia de testes do projeto.
- **L-09.** Outros navegadores baseados no Chromium (Brave, Vivaldi) não são lidos nem estão no item "Navegador não suportado" do catálogo. Outros editores baseados no VS Code (Cursor, Windsurf) não têm as extensões lidas; os dois já são itens do catálogo como programa.
- **L-10.** Relógio corrigido em mais de 5 segundos pelo próprio serviço de hora do Windows gera alerta. O evento traz o deslocamento, para o professor avaliar.
- **L-11.** Bloqueio e desbloqueio dentro do mesmo segundo podem passar sem evento. Na prática o desbloqueio exige senha ou PIN e leva mais que isso.
- **L-12.** Sessão aberta por Área de Trabalho Remota não é sinalizada por esta entrega.
- **L-13.** Troca rápida de usuário não tem evento próprio nesta entrega (D-06). O Windows costuma bloquear a sessão ao trocar de usuário, o que geraria o alerta de bloqueio; isso não foi verificado.
- **L-14.** Observado na sonda: a situação inicial informa proxy ligado quando só a opção "detectar automaticamente" do Windows está marcada, que é o padrão. A correção fica para quando o proxy entrar (D-06).

## 12. Registro de implementação e validação

Implementado na branch `feat/modos-navegador-e-dispositivos`, a partir de `develop` em 5da8cff, e enviado em 09/12/2026 no [PR #27](https://github.com/Argos-Exam-Monitor-System/argos-client/pull/27).

| Verificação | Observado | Estado |
| --- | --- | --- |
| Leitura das issues #9 e #11, de `docs/project` (infra 3d5364d), do catálogo V3 e do contrato de eventos do backend (052572a) | Escopo, casos e regras identificados; divergências registradas em D-02, D-06 e P-09 | PASS: inspeção documental |
| `cargo fmt --all -- --check` | Sem diferenças | PASS |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` | Sem avisos | PASS |
| `cargo test --workspace --locked` | 244 testes, nenhum falhou. Eram 179. Novos: 37 em `argos-rules/tests/environment.rs`, 17 nos coletores, 6 em `argos-client/tests/monitor.rs` e 6 no provocador; saiu 1 do inventário, trocado por outro sobre a leitura nova | PASS |
| Cada commit do PR conferido em cópia de trabalho separada, com `cargo fmt --all -- --check` e `cargo test --workspace --locked` | 215, 231, 237, 243, 243, 243 e 244 testes, sem falha. A primeira conferência reprovou três testes do monitor no terceiro commit, que dependiam de itens do `argos-mock` deixados para um commit posterior; os commits foram reagrupados antes do envio | PASS |
| `cargo tree -p argos-rules --locked` | Nenhuma crate do Windows | PASS (CA-17) |
| Ensaio `environment_probe` na máquina real | Todos os casos abaixo, sem nenhum por verificar; o relatório não fica no repositório | PASS |
| Ensaio `modes_probe` da T11, depois de a parte comum dos dois ensaios ir para `examples/common` | 10 casos PASS; a troca de título (CT-045) saiu como FAIL e o console clássico como NÃO VERIFICADO, os dois por perda de foco. Detalhe logo depois da tabela de revisão | A REPETIR com a máquina parada |
| Testes manuais da seção 9 (relógio, fuso, bloqueio, extensão, monitor e pendrive) | Dependem de quem está na máquina ou do aparelho | A EXECUTAR, por você |
| CI no GitHub (`Windows`, PR #27) | Formatação, análise estática e testes no `windows-latest`, no commit 38eac6a | PASS |

### Ensaio de 08/12/2026

Mesmo `Agent` e mesmo `Monitor` da bandeja, coletores reais, `argos-mock` no lugar da API e o provocador, em Windows 11 Pro build 26300, sem privilégio de administrador, com Chrome 158 e Edge 158 abertos pelo provocador em perfil temporário e endereços terminados em `.invalid`, que não saem para a rede. Binários de depuração. A saída do ensaio traz o endereço só quando é do próprio ensaio; o restante da máquina aparece como contagem.

Foram sete rodadas. As cinco primeiras apontaram os defeitos da tabela de revisão; a sexta passou em tudo, menos na medição de acessibilidade, que rodou com um provocador desatualizado; a sétima, registrada aqui, passou em todos os casos nos dois navegadores.

| Caso | Observado no Chrome e no Edge | Estado |
| --- | --- | --- |
| Página da blacklist aberta antes de o monitoramento começar | Um `browser_url_changed` de alerta por janela, item `Synthetic AI`, com `already_open = true` | PASS (CA-06) |
| `navegador <n> child.synthetic.invalid/frente` | Um alerta do item `Synthetic AI`, pelo subdomínio, com o endereço completado com `https://` e `focused = true` | PASS (CA-01, CT-040) |
| `navegador <n> exemplo.invalid/pagina` | Um registro com o endereço | PASS (CA-03) |
| `navegador <n> exemplo.invalid/busca?ir=/Synthetic-Term` | Um alerta do item `Synthetic Term`, pelo termo dentro dos parâmetros de um site liberado | PASS (CA-04, CT-041) |
| `navegador <n> child.synthetic.invalid/atras atras` | Um alerta com o endereço que apareceu na janela de trás, sem `focused` | PASS (CA-01, CT-082) |
| Página de espera do mesmo cenário, que é um arquivo do computador | Um registro com endereço `file:///` | PASS |
| `navegador <n> child.synthetic.invalid/anonima anonima` | Um alerta, em janela anônima e em InPrivate | PASS (CA-02, CT-042) |
| Endereço da blacklist digitado na barra, sem navegar | O coletor passou a marcar a janela como em edição e nenhum evento saiu para o texto; a página aberta tinha saído antes, como registro | PASS (CA-05) |
| Fechar as janelas | Nenhum evento de endereço | PASS (RN-B) |
| Pedido de captura | Com a janela em foco, o próprio alerta já pede a captura. Nas rodadas em que a janela da página ganhou o foco depois, saiu um evento novo com `still_active = true` | PASS (P-02) |
| Ler o endereço não liga a acessibilidade da página | Controle com a acessibilidade ligada de propósito: a consulta do ensaio viu 10 elementos de página no Chrome e 7 no Edge. Navegador comum, sem o cliente: 0. Janela que o cliente já lia havia mais de 8 segundos: 0 | PASS |
| `depurador <pid do cliente>` | Um `debugger_attached` de alerta, sem `already_attached`; depois de solto, nenhum outro | PASS (CA-07, CT-051) |

Critérios de aceitação:

| Critério | Evidência | Estado |
| --- | --- | --- |
| CA-01 a CA-07 | Testes das regras e do cliente com máquina falsa, e o ensaio acima | PASS |
| CA-08 · Relógio e fuso | Regras: `clock_moved_beyond_the_tolerance_alerts_with_the_shift`, `slow_scan_is_not_a_clock_change` e `time_zone_change_alerts_and_daylight_saving_does_not`. Coletor: fuso e relógio lidos nesta máquina | PASS nos testes; na máquina real A EXECUTAR (`fuso` e relógio com administrador) |
| CA-09 · Sessão bloqueada | Regras: `session_lock_alerts_without_capture_and_unlock_is_silent`. Coletor: o estado da sessão foi lido como desbloqueada | PASS nos testes; `bloqueio` A EXECUTAR |
| CA-10 · Extensão do navegador | Regras, coletor em pasta temporária (habilitada, desabilitada, embutida, modo desenvolvedor, perfil antigo, arquivo ilegível) e cliente (`extensions_are_checked_every_few_scans_and_the_new_one_is_reported`) | PASS nos testes; no navegador real A EXECUTAR |
| CA-11 · Extensão do VS Code | Regras e coletor em pasta temporária, com `.obsolete` | PASS nos testes; no VS Code real A EXECUTAR |
| CA-12 · Situação inicial | `inventory_reads_every_profile_once_and_fails_on_a_broken_file`: todos os perfis, uma vez por id, e falha em vez de lista incompleta | PASS |
| CA-13 · Monitor adicional | Regras: `additional_monitor_alerts_when_the_count_grows` e `more_than_one_monitor_at_start_carries_the_flag`. Coletor: 1 monitor lido | PASS nos testes; com segundo monitor A EXECUTAR (L-07) |
| CA-14 · Unidade removível | Regras: `removable_drive_is_a_record_with_only_letter_kind_and_bus`. Coletor: nenhuma unidade externa nesta máquina e o disco do sistema fora da lista | PASS nos testes; com pendrive A EXECUTAR |
| CA-15 · Nada lido fora do monitoramento | `environment_is_read_only_while_monitoring_is_authorized` | PASS |
| CA-16 · Navegador que não responde | `browser_that_does_not_answer_does_not_hold_the_other_modes` e `unanswered_browser_keeps_what_was_known` | PASS |
| CA-17 · Regras sem o Windows | `cargo tree -p argos-rules` | PASS |
| CA-18 · Endereço fora de log e de saída | Inspeção: `argos-rules` e `argos-collectors` não escrevem em saída nenhuma; as mensagens do cliente são só de erro; os tipos que carregam o endereço não implementam `Debug`. O ensaio, que é ferramenta de teste, só imprime endereço `.invalid` | PASS: inspeção |

Tempos medidos nas sete rodadas, com binários de depuração e a máquina em uso:

| Medida | Observado |
| --- | --- |
| Primeira leitura de um coletor novo, com duas janelas de navegador (inclui procurar a barra de cada uma) | 42 a 139 ms, sempre dentro da espera de 300 ms |
| Releitura do endereço pela referência guardada, duas janelas | Média de 1,7 a 2,6 ms; a mais longa, 3,3 ms |
| Depurador, sessão, relógio e fuso | 0,05 a 0,11 ms |
| Monitores e unidades | 0,005 a 0,04 ms |
| Extensões, sem mudança nos arquivos | 6,5 a 7,2 ms, a cada 5 varreduras |
| Varredura inteira, com as janelas do ensaio abertas | Média de 9,6 a 17 ms |
| Varredura inteira, sem as janelas do ensaio | Média de 8,1 a 13,6 ms |
| Varredura de partida | 230 a 470 ms. Soma a leitura inicial de processos da T11, a procura da barra de cada janela e a primeira leitura dos arquivos de extensões |

### O que a implementação fez diferente do texto aprovado

As seções 6 a 9 ficam como foram aprovadas. O que mudou no caminho está aqui, para a revisão.

| Ponto | Texto aprovado | Implementado | Motivo |
| --- | --- | --- | --- |
| Barra em edição (RN-D, 7.2) | O estado de edição é o cursor na barra | Dois sinais: o cursor na barra, ou o ícone ao lado dela (classe `LocationIconView`) deixar de ser um botão. O ícone é o botão de informações do site enquanto a barra mostra a página, e deixa de ser quando o texto é digitado | O navegador tira o cursor da barra quando a janela perde o foco. O texto digitado ficava na barra e era lido como endereço da página; achado no ensaio |
| Arquivo do computador (7.2) | `file:///...` segue igual | O Chrome e o Edge mostram o arquivo só como `C:/pasta/arquivo`. O cliente repõe `file:///` | Sem isso o caminho virava `https://C:/...` |
| Caracteres do endereço (7.2) | Não tratava | Espaço, aspas, crase, barra invertida, barra vertical, acento circunflexo, sinais de menor e maior, chaves e colchetes, quando aparecem depois do servidor, seguem codificados (`%20` e semelhantes) | O navegador mostra esses caracteres soltos e a API não acha o domínio num endereço assim; a classificação divergiria |
| Extensão em perfil antigo (RN-E, 7.4) | Habilitada com `state` diferente de 0 | Habilitada só com `state` igual a 1 | Os outros valores também são de extensão que não está em uso. Mais restrito que o texto |
| Resposta atrasada do navegador (7.2) | Sem resposta em 300 ms, a volta segue sem os dados | Igual; a resposta que chega depois vale para a volta seguinte, se tiver até 3 segundos. Uma leitura inteira tem teto de 2 segundos | Não perder a leitura de um navegador lento, sem usar dado velho |
| Arquivo de preferências nunca lido (7.4) | Arquivo ilegível é tentado de novo | Enquanto um arquivo não foi lido nenhuma vez, a lista de partida espera por ele por até 3 leituras | Sem ele, as extensões antigas pareceriam novas na leitura seguinte |
| Unidade do sistema (7.5) | Não tratava | A unidade em que o Windows está nunca conta como externa | Computador com armazenamento interno em cartão |
| Provocador (7.7) | `navegador ... [atras] [anonima]` | Entrou a opção `acessivel`, que liga a acessibilidade da página, só para o controle do ensaio. Em `atras`, a janela abre numa página de espera e só vai para o endereço depois que a segunda janela está por cima | O ensaio precisava de um controle que dissesse se a consulta dele enxerga o conteúdo da página, e de um cenário `atras` que não dependesse de quem abre primeiro |

### Revisão do código

| Achado | O que foi feito | Estado |
| --- | --- | --- |
| Texto digitado na barra de uma janela que perdeu o foco virava alerta de endereço | Sinal do ícone ao lado da barra, conferido por sonda nos dois navegadores | CORRIGIDO; ensaio PASS (CA-05) |
| Arquivo do computador aberto no navegador saía como `https://C:/...` | `normalize` reconhece o caminho do Windows; duas linhas novas na tabela de testes | CORRIGIDO; teste e ensaio PASS |
| O ensaio contava o evento de captura repetida como segundo alerta do mesmo endereço | O ensaio separa a mudança de endereço do pedido de captura | CORRIGIDO no ensaio |
| O cenário `atras` às vezes navegava antes de a segunda janela ficar por cima | Página de espera no provocador; quando o Windows não deixa a segunda janela ficar na frente, o caso sai como NÃO VERIFICADO, e não como falha | CORRIGIDO |
| A medição de acessibilidade dava resultados diferentes entre rodadas | Controle com a acessibilidade ligada de propósito e controle sem o cliente, antes da medição | CORRIGIDO; PASS na sétima rodada |
| O inventário inicial e o monitoramento liam as extensões do navegador por caminhos diferentes | O inventário passou a usar a leitura das habilitadas (P-07); a leitura antiga por pasta e o teste dela saíram | REORGANIZADO |
| `Modes::scan` receberia sete parâmetros | Recebe uma estrutura só, `Readings` | REORGANIZADO |
| Os dois ensaios repetiam a partida do cliente, do `argos-mock` e do provocador | Parte comum em `examples/common`, sem mudar os casos nem o julgamento do `modes_probe` | REORGANIZADO; `modes_probe` a repetir |

O `modes_probe` foi executado de novo depois da reorganização, com a máquina em uso. Passaram os casos de programa, executável renomeado, linha de comando, janela fora da captura, janela própria do item e os três sem blacklist válida. O caso da troca de título saiu como FAIL: o cliente registrou a janela do provocador em foco com o primeiro título e não registrou o segundo. O caso do console clássico saiu como NÃO VERIFICADO, por o console não ter ficado em foco. Para entender o primeiro, o cenário `titulo` foi rodado sozinho quatro vezes, olhando a janela em foco a cada 250 ms: nas quatro, outra janela da máquina tomou o foco entre 0,75 e 2,5 segundos depois de a janela do provocador abrir, e o título troca a cada 2 segundos. O caminho que lê o foco e o título não foi alterado nesta entrega, e os testes dele continuam passando (`title_change_in_the_same_window_is_seen_only_by_the_scan`, `focus_notice_is_recorded_without_waiting_for_the_scan`). A SPEC-007 já registra que esses casos dependem de a máquina estar parada. Falta repetir o `modes_probe` assim; até lá o resultado dele nesta branch é o descrito aqui.

### Limitações

Além de L-01 a L-14:

- **L-15.** Reconhecer o texto digitado na janela sem foco depende também da classe `LocationIconView`. Sem o ícone, como na janela em modo aplicativo, vale só o cursor na barra.
- **L-16.** Janela com a barra vazia (página de nova guia) fica com o último endereço enviado. Se ele era da blacklist e a janela está em foco, o pedido de captura repetida continua saindo com esse endereço, e o print mostrará a nova guia.
- **L-17.** Relógio, fuso, bloqueio, extensão, monitor e pendrive não foram exercitados na máquina real: os cenários `fuso` e `bloqueio` mexem na máquina de quem roda, e os demais pedem o aparelho, privilégio ou alterar o perfil real do navegador. Ficam cobertos por testes com dados falsos e pelos testes manuais.
- **L-18.** Janela minimizada e modo aplicativo foram conferidos na sonda da seção 7.9, não no ensaio.
- **L-19.** Os tempos são de binários de depuração, com a máquina em uso. O custo de CPU e memória com o cliente de release é da T32.
- **L-20.** A captura ainda não existe (T25): o evento que a pede segue sem evidência.
- **L-21.** Enquanto o backend compara `urls` pelo começo do endereço, o alerta por termo no meio do endereço chega à API como divergência de classificação (seção 11, reflexos).
- **L-22.** Corrige a L-01: o termo escrito com `https://` bate, porque o cliente completa o protocolo antes de comparar. É assim que o item Hugging Face Chat do catálogo (`https://huggingface.co/chat`) é reconhecido. Não batem o termo com `http://`, em página que o navegador mostra sem protocolo, e o termo com `www.` no Chrome, que o esconde; no Edge, que mostra o `www.`, esse termo bate. Coberto por teste em `argos-rules/tests/environment.rs`.

## 13. Definition of Done

- Critérios CA-01 a CA-18 atendidos, com a evidência na seção 12. *Feito nos testes e no ensaio; faltam os testes manuais de CA-08 a CA-11, CA-13 e CA-14.*
- `cargo fmt`, `cargo clippy` e `cargo test` do CI verdes. *Verdes na máquina e no CI do PR #27.*
- Ensaio na máquina real registrado, com o que não pôde ser verificado dito claramente. *Feito; falta repetir o `modes_probe` da T11 com a máquina parada.*
- README e índice de specs atualizados. *Feito.*
- PR revisado e integrado ao `develop`. *Pendente: PR #27 aberto em 09/12/2026, à espera da revisão.*

## 14. Referências

- Issues [#9](https://github.com/Argos-Exam-Monitor-System/argos-client/issues/9) e [#11](https://github.com/Argos-Exam-Monitor-System/argos-client/issues/11).
- [SPEC-007](007-modos-processos-e-janelas.md), de onde vêm o laço de varredura e a regra de captura.
- `argos-infra/docs/project`: requisitos RF-27, RF-30, RF-31, RF-32, RF-34, RNF-08 e RN-19; contrato de eventos e integridade; plano de testes.
- `argos-backend`: `ClientEventTypes.java`, `Blacklist.java` e `V3__load_blacklist_catalog.sql`.
