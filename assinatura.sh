#!/bin/zsh
# Cria, uma vez só, a assinatura local do Respiro. Com ela o macOS reconhece cada versão nova
# como o mesmo app e não pede as permissões de novo.
#
# Quem publica o Respiro usa esta mesma assinatura nos pacotes: é por ela que os apps instalados
# reconhecem uma atualização. Perder o chaveiro obriga todo mundo a baixar de novo na mão.
#
# Fica num chaveiro separado (~/Library/Keychains/respiro.keychain-db). A senha dele, sorteada
# aqui, é guardada no chaveiro de login. A Apple não a conhece: não substitui a autenticação.
# Para desfazer: security delete-keychain respiro.keychain-db
set -e
cofre=~/Library/Keychains/respiro.keychain-db
nome="Respiro (assinatura local)"
if [[ -e $cofre ]]; then
  echo "A assinatura já existe."
  exit 0
fi
tmp=$(mktemp -d)
trap 'rm -rf $tmp' EXIT
senha=$(/usr/bin/openssl rand -hex 24)
cat > $tmp/pedido.cnf <<FIM
[req]
distinguished_name = quem
x509_extensions = uso
prompt = no
[quem]
CN = $nome
[uso]
basicConstraints = critical,CA:false
keyUsage = critical,digitalSignature
extendedKeyUsage = critical,codeSigning
FIM
/usr/bin/openssl req -x509 -newkey rsa:2048 -sha256 -nodes -days 7300 -config $tmp/pedido.cnf \
  -keyout $tmp/chave.pem -out $tmp/cert.pem 2>/dev/null
/usr/bin/openssl pkcs12 -export -inkey $tmp/chave.pem -in $tmp/cert.pem -name "$nome" -out $tmp/par.p12 -passout "pass:$senha"
security create-keychain -p "$senha" $cofre
security set-keychain-settings $cofre
security import $tmp/par.p12 -k $cofre -P "$senha" -T /usr/bin/codesign >/dev/null
# Deixa o codesign usar a chave sem abrir janela de confirmação.
security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$senha" $cofre >/dev/null
security add-generic-password -U -a respiro -s "Respiro assinatura" -w "$senha"
echo "Assinatura criada."
