#!/bin/zsh
# Compila e monta build/Respiro.app. Com a assinatura fixa de ./assinatura.sh, o macOS guarda as
# permissões de uma versão para a outra e o app consegue se atualizar sozinho.
# Com --instalar, troca a cópia de Aplicativos pela nova e abre.
set -e
cd "${0:A:h}"
[[ -d ~/.rustup/toolchains/stable-aarch64-apple-darwin/bin ]] && export PATH="$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH"
# Sem isto, o caminho da pasta de quem compila iria dentro do executável.
# O separador é o caractere 0x1f, porque a pasta pode ter espaço no nome.
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$PWD=respiro"$'\x1f'"--remap-path-prefix=$HOME=home"
cargo build --release --target-dir target
versao=$(awk -F'"' '/^version/{print $2; exit}' Cargo.toml)

app=build/Respiro.app
rm -rf $app
mkdir -p $app/Contents/{MacOS,Resources}
cp target/release/respiro $app/Contents/MacOS/Respiro
cp icone/Respiro.icns icone/Credits.rtf $app/Contents/Resources/
cp -R idiomas/*.lproj $app/Contents/Resources/
cp Info.plist $app/Contents/Info.plist
plutil -replace CFBundleShortVersionString -string "$versao" $app/Contents/Info.plist
# O número interno só aceita pontos: 2026.12.27-2 vira 2026.12.27.2.
plutil -replace CFBundleVersion -string "${versao/-/.}" $app/Contents/Info.plist

cofre=~/Library/Keychains/respiro.keychain-db
if [[ -e $cofre ]] && senha=$(security find-generic-password -s "Respiro assinatura" -w 2>/dev/null); then
  security unlock-keychain -p "$senha" $cofre
  quem=$(security find-identity $cofre | awk '/Respiro/{print $2; exit}')
  codesign --force --sign "$quem" --keychain $cofre $app
else
  echo "Sem a assinatura fixa (./assinatura.sh): o macOS vai pedir as permissões de novo a cada versão."
  codesign --force --sign - $app
fi
echo "Pronto: $PWD/$app, versão $versao"
[[ $1 == --instalar ]] || exit 0

destino=/Applications/Respiro.app
if [[ -e $destino && $(defaults read $destino/Contents/Info CFBundleIdentifier 2>/dev/null) != io.github.ryaanpng.respiro ]]; then
  echo "Já existe outro app em $destino; não mexi nele."
  exit 1
fi
pkill -f "Respiro.app/Contents/MacOS/Respiro" || true
rm -rf $destino
ditto $app $destino
open $destino
echo "Instalado: $destino"
