#!/bin/zsh
# Publica uma versão nova no GitHub: ./publicar.sh
#
# Antes, escreva o que mudou no alto do CHANGELOG.md, sob o título "## Next". O resto é com ele:
# versão pela data de hoje, testes, montagem, assinatura, pacote, tag e release. Quem já usa o
# Respiro recebe a novidade em até um dia.
set -e
cd "${0:A:h}"
[[ -d ~/.rustup/toolchains/stable-aarch64-apple-darwin/bin ]] && export PATH="$HOME/.rustup/toolchains/stable-aarch64-apple-darwin/bin:$PATH"
parar() { echo "$1"; exit 1; }

[[ $(git branch --show-current) == main ]] || parar "Publique a partir da main."
gh auth status >/dev/null 2>&1 || parar "Entre no GitHub antes: gh auth login"
[[ -e ~/Library/Keychains/respiro.keychain-db ]] || parar "Sem a assinatura fixa, os Respiros instalados recusariam a atualização."
git fetch -q --tags

versao=$(date +%Y.%-m.%-d)
if git rev-parse -q --verify "refs/tags/v$versao" >/dev/null; then
  n=2
  while git rev-parse -q --verify "refs/tags/v$versao-$n" >/dev/null; do (( n++ )); done
  versao=$versao-$n
fi
if grep -q '^## Next' CHANGELOG.md; then
  sed -i '' "s/^## Next.*/## v$versao/" CHANGELOG.md
fi
novidades=$(awk -v v="## v$versao" '$0==v{lendo=1; next} /^## /{lendo=0} lendo' CHANGELOG.md)
[[ -n ${novidades//[[:space:]]/} ]] || parar "Falta contar o que mudou: crie a seção \"## Next\" no alto do CHANGELOG.md."

sed -i '' "s/^version = .*/version = \"$versao\"/" Cargo.toml
cargo test
./montar.sh
app=build/Respiro.app
codesign --verify --strict $app
codesign -d -r- $app 2>/dev/null | grep -q 'certificate leaf' || parar "O app não saiu com a assinatura fixa."
rm -f build/Respiro.zip
ditto -c -k --keepParent $app build/Respiro.zip

echo "\nRespiro v$versao, $(du -h build/Respiro.zip | cut -f1 | tr -d ' ')\n$novidades\n"
read "sim?Publicar para todo mundo? (s/N) "
[[ $sim == [sS]* ]] || parar "Nada foi publicado."

git add -A
git diff --cached --quiet || git commit -q -m "Respiro v$versao"
git tag "v$versao"
git push -q origin main "v$versao"
gh release create "v$versao" build/Respiro.zip --title "Respiro v$versao" --notes "$novidades"
