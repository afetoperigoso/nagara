# Nagara

Interface de desktop para Umbriel. O projeto reúne a barra Waybar, o lançador, o menu lateral, as Configurações, os históricos, as notificações Mako e os widgets. A paleta do wallpaper alimenta as superfícies do shell. Os aplicativos têm preferências e dados próprios na conta do usuário.

## Nagara 0.3 em Rust

O binário Rust implementa o painel lateral, as Configurações, o lançador, os históricos, as Janelinhas, o tema, a galeria, a instalação e a supervisão da sessão. Os dois módulos da Waybar também foram portados para Rust. O projeto reutiliza as folhas de estilo GTK e lê as preferências já existentes. Umbriel, Waybar e Mako continuam fornecendo seus serviços no desktop.

Compile com `make`. Para experimentar uma tela usando o perfil instalado, execute `./nagara launcher`, `./nagara panel`, `./nagara settings` ou `./nagara widgets` no checkout Rust. As duas versões compartilham identificadores de sessão. Feche a tela da versão anterior antes de abrir a correspondente.

Em um desktop Nagara existente, `./nagara adopt` direciona o comando do usuário para a compilação Rust. Quando encontra o perfil antigo, atualiza os atalhos reconhecidos de wallpaper do Umbriel e o comando de restauração do serviço de wallpaper. O novo supervisor carrega os módulos Rust da Waybar na próxima sessão gráfica. O comando `adopt` do checkout 0.1 reativa a versão Python pelos mesmos atalhos.

A Waybar adapta o contraste ao wallpaper. Fundos claros usam texto escuro e fundos escuros usam texto claro. Para recarregar apenas as cores da barra com o wallpaper atual, use `nagara theme bar`.

### Comparação

```sh
dbus-run-session -- python tests/compare_versions.py /caminho/nagara-python/nagara
```

Medianas de cinco execuções no Umbriel headless deste computador, após uma rodada de aquecimento. A abertura vai até o compositor anunciar a superfície. A memória é o PSS do processo, medida 400 ms depois. O teste insere 100 itens na área de transferência.

| Tela | Abertura Python | Abertura Rust | PSS Python | PSS Rust |
| --- | ---: | ---: | ---: | ---: |
| Lançador | 203,1 ms | 54,1 ms | 35,0 MiB | 18,5 MiB |
| Notificações | 218,5 ms | 83,3 ms | 31,4 MiB | 17,0 MiB |
| Área de transferência | 231,1 ms | 96,5 ms | 32,3 MiB | 16,9 MiB |
| Painel lateral | 312,7 ms | 143,4 ms | 42,3 MiB | 20,5 MiB |
| Configurações | 360,7 ms | 232,1 ms | 47,2 MiB | 22,6 MiB |
| Janelinha | 232,0 ms | 70,5 ms | 38,0 MiB | 14,9 MiB |

## Instalação no Arch

O compositor precisa fornecer o IPC do Umbriel e a Waybar precisa ter suporte aos módulos `umbriel/workspaces` e CFFI. O workspace compila o binário e os módulos CFFI em Rust. O pacote local pode ser produzido na raiz do checkout:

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

`nagara` centraliza os comandos `panel`, `launcher`, `settings`, `notifications`, `clipboard`, `widgets` e `theme`. O código nativo fica em `rust/`. O tema e os recursos de configuração ficam em `payload/`. `PKGBUILD` gera um pacote no checkout local. Para publicar no GitHub ou no AUR, escolha a licença e prepare um tarball versionado e sua soma de verificação.

Para ativar voluntariamente o lembrete de água do perfil instalado, execute `systemctl --user enable --now nagara-agua.timer`.
