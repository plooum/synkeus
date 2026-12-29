#!/bin/sh
# Propose une nouvelle version aux applications, par votre serveur relais.
#
#   sh deploy/publier-mise-a-jour.sh <dossier des paquets> <serveur SSH> [<nouveautés.txt>]
#
# Le dossier contient les paquets de la version en cours (Cargo.toml), tels que
# les fabrique l'intégration continue. À lancer sur l'ordinateur qui garde les
# clés, jamais sur le serveur ni dans l'intégration continue :
#   ~/.config/synkeus-publication/mises-a-jour.cle    signe le catalogue
#     (créée une seule fois : cargo run -p synkeus-update -- cle <fichier>)
#   ~/.config/synkeus-publication/android.properties  signe les APK
#     (storeFile, storePassword, keyAlias)
# Sauvegardez ce dossier : sans ces clés, plus aucune mise à jour n'est
# possible, il faudrait réinstaller SynKeus partout.
#
# Variables : SYNKEUS_CLES (ce dossier), DONNEES (celui du serveur :
# /var/lib/synkeus, ou avec Docker
# /var/lib/docker/volumes/synkeus-data/_data), APKSIGNER (apksigner.jar du SDK d'Android).
set -eu

[ $# -ge 2 ] || { sed -n '2,5p' "$0" >&2; exit 2; }
packages=$(cd "$1" && pwd)
server=$2
notes=${3:-}
[ -z "$notes" ] || notes=$(cd "$(dirname "$notes")" && pwd)/$(basename "$notes")
cd "$(dirname "$0")/.."

keys=${SYNKEUS_CLES:-$HOME/.config/synkeus-publication}
data=${DONNEES:-/var/lib/synkeus}
apksigner=${APKSIGNER:-$keys/apksigner.jar}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
step() { printf '\n==> %s\n' "$*"; }
property() { sed -n "s/^$1=//p" "$keys/android.properties"; }

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT

step "Paquets de la version $version"
for f in "$packages"/*; do
  case ${f##*/} in
    synkeus-server*) ;;
    *"$version"*.msi | *"$version"*.exe | *"$version"*.deb | *"$version"*.rpm | *"$version"*.AppImage | *"$version"*.dmg | *"$version"*.apk)
      cp "$f" "$tmp/" ;;
  esac
done

for apk in "$tmp"/*.apk; do
  [ -e "$apk" ] || continue
  step "Signature de ${apk##*/}"
  # Le mot de passe passe par l'environnement : la ligne de commande est visible de tous.
  PASS=$(property storePassword) java -jar "$apksigner" sign --ks "$(property storeFile)" \
    --ks-key-alias "$(property keyAlias)" --ks-pass env:PASS "$apk"
  rm -f "$apk.idsig"
done

step "Catalogue signé"
cargo run --quiet --locked -p synkeus-update -- signer "$keys/mises-a-jour.cle" "$version" "$tmp" ${notes:+"$notes"}

step "Envoi à $server"
# Les paquets d'abord, le catalogue en dernier et d'un coup : à aucun moment il
# n'annonce un fichier absent. Les paquets de la version précédente partent ensuite.
tar cf - -C "$tmp" . | ssh "$server" "sudo sh -c '
  set -eu
  dir=$data/mises-a-jour
  new=$data/mises-a-jour.nouveau
  rm -rf \"\$new\" && mkdir -p \"\$dir\" \"\$new\"
  tar xf - -C \"\$new\"
  chmod 755 \"\$dir\" && chmod 644 \"\$new\"/*
  chown -R --reference=$data \"\$dir\" \"\$new\"
  for f in \"\$new\"/*; do
    [ \"\${f##*/}\" = version.json ] || mv -f \"\$f\" \"\$dir/\"
  done
  mv -f \"\$new/version.json\" \"\$dir/version.json\"
  rmdir \"\$new\"
  for f in \"\$dir\"/*; do
    grep -qF \"\${f##*/}\" \"\$dir/version.json\" || [ \"\${f##*/}\" = version.json ] || rm -f \"\$f\"
  done
  ls -l \"\$dir\"
'"

step "Version $version proposée aux applications connectées à $server"
