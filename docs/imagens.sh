#!/bin/zsh
# Refaz as ilustrações do README: fotografa o painel com um Mac inventado, em cada idioma, e monta
# as imagens em docs/. Precisa de cwebp e ffmpeg (brew install webp ffmpeg).
set -e
cd "${0:A:h}/.."
[[ -d ~/.rustup/toolchains/stable-aarch64-apple-darwin/bin ]] && export PATH="$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH"
cargo build --features oficina
tmp=$(mktemp -d)
trap 'rm -rf $tmp' EXIT
# Dentro de um pacote com idiomas, o macOS também traduz os nomes dos apps dele.
app=$tmp/Respiro.app/Contents
mkdir -p $app/{MacOS,Resources}
cp ${CARGO_TARGET_DIR:-target}/debug/respiro $app/MacOS/Respiro
cp Info.plist $app/
cp -R idiomas/*.lproj $app/Resources/
for i in en:en-US:en_US pt:pt-BR:pt_BR es:es-MX:es_MX fr:fr-FR:fr_FR de:de-DE:de_DE it:it-IT:it_IT; do
  IFS=: read pasta idioma regiao <<< $i
  mkdir -p $tmp/$pasta
  $app/MacOS/Respiro --foto $tmp/$pasta -AppleLanguages "($idioma)" -AppleLocale $regiao &
done
wait
mkdir $tmp/saida
swift docs/imagens.swift $tmp $tmp/saida
for i in $tmp/saida/{en,pt,idiomas}*.png; do cwebp -quiet -q 88 -m 6 -sharp_yuv $i -o docs/${i:t:r}.webp & done
wait
# 1,6 s em cada aba e 0,05 s em cada quadro da passagem.
for n in {0..29}; do printf "file '%s'\nduration %s\n" "$tmp/saida/quadro-$(printf %02d $n).png" $(( n % 5 ? 0.05 : 1.6 )); done > $tmp/lista
ffmpeg -v error -y -f concat -safe 0 -i $tmp/lista -vf "scale=400:-1:flags=lanczos,split[a][b];[a]palettegen=max_colors=96[p];[b][p]paletteuse=dither=none" -fps_mode vfr docs/abas.gif
ls -la docs
