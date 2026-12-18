# Nagara

Interface de desktop para Umbriel. O projeto reúne a barra Waybar, o lançador, o menu lateral, as Configurações, os históricos, as notificações Mako e os widgets. A paleta do wallpaper alimenta as superfícies do shell. Os aplicativos têm preferências e dados próprios na conta do usuário.

## Nagara 0.2 em Rust

Esta versão usa Rust para o comando principal, a instalação do perfil, a supervisão da sessão, o lançador, o histórico de notificações e a área de transferência. Essas telas continuam usando GTK 3 e as folhas de estilo do Nagara. O painel lateral, as Configurações, os widgets e o gerador de paletas continuam com o código Python da versão 0.1. Waybar e Mako oferecem os mesmos serviços nas duas versões.

Compile com `make`. Para abrir só uma das novas telas usando o perfil já instalado, execute `./nagara launcher`, `./nagara notifications` ou `./nagara clipboard` no checkout Rust. Os componentes compartilham os identificadores da sessão. Abra uma versão de cada tela por vez.

Para comparar as duas versões com o mesmo perfil temporário, execute:

```sh
dbus-run-session -- python tests/compare_versions.py /caminho/nagara-python/nagara
```

A tabela registra as medianas de cinco aberturas medidas neste computador, após uma rodada de aquecimento, no Umbriel headless. O tempo vai até o compositor anunciar a superfície e a memória é o PSS do processo da tela após a animação. O teste usa um histórico de área de transferência com 100 itens.

| Tela | Python | Rust | PSS Python | PSS Rust |
| --- | ---: | ---: | ---: | ---: |
| Lançador | 207,7 ms | 63,4 ms | 35,4 MiB | 17,2 MiB |
| Notificações | 222,3 ms | 91,7 ms | 31,8 MiB | 15,4 MiB |
| Área de transferência | 248,7 ms | 105,4 ms | 32,7 MiB | 15,4 MiB |

## Instalação no Arch

O compositor precisa fornecer o IPC do Umbriel e a Waybar precisa ter suporte aos módulos `umbriel/workspaces` e CFFI. Os módulos C são compilados na instalação ou na geração do pacote. O pacote local pode ser produzido na raiz do checkout:

```sh
makepkg -si
nagara install
nagara doctor
```

Para instalar a partir do código-fonte, com as dependências do `PKGBUILD` já disponíveis:

```sh
make
./nagara install
~/.local/bin/nagara doctor
```

Para carregar os componentes numa sessão existente do Umbriel, use `nagara session` no autostart. Para iniciar diretamente o Umbriel com o perfil, use `nagara start`. O perfil inicial trabalha com o monitor que o Umbriel detectar.

| Atalho | Componente |
| --- | --- |
| Super+Espaço | Lançador e busca |
| Super+N | Menu lateral, cronômetro e temporizador |
| Super+Shift+N | Configurações |
| Super+V | Histórico da área de transferência |
| Super+W | Galeria de wallpapers |

Coloque suas imagens em `~/Pictures/Wallpapers` ou defina `NAGARA_WALLPAPERS`. As fontes OpenMono e uma fonte Nerd com suporte aos ícones da Waybar são opcionais e usam fallback quando ausentes. Shotori é uma integração opcional do painel de captura. A sessão existente pode continuar usando seu próprio compositor, serviços e autostart com `./nagara adopt`, que instala componentes compartilhados sem importar as regras de outro computador.

## Atualizações e testes

Rode `make test` para compilar o binário e os módulos e verificar instalação limpa, reexecução, conflitos e geração de tema em uma conta temporária. Para testar também a troca entre superfícies, rode `dbus-run-session -- python tests/smoke_session.py` com as dependências da sessão disponíveis. A atualização segue o mesmo comando de instalação. Em um desktop já adotado, execute `nagara adopt` após atualizar o checkout. Os arquivos alterados localmente são detectados antes de substituir o perfil. As versões do projeto ficam no Git. O instalador registra os hashes dos arquivos gerenciados e desfaz alterações se a escrita falhar durante uma atualização. As preferências do lançador, histórico de notificações, widgets pessoais e lembretes ativos ficam na conta do usuário.

`nagara` centraliza os comandos `panel`, `launcher`, `settings`, `notifications`, `clipboard`, `widgets` e `theme`. O código nativo fica em `rust/`. Os temas e os componentes compatíveis ficam em `payload/`. `PKGBUILD` gera um pacote no checkout local. Para publicar no GitHub ou no AUR, escolha a licença e prepare um tarball versionado e sua soma de verificação.

Para ativar voluntariamente o lembrete de água do perfil instalado, execute `systemctl --user enable --now nagara-agua.timer`.
