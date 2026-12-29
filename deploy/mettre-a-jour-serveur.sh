#!/bin/sh
# Met à jour le serveur relais Synkeus installé sous systemd
# (/usr/local/bin/synkeus-server, service « synkeus-server »).
#
# Télécharge le binaire statique (musl, tout Linux) de la release GitHub,
# vérifie sa somme SHA-256, garde l'ancien binaire pour revenir en arrière,
# installe le nouveau et redémarre le service. Les données (numéros attribués)
# ne sont pas touchées ; dans la configuration, seuls les mots de passe en
# clair sont remplacés par leur empreinte (notez-les avant).
#
#   sudo sh mettre-a-jour-serveur.sh            # dernière version publiée
#   sudo sh mettre-a-jour-serveur.sh 0.10.0      # version précise
#
# Depuis un autre ordinateur :
#   ssh serveur 'sudo sh -s' < deploy/mettre-a-jour-serveur.sh
#
# Revenir à la version précédente :
#   sudo mv /usr/local/bin/synkeus-server.precedent /usr/local/bin/synkeus-server
#   sudo systemctl restart synkeus-server
# Jusqu'à la 0.7.0, le serveur ne connaît pas les empreintes : saisissez de
# nouveau password et admin_password dans la configuration.
set -eu

REPO=plooum/synkeus
BIN=/usr/local/bin/synkeus-server
SERVICE=synkeus-server
CONFIG=/etc/synkeus/synkeus-server.toml

[ -f "/etc/systemd/system/$SERVICE.service" ] || {
  echo "Pas de service $SERVICE ici : pour un conteneur, relancez installer-serveur.sh." >&2
  exit 1
}

step() { printf '\n==> %s\n' "$*"; }

version=${1:-}
if [ -z "$version" ]; then
  version=$(curl -fsSL "https://api.github.com/repos/$REPO/releases/latest" \
    | sed -n 's/.*"tag_name": *"v\([^"]*\)".*/\1/p')
  [ -n "$version" ] || { echo "Dernière version introuvable sur GitHub." >&2; exit 1; }
fi
case $(uname -m) in
  x86_64) arch=x86_64 ;;
  aarch64 | arm64) arch=aarch64 ;;
  *) echo "Architecture non prise en charge : $(uname -m)" >&2; exit 1 ;;
esac
name=synkeus-server-$version-$arch-unknown-linux-musl
base=https://github.com/$REPO/releases/download/v$version

step "Version installée : $($BIN --version 2>/dev/null || echo aucune) ; version visée : $version"

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cd "$tmp"

step "Téléchargement de $name et vérification SHA-256"
curl -fsSL -O "$base/$name.tar.gz" -O "$base/SHA256SUMS.txt"
grep " $name.tar.gz\$" SHA256SUMS.txt | sha256sum -c -
tar xzf "$name.tar.gz"
"$name/synkeus-server" --version

step "Installation (ancien binaire gardé dans $BIN.precedent)"
if [ -f "$BIN" ]; then
  cp -p "$BIN" "$BIN.precedent"
fi
install -m 755 "$name/synkeus-server" "$BIN"

if [ -f "$CONFIG" ] && "$BIN" --help | grep -q -- --hash-config; then
  step "Mots de passe de $CONFIG : empreintes seulement"
  "$BIN" --config "$CONFIG" --hash-config
fi

step "Redémarrage du service $SERVICE"
systemctl restart "$SERVICE"
sleep 2
systemctl --no-pager --lines=4 status "$SERVICE"
