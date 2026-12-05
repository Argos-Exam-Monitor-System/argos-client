# argos-client

Cliente ARGOS: o programa que roda na máquina do aluno durante a prova, no Windows 10 e 11. Ele
faz o login pelo Keycloak (SUAP), entra na sessão com o código, observa os programas, janelas e
sinais da blacklist, classifica cada achado como **registro** ou **alerta** e envia os eventos à
API e os prints ao Serviço de Evidências.

A fonte de verdade do projeto (escopo, requisitos, registro de decisões, contratos comuns,
arquitetura, modelo de dados e testes) está em [argos-infra/docs/project](https://github.com/Argos-Exam-Monitor-System/argos-infra/tree/develop/docs/project) e vale
sobre qualquer documento deste repositório, issue ou cópia no Drive (`0312-Q15`). Antes de
implementar, leia o [registro de decisões](https://github.com/Argos-Exam-Monitor-System/argos-infra/tree/develop/docs/project/decisoes.md), os
[contratos comuns](https://github.com/Argos-Exam-Monitor-System/argos-infra/tree/develop/docs/project/contratos/README.md) e o
[glossário](https://github.com/Argos-Exam-Monitor-System/argos-infra/tree/develop/docs/project/glossario.md).

> Estado atual: bandeja, login, aviso e código da sessão (T10). O envio do pedido de ingresso
> (T24), o serviço e o named pipe (T32), a coleta e os prints entram nas próximas tarefas.

## Como o cliente é instalado e em que contas ele roda

Arquitetura decidida em `PT-PD-06` e `0312-MSI`:

- O **administrador** instala um **MSI por máquina** (WiX `perMachine`). O programa fica em
  `Program Files` e os dados em `C:\ProgramData\Argos`, com permissão só para a conta do serviço
  e os administradores.
- O **serviço ARGOS** roda na conta virtual `NT SERVICE\ArgosAgent`, **sem privilégios de
  administrador** e separada da conta do aluno. Ele guarda a chave HMAC só em memória, mantém a
  fila local e faz o envio à API. O serviço inicia com o Windows.
- O **agente de tela** (print, janelas e navegador) e a **bandeja** (login, aviso e código) rodam
  na **conta do aluno**, com DACL no processo; o encerramento deles gera alerta pelo serviço. A
  bandeja entrega o token ao serviço por um named pipe local.
- O **aluno usa o cliente sem ser administrador**: a bandeja abre no login dele, e a instalação
  já foi feita pelo administrador.

Quantos executáveis o MSI instala, e se um mesmo binário atende serviço, agente e bandeja por
modos de execução, é decisão da T10 e da T32.

## Estrutura

Um workspace Cargo com seis crates em `crates/`:

| Crate | Tipo | O que faz |
|---|---|---|
| `argos-common` | biblioteca | Tipos do contrato com a API, HMAC encadeado e SHA-256 dos prints |
| `argos-rules` | biblioteca | Classificador: achado vira registro ou alerta. **Não usa nada do Windows** |
| `argos-collectors` | biblioteca | Modos de coleta (Processos, Janelas, Navegador...), cada um atrás de uma trait |
| `argos-client` | executável | O programa do aluno: junta tudo, faz login, mostra o ícone e envia |
| `argos-provoker` | executável | Ferramenta de teste: simula as colas numa máquina de teste |
| `argos-mock` | executável | Servidor de mentira que finge ser a API, para testar sem o backend |

```
argos-common ◄── argos-rules ◄── argos-client ──► argos-collectors
```

As bibliotecas vão embutidas no executável do cliente. O `argos-provoker` e o `argos-mock` são só
para testes e não entram no MSI.

**Isolamento do Windows (RNF-12):** o código de coleta que chama o Windows fica no
`argos-collectors`. No `argos-client`, só o ícone da bandeja (`tray/win.rs`) e o controle de uma
instância por vez (`single_instance.rs`) chamam o Windows, em módulos à parte. As regras de
sessão, páginas e login ficam fora deles e são testadas sem o Windows. Todo esse código é marcado
com `#[cfg(windows)]`, e as dependências do Windows ficam em `[target.'cfg(windows)'.dependencies]`.
Assim o `argos-rules` compila e é testado em qualquer sistema. Para conferir: `cargo tree -p
argos-rules` não pode mostrar nada do Windows.

## Pré-requisitos

- **Rust 1.95 ou mais novo**, instalado pelo [rustup](https://rustup.rs). Confira com
  `cargo --version`.
- **Windows**: o rustup instala por padrão a toolchain `x86_64-pc-windows-msvc`, que precisa do
  *Build Tools for Visual Studio* (carga "Desenvolvimento para desktop com C++"). Sem ele, dá para
  usar a toolchain `x86_64-pc-windows-gnullvm` com o [llvm-mingw](https://github.com/mstorsjo/llvm-mingw)
  no `PATH`.

## Compilar, rodar e testar

```powershell
cargo build --workspace              # compila tudo (saída em target/debug)
cargo test --workspace               # roda todos os testes
cargo test -p argos-rules            # testa só um crate (este roda também no Linux)

cargo run -p argos-client            # roda o cliente
cargo run -p argos-mock              # sobe a API de mentira em http://127.0.0.1:8090
cargo run -p argos-provoker -- <cenário>   # roda um cenário de teste (sem argumento, lista os cenários)

cargo build -p argos-client --release      # versão otimizada, a que entra no MSI
```

O `-p` escolhe o crate; o `--` separa os argumentos do Cargo dos argumentos do programa.

## Rodar o cliente com o Keycloak local

O login usa o Keycloak do [argos-infra](https://github.com/Argos-Exam-Monitor-System/argos-infra)
(realm `argos-dev`, cliente público `argos-client` com PKCE). Suba o ambiente de lá com
`docker compose up -d --build` e depois rode o cliente:

```powershell
cargo run -p argos-client
```

- O cliente não abre o navegador sozinho: aparece o **ícone do olho na área de notificação**,
  perto do relógio. Clique nele (ou em "Entrar em uma sessão") para abrir o login.
- Entre com um usuário de teste do realm (`participante-1`, `-2` ou `-3`; a senha é a do README
  do argos-infra), aceite o aviso e digite um código de 6 letras ou números, por exemplo
  `K7M2QX`. Por enquanto o código só tem o formato conferido; o pedido de ingresso ainda não é
  enviado à API (T24), então a página fica em "Aguarde o professor".
- Só um cliente roda por vez em cada usuário do Windows: um segundo `cargo run` avisa e encerra.
  Para trocar de versão, feche o anterior pelo Gerenciador de Tarefas (`argos-client.exe`).
- Outro endereço do Keycloak: defina `ARGOS_KEYCLOAK_ISSUER` (padrão
  `http://localhost:8081/realms/argos-dev`). Fora de `localhost`, o endereço tem de ser `https`.

As páginas são servidas pelo próprio cliente em `http://127.0.0.1:{porta}`, numa porta livre, e
só abrem pelo ícone: cada clique cria um link de uso único que dá ao navegador o cookie das
páginas. Uma URL copiada da barra de endereço abre a página "Abra pelo ícone do ARGOS".

O login fica guardado só na memória do cliente; fechar o cliente pede um novo login. O navegador
pode entrar sem pedir a senha se a sessão do Keycloak ainda estiver aberta nele.

## Antes de abrir um PR

```powershell
cargo fmt --all                                        # formata o código
cargo clippy --workspace --all-targets -- -D warnings  # análise estática; aviso vira erro
cargo test --workspace                                 # testes
```

O CI ([`.github/workflows/ci.yml`](.github/workflows/ci.yml)) roda esses mesmos três comandos no
`windows-latest` em todo PR para `develop` ou `main`, e mede a cobertura dos testes. Se algum
falhar, o PR não pode ser integrado. O relatório de cobertura fica no artefato `cobertura` da
execução (aba *Actions*); o resumo aparece na própria página da execução.

Para ver a cobertura na sua máquina (instale uma vez com `cargo install cargo-llvm-cov` e
`rustup component add llvm-tools`):

```powershell
cargo llvm-cov --workspace --open    # roda os testes e abre o relatório HTML no navegador
```

Regras que o projeto segue:

- `unwrap()` e `expect()` só nos testes: o cliente não pode cair no meio da prova. Use `?` e
  trate o erro.
- Dependências novas entram primeiro no catálogo do `Cargo.toml` da raiz
  (`[workspace.dependencies]`) e o crate pede com `nome.workspace = true`. As que estão comentadas
  no catálogo já foram combinadas no planejamento; descomente quando a tarefa precisar.
- Commit do `Cargo.lock` junto com qualquer mudança de dependência.

## Branches

Git Flow: o trabalho sai de `develop` em `feature/<tarefa>` e volta por PR revisado por outra
pessoa. O `main` só recebe PR vindo do `develop`. Push direto em `main` e `develop` é bloqueado.
