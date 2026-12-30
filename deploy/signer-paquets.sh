#!/bin/sh
# Signe les paquets de la version en cours (Cargo.toml) : les APK, puis le
# catalogue « version.json », écrit dans le même dossier.
#
#   sh deploy/signer-paquets.sh <dossier des paquets> [<nouveautés.txt>]
#
# Le dossier contient les paquets tels que les fabrique l'intégration continue.
# Fait par la tâche « signature » de GitLab, ou à la main sur l'ordinateur qui
# garde les clés :
#   ~/.config/synkeus-publication/mises-a-jour.cle    signe le catalogue
#     (créée une seule fois : cargo run -p synkeus-update -- cle <fichier>)
#   ~/.config/synkeus-publication/android.properties  signe les APK
#     (storeFile, storePassword, keyAlias)
# Sauvegardez ce dossier : sans ces clés, plus aucune mise à jour n'est
# possible, il faudrait réinstaller SynKeus partout.
#
# Variables : SYNKEUS_CLES (ce dossier), APKSIGNER (apksigner.jar du SDK d'Android).
set -eu

[ $# -ge 1 ] || { sed -n '2,5p' "$0" >&2; exit 2; }
packages=$(cd "$1" && pwd)
notes=${2:-}
[ -z "$notes" ] || notes=$(cd "$(dirname "$notes")" && pwd)/$(basename "$notes")
cd "$(dirname "$0")/.."

keys=${SYNKEUS_CLES:-$HOME/.config/synkeus-publication}
apksigner=${APKSIGNER:-$keys/apksigner.jar}
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
step() { printf '\n==> %s\n' "$*"; }
property() { sed -n "s/^$1=//p" "$keys/android.properties"; }

for apk in "$packages"/*.apk; do
  [ -e "$apk" ] || continue
  step "Signature de ${apk##*/}"
  # Le mot de passe passe par l'environnement : la ligne de commande est visible de tous.
  PASS=$(property storePassword) java -jar "$apksigner" sign --ks "$(property storeFile)" \
    --ks-key-alias "$(property keyAlias)" --ks-pass env:PASS "$apk"
  rm -f "$apk.idsig"
done

step "Catalogue signé"
cargo run --quiet --locked -p synkeus-update -- signer "$keys/mises-a-jour.cle" "$version" "$packages" ${notes:+"$notes"}
