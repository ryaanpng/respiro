<p align="right"><b>English</b> · <a href="README.pt-BR.md">Português</a></p>

![Respiro: RAM, CPU, GPU, disk, network and battery in the Mac menu bar](docs/en-capa.webp)

<p align="center">
  <a href="https://github.com/ryaanpng/respiro/releases/latest"><img alt="Latest version" src="https://img.shields.io/github/v/release/ryaanpng/respiro?label=version&color=2F6E4B"></a>
  <img alt="macOS 26 or later" src="https://img.shields.io/badge/macOS-26%2B-2F6E4B">
  <img alt="Apple Silicon" src="https://img.shields.io/badge/Apple%20Silicon-arm64-2F6E4B">
  <img alt="Written in Rust" src="https://img.shields.io/badge/Rust-AppKit-2F6E4B">
  <a href="LICENSE"><img alt="MIT License" src="https://img.shields.io/badge/license-MIT-2F6E4B"></a>
</p>

**Respiro** (Portuguese for *a breather*) is a small Mac monitor that lives in the menu bar. It shows what is using your Mac and, when you ask, frees memory and disk space. You always see the list before anything you might miss is closed or removed.

- **Light:** about 1 MB on disk. It opens at around 15 MB of RAM and settles at around 30 MB once you have used the panel and menus. Native AppKit, no embedded browser.
- **Private:** no account, no telemetry. The only connection it makes is asking GitHub for a new version, and you can turn that off.
- **Careful:** it only sends requests that apps can refuse. It never force quits and never asks for your password.

## Install

**In Terminal** (quickest, opens right away):

```sh
curl -L https://github.com/ryaanpng/respiro/releases/latest/download/Respiro.zip -o /tmp/Respiro.zip
ditto -x -k /tmp/Respiro.zip /Applications && open /Applications/Respiro.app
```

**By hand:** download `Respiro.zip` from the [latest release](https://github.com/ryaanpng/respiro/releases/latest), unzip it and drag Respiro to Applications. The app is not notarized by Apple (that needs a paid developer account), so macOS blocks the first launch. Open **System Settings › Privacy & Security**, scroll down and click **Open Anyway**.

Needs macOS 26 or later and Apple Silicon. Tested on macOS 27 with an M1; other models may lack a sensor or two.

## Six gauges, one click

<p align="center"><img alt="Switching between the six tabs" src="docs/abas.gif" width="400"></p>

Click a gauge (or press <kbd>⌘1</kbd> to <kbd>⌘6</kbd>) to see its details and which apps are using the most. Click an app in the list to bring it to front, show it in Finder or quit it.

![RAM, CPU, GPU, disk, network and battery tabs](docs/en-abas.webp)

| Tab | What it shows | What you can do |
| --- | --- | --- |
| **RAM** | Pressure, swap, what fills the memory | Free up RAM |
| **CPU** | Apps and system, each core, temperature, fan | Open Activity Monitor |
| **GPU** | Load, memory, which apps use it | Open Activity Monitor |
| **Disk** | Free space, read and write, largest caches | Free up disk, find large folders |
| **Network** | Download, upload, use per app | Copy the local address |
| **Battery** | Time left, watts, health, cycles, who drained it | Keep the Mac awake |

## Your menu bar, your choice

Gear › **Show in the menu bar…** Pick as many gauges as you like; each one has its own icon. Pick none and only the Respiro symbol stays. When something needs attention, only that gauge changes color.

![Menu bar combinations](docs/en-barra.webp)

## Free up RAM

<p align="center"><img alt="Free up RAM: list and confirmation" src="docs/en-ram.webp" width="620"></p>

One click closes only what nobody is using: preview servers left open for hours without a terminal, and idle apps with no window. Everything else is a list for you to choose from, with a confirmation that explains what happens. Browsers close and reopen with the same tabs.

It never touches system processes, the app in front, chat, music, mail and calendar apps, or anything keeping the Mac awake (playing, recording, rendering).

## Free up disk

<p align="center"><img alt="Free up disk and large folders" src="docs/en-disco.webp" width="620"></p>

- **Caches:** npm, pip, uv, Homebrew, Rust, node-gyp and browser pages. Programs download them again when needed.
- **Large folders:** `node_modules`, `target`, `.venv` and others that a command rebuilds, plus large videos and old downloads. They go to the **Trash**, so you can change your mind.
- Whatever is in use shows up grayed out and cannot be selected. Respiro checks again right before removing.

## Servers

<p align="center"><img alt="Local servers with project, port, uptime and memory" src="docs/en-servidores.webp" width="620"></p>

Forgot what is on port 3000? See every local server with its project, port, uptime and memory. Open it in the browser, copy the address or quit it.

## Render mode

<p align="center"><img alt="Render mode: choosing apps and waiting for the render" src="docs/en-render.webp" width="620"></p>

Closes the apps you choose, keeps the Mac awake and waits. When the render ends (ffmpeg, Blender, Final Cut Pro and others), it reopens everything and tells you.

## The last 24 hours

<p align="center"><img alt="24-hour history of RAM and CPU" src="docs/en-historico.webp" width="620"></p>

Click the chart to switch between 5 minutes and 24 hours. Move the pointer over it to see the time and the app that weighed the most. The history has only numbers and app names, and stays on your Mac.

## Notifications

Only when there is something to do, once each: memory at the limit, less than 10 GB free, battery at 15%, an app stuck using a full core for 10 minutes, the end of a render, and a new version. You can turn them off in the gear menu.

## Languages

![The panel in six languages](docs/idiomas.webp)

English, Português, Español, Français, Deutsch and Italiano. Respiro follows your Mac's language. To use another one just for it, go to **System Settings › General › Language & Region › Applications**.

Want to add or fix a language? Every text is in one table, [`src/textos.tsv`](src/textos.tsv), with one column per language. Pull requests are welcome.

## Updates

Respiro looks for a new version when it opens and once a day, and offers to install it. You can also use gear › **Check for updates…** It downloads the package from this repository, checks that it has the same signature as the app you are running, replaces it and reopens. If anything fails, your current version stays.

Versions are dates: `v2026.12.27` came out on December 27, 2026. See the [changelog](CHANGELOG.md).

## Uninstall

Turn off **Open at login** in the gear menu, quit Respiro and remove:

```sh
rm -rf /Applications/Respiro.app ~/Library/Application\ Support/Respiro
defaults delete io.github.ryaanpng.respiro
```

## Questions

<details>
<summary><b>Why does the RAM list add up to more than my RAM?</b></summary>
Each app's number includes what macOS moved to swap or compressed, just like Activity Monitor.
</details>

<details>
<summary><b>RAM is at 85% and Respiro says "All good". Is that right?</b></summary>
Yes. macOS uses free memory as cache, so a high number is normal. Respiro follows the memory pressure reported by macOS, which is what tells when the Mac is really short of memory.
</details>

<details>
<summary><b>Why is an app's CPU lower than in Activity Monitor?</b></summary>
Respiro shows the share of the whole Mac, from 0 to 100%. Activity Monitor counts each core as 100%.
</details>

<details>
<summary><b>Why does the freed disk space look smaller than the folder?</b></summary>
Respiro counts only what really comes back. On APFS, files can share the same space, and removing one copy does not free it.
</details>

## Build it yourself

You need [Rust](https://rustup.rs) and Apple's Command Line Tools (`xcode-select --install`). No Xcode.

```sh
git clone https://github.com/ryaanpng/respiro && cd respiro
./assinatura.sh          # once: creates a local signing certificate, so macOS remembers permissions
./montar.sh              # builds build/Respiro.app
./montar.sh --instalar   # and installs it in Applications
cargo test
```

A copy you build is signed with your own certificate, so it won't install the updates published here. Update it with `git pull` and `./montar.sh --instalar`.

<details>
<summary><b>How the code is organized</b></summary>

The code and its comments are in Portuguese.

| File | What it does |
| --- | --- |
| `src/app.rs` | Menu bar item, opening and closing, how often it reads |
| `src/painel.rs` | Draws the panel and the menu bar image |
| `src/janela.rs` | The panel window |
| `src/leituras.rs` | Kernel and IOKit counters, grouped by app |
| `src/sensores.rs` | Network, disk, battery, temperature, fan |
| `src/alivio.rs` | What can be closed, how, and how much it freed |
| `src/limpeza.rs` | Which caches can go, who is using them |
| `src/pastas.rs` | Large folders and the Trash |
| `src/servidores.rs` | Local servers and their projects |
| `src/render.rs` | Render mode |
| `src/diario.rs` | 24-hour history |
| `src/avisos.rs` | Notifications |
| `src/atualizacao.rs` | Looks for, checks and installs new versions |
| `src/idioma.rs`, `src/textos.tsv` | Translations |
| `src/fotos.rs`, `docs/imagens.sh` | The pictures on this page, made with an invented Mac |

Three choices keep memory low (about 30 MB in daily use, 34 MB at peak, measured with `footprint` on an 8 GB M1): no `NSPopover` (it alone takes the peak past 80 MB), no `drawRect` (macOS keeps three HDR copies of the panel) and symbols drawn ahead of time in `src/simbolos.bin`.

Commands that change nothing, to see what Respiro sees:

```sh
Respiro=/Applications/Respiro.app/Contents/MacOS/Respiro
$Respiro --leituras         # all readings
$Respiro --simular          # what Free up RAM would close
$Respiro --simular-disco    # which caches it would remove
$Respiro --simular-pastas   # large folders
$Respiro --servidores       # local servers
```

</details>

## License

[MIT](LICENSE)
