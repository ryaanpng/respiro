<p align="right"><a href="README.md">English</a> · <b>Português</b></p>

![Respiro: RAM, CPU, GPU, disco, rede e bateria na barra de menus do Mac](docs/pt-capa.webp)

<p align="center">
  <a href="https://github.com/ryaanpng/respiro/releases/latest"><img alt="Versão mais nova" src="https://img.shields.io/github/v/release/ryaanpng/respiro?label=vers%C3%A3o&color=2F6E4B"></a>
  <img alt="macOS 26 ou mais novo" src="https://img.shields.io/badge/macOS-26%2B-2F6E4B">
  <img alt="Apple Silicon" src="https://img.shields.io/badge/Apple%20Silicon-arm64-2F6E4B">
  <img alt="Feito em Rust" src="https://img.shields.io/badge/Rust-AppKit-2F6E4B">
  <a href="LICENSE"><img alt="Licença MIT" src="https://img.shields.io/badge/licen%C3%A7a-MIT-2F6E4B"></a>
</p>

**Respiro** é um monitor pequeno que mora na barra de menus do Mac. Ele mostra o que está usando a máquina e, quando você manda, libera memória e disco. Antes de fechar ou apagar algo que possa fazer falta, você sempre vê a lista.

- **Leve:** cerca de 1 MB em disco e uns 15 MB de RAM. AppKit nativo, sem navegador embutido.
- **Privado:** sem conta e sem telemetria. A única conexão que ele faz é perguntar ao GitHub se há versão nova, e dá para desligar.
- **Cuidadoso:** só manda pedidos que os apps podem recusar. Nunca força o encerramento e nunca pede a sua senha.

## Instalar

**Pelo Terminal** (mais rápido, abre na hora):

```sh
curl -L https://github.com/ryaanpng/respiro/releases/latest/download/Respiro.zip -o /tmp/Respiro.zip
ditto -x -k /tmp/Respiro.zip /Applications && open /Applications/Respiro.app
```

**Na mão:** baixe o `Respiro.zip` da [versão mais nova](https://github.com/ryaanpng/respiro/releases/latest), abra e arraste o Respiro para Aplicativos. O app não é autenticado pela Apple (isso exige uma conta paga de desenvolvedor), então o macOS bloqueia a primeira abertura. Vá em **Ajustes do Sistema › Privacidade e Segurança**, role até o fim e clique em **Abrir Mesmo Assim**.

Precisa do macOS 26 ou mais novo e de Apple Silicon. Testado no macOS 27 com um M1; em outros modelos pode faltar um sensor ou outro.

## Seis medidores, um clique

<p align="center"><img alt="Passando pelas seis abas" src="docs/abas.gif" width="400"></p>

Clique em um medidor (ou use <kbd>⌘1</kbd> a <kbd>⌘6</kbd>) para ver os detalhes e quais apps mais usam. Clique em um app da lista para trazê-lo para a frente, mostrar no Finder ou encerrar.

![Abas de RAM, CPU, GPU, disco, rede e bateria](docs/pt-abas.webp)

| Aba | O que mostra | O que dá para fazer |
| --- | --- | --- |
| **RAM** | Pressão, swap, o que ocupa a memória | Aliviar a RAM |
| **CPU** | Apps e sistema, cada núcleo, temperatura, ventoinha | Abrir o Monitor de Atividade |
| **GPU** | Uso, memória, quais apps usam | Abrir o Monitor de Atividade |
| **Disco** | Espaço livre, leitura e gravação, maiores caches | Liberar disco, achar pastas grandes |
| **Rede** | Recebendo, enviando, uso por app | Copiar o endereço local |
| **Bateria** | Tempo restante, watts, saúde, ciclos, quem gastou | Manter o Mac acordado |

## A barra do seu jeito

Engrenagem › **Mostrar na barra…** Marque quantos medidores quiser; cada um tem o seu ícone. Sem nenhum marcado, fica só o símbolo do Respiro. Quando algo pede atenção, só aquele medidor muda de cor.

![Combinações na barra de menus](docs/pt-barra.webp)

## Aliviar RAM

<p align="center"><img alt="Aliviar RAM: lista e confirmação" src="docs/pt-ram.webp" width="620"></p>

Um clique fecha só o que ninguém está usando: servidor de prévia esquecido há horas sem terminal, e app parado sem nenhuma janela. O resto é uma lista para você escolher, com uma confirmação que explica o que acontece. Navegadores fecham e voltam com as mesmas abas.

Ele nunca mexe em processo do sistema, no app da frente, em apps de conversa, música, correio e agenda, nem em quem está segurando o Mac acordado (tocando, gravando, renderizando).

## Liberar disco

<p align="center"><img alt="Liberar disco e pastas grandes" src="docs/pt-disco.webp" width="620"></p>

- **Caches:** npm, pip, uv, Homebrew, Rust, node-gyp e páginas dos navegadores. Os programas baixam de novo quando precisam.
- **Pastas grandes:** `node_modules`, `target`, `.venv` e outras que um comando refaz, além de vídeos grandes e downloads antigos. Vão para a **Lixeira**, então dá para voltar atrás.
- O que está em uso aparece apagado e não pode ser marcado. O Respiro confere de novo antes de tirar.

## Servidores

<p align="center"><img alt="Servidores locais com projeto, porta, tempo ligado e memória" src="docs/pt-servidores.webp" width="620"></p>

Esqueceu o que está na porta 3000? Veja cada servidor local com projeto, porta, tempo ligado e memória. Abra no navegador, copie o endereço ou encerre.

## Modo render

<p align="center"><img alt="Modo render: escolhendo os apps e esperando o render" src="docs/pt-render.webp" width="620"></p>

Fecha os apps que você escolher, segura o Mac acordado e espera. Quando o render termina (ffmpeg, Blender, Final Cut Pro e outros), reabre tudo e avisa.

## As últimas 24 horas

<p align="center"><img alt="Histórico de 24 horas de RAM e CPU" src="docs/pt-historico.webp" width="620"></p>

Clique no gráfico para trocar entre 5 minutos e 24 horas. Com o mouse em cima, ele mostra a hora e o app que mais pesava. O histórico tem só números e nomes de apps, e não sai do seu Mac.

## Avisos

Só quando há algo a fazer, uma vez cada: memória no limite, menos de 10 GB livres, bateria em 15%, app preso usando um núcleo inteiro por 10 minutos, fim do render e versão nova. Dá para desligar na engrenagem.

## Idiomas

![O painel em seis idiomas](docs/idiomas.webp)

English, Português, Español, Français, Deutsch e Italiano. O Respiro segue o idioma do Mac. Para usar outro só nele, vá em **Ajustes do Sistema › Geral › Idioma e Região › Aplicativos**.

Quer incluir ou corrigir um idioma? Todos os textos estão numa tabela só, [`src/textos.tsv`](src/textos.tsv), com uma coluna por idioma. Pull requests são bem-vindos.

## Atualizações

O Respiro procura versão nova ao abrir e uma vez por dia, e oferece a instalação. Também dá para usar engrenagem › **Procurar atualizações…** Ele baixa o pacote deste repositório, confere se a assinatura é a mesma do app que está rodando, troca e reabre. Se algo falhar, a versão atual continua no lugar.

As versões são datas: a `v2026.12.27` saiu em 27 de dezembro de 2026. Veja o [histórico de mudanças](CHANGELOG.md) (em inglês).

## Desinstalar

Desligue **Abrir com o Mac** na engrenagem, saia do Respiro e apague:

```sh
rm -rf /Applications/Respiro.app ~/Library/Application\ Support/Respiro
defaults delete io.github.ryaanpng.respiro
```

## Perguntas

<details>
<summary><b>Por que a lista de RAM soma mais do que a RAM do Mac?</b></summary>
O número de cada app inclui o que o macOS comprimiu ou mandou para o swap, como no Monitor de Atividade.
</details>

<details>
<summary><b>A RAM está em 85% e o Respiro diz "Tudo tranquilo". Está certo?</b></summary>
Está. O macOS usa a memória livre como cache, então número alto é normal. O Respiro segue a pressão de memória informada pelo macOS, que é o que mostra quando falta memória de verdade.
</details>

<details>
<summary><b>Por que a CPU de um app é menor do que no Monitor de Atividade?</b></summary>
O Respiro mostra a parte do Mac inteiro, de 0 a 100%. O Monitor de Atividade conta cada núcleo como 100%.
</details>

<details>
<summary><b>Por que o espaço liberado parece menor do que a pasta?</b></summary>
O Respiro conta só o que volta de verdade. No APFS, arquivos podem dividir o mesmo espaço, e apagar uma cópia não o libera.
</details>

## Compilar

Precisa do [Rust](https://rustup.rs) e das ferramentas de linha de comando da Apple (`xcode-select --install`). Não precisa do Xcode.

```sh
git clone https://github.com/ryaanpng/respiro && cd respiro
./assinatura.sh          # uma vez só: cria um certificado local, para o macOS lembrar as permissões
./montar.sh              # monta build/Respiro.app
./montar.sh --instalar   # e instala em Aplicativos
cargo test
```

A cópia que você compila leva o seu certificado, então não instala as atualizações publicadas aqui. Atualize com `git pull` e `./montar.sh --instalar`.

<details>
<summary><b>Como o código está organizado</b></summary>

| Arquivo | O que faz |
| --- | --- |
| `src/app.rs` | Item da barra, abrir e fechar, ritmo das leituras |
| `src/painel.rs` | Desenho do painel e da imagem da barra |
| `src/janela.rs` | A janela do painel |
| `src/leituras.rs` | Contadores do kernel e do IOKit, agrupados por app |
| `src/sensores.rs` | Rede, disco, bateria, temperatura, ventoinha |
| `src/alivio.rs` | O que pode ser fechado, como, e quanto liberou |
| `src/limpeza.rs` | Quais caches podem sair, quem está usando |
| `src/pastas.rs` | Pastas grandes e a Lixeira |
| `src/servidores.rs` | Servidores locais e seus projetos |
| `src/render.rs` | Modo render |
| `src/diario.rs` | Histórico de 24 horas |
| `src/avisos.rs` | Avisos |
| `src/atualizacao.rs` | Procura, confere e instala versões novas |
| `src/idioma.rs`, `src/textos.tsv` | Traduções |
| `src/fotos.rs`, `docs/imagens.sh` | As imagens desta página, feitas com um Mac inventado |

Três escolhas mantêm o app abaixo de 20 MB de RAM: nada de `NSPopover` (só ele leva o pico a mais de 80 MB), nada de `drawRect` (o macOS guarda três cópias HDR do painel) e símbolos já desenhados em `src/simbolos.bin`.

Comandos que não mudam nada, para ver o que o Respiro vê:

```sh
Respiro=/Applications/Respiro.app/Contents/MacOS/Respiro
$Respiro --leituras         # todas as leituras
$Respiro --simular          # o que o Aliviar RAM fecharia
$Respiro --simular-disco    # quais caches ele apagaria
$Respiro --simular-pastas   # pastas grandes
$Respiro --servidores       # servidores locais
```

</details>

## Licença

[MIT](LICENSE)
