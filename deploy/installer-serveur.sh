#!/bin/sh
# Installe le serveur relais SynKeus sous Linux, en service du système ou en
# conteneur Docker, en posant quelques questions : adresse, port, certificat,
# mots de passe.
#
#   curl -fsSLO https://raw.githubusercontent.com/plooum/synkeus/main/deploy/installer-serveur.sh
#   sudo sh installer-serveur.sh            # dernière version publiée
#   sudo sh installer-serveur.sh 0.10.0      # version précise
#   sudo sh installer-serveur.sh synkeus-server-….tar.gz   # archive déjà là
#
# Le script télécharge le binaire statique de la release GitHub, vérifie sa
# somme SHA-256, crée le compte « synkeus », la configuration (mots de passe
# enregistrés sous forme d'empreinte), le certificat, puis le service systemd ou
# le conteneur. L'image du conteneur ne contient que ce binaire : rien n'est
# compilé. Configuration et données sont au même endroit dans les deux cas.
# Relancé sur un serveur déjà installé, il le met à jour et propose de refaire
# la configuration ; les numéros attribués et les mots de passe créés depuis le
# tableau de bord sont conservés.
set -eu

REPO=plooum/synkeus
BIN=/usr/local/bin/synkeus-server
SERVICE=synkeus-server
UNIT=/etc/systemd/system/$SERVICE.service
CONF_DIR=/etc/synkeus
CONFIG=$CONF_DIR/synkeus-server.toml
TLS_DIR=$CONF_DIR/tls
DATA_DIR=/var/lib/synkeus
HOOK=/etc/letsencrypt/renewal-hooks/deploy/synkeus-server.sh
IMAGE=synkeus-server
CONTAINER=synkeus-server

tmp=
cleanup() {
  stty echo 2>/dev/null <&3 || true
  [ -z "$tmp" ] || rm -rf "$tmp"
}

step() { printf '\n==> %s\n' "$*"; }
say() { printf '%s\n' "$*"; }
die() { printf '\nErreur : %s\n' "$*" >&2; exit 1; }
have() { command -v "$1" >/dev/null 2>&1; }

# --- Questions (lues sur le terminal, même si le script arrive par un tube) ---

# ask « question » « défaut » : réponse dans $answer.
ask() {
  if [ -n "$2" ]; then printf '%s [%s] : ' "$1" "$2"; else printf '%s : ' "$1"; fi
  read -r answer <&3 || die "saisie interrompue"
  answer=${answer:-$2}
}

# yes « question » « o|n » : vrai si la réponse est oui.
yes() {
  while :; do
    ask "$1 (o/n)" "$2"
    case $answer in
      [oOyY]*) return 0 ;;
      [nN]*) return 1 ;;
    esac
  done
}

ask_hidden() {
  printf '%s : ' "$1"
  stty -echo <&3
  IFS= read -r answer <&3 || die "saisie interrompue"
  stty echo <&3
  printf '\n'
}

generate() {
  LC_ALL=C tr -dc 'a-hjkmnp-z2-9' </dev/urandom | head -c 16 | sed 's/..../&-/g; s/-$//'
}

# ask_password « nom » : mot de passe dans $password ; $generated vaut 1 s'il
# a été généré (il est alors montré à la fin).
ask_password() {
  while :; do
    ask_hidden "$1 (vide : en générer un)"
    if [ -z "$answer" ]; then
      password=$(generate)
      generated=1
      say "  Généré ; il sera affiché à la fin."
      return
    fi
    if [ "${#answer}" -lt 8 ]; then
      say "  Trop court : 8 caractères au moins."
      continue
    fi
    password=$answer
    ask_hidden "  Le même, pour vérifier"
    if [ "$answer" = "$password" ]; then
      generated=0
      return
    fi
    say "  Les deux saisies diffèrent, recommencez."
  done
}

is_ip() {
  case $1 in
    *:*) return 0 ;;
    *[!0-9.]*) return 1 ;;
    *.*.*.*) return 0 ;;
    *) return 1 ;;
  esac
}

ask_host() {
  default=$(ip -4 route get 192.0.2.1 2>/dev/null | sed -n 's/.* src \([0-9.]*\).*/\1/p' | head -n 1)
  say "Adresse que les applications utiliseront : un nom de domaine qui désigne ce"
  say "serveur (synkeus.exemple.org), ou à défaut son adresse IP."
  while :; do
    ask "Adresse du serveur" "$default"
    host=$answer
    case $host in
      '' | *[!A-Za-z0-9.:-]* | -* | .*) say "  Adresse invalide (ni « https:// », ni espace)." ;;
      *:*:*) return ;; # IPv6
      *:*) say "  Sans le port : il est demandé ensuite." ;;
      *) return ;;
    esac
  done
}

# Installation déjà en place : conteneur, service, ou rien.
current_mode() {
  if have docker && docker container inspect "$CONTAINER" >/dev/null 2>&1; then
    say conteneur
  elif [ -f "$UNIT" ]; then
    say service
  fi
}

# Choix dans $mode : service ou conteneur.
ask_mode() {
  if [ ! -d /run/systemd/system ]; then
    say "Cette machine n'a pas systemd : le serveur sera installé dans un conteneur Docker."
    mode=conteneur
    return
  fi
  say "Comment installer le serveur ?"
  say "  1) Service du système : le plus simple, rien d'autre à installer"
  say "  2) Conteneur Docker : isolé du reste de la machine"
  default=1
  [ "$(current_mode)" != conteneur ] || default=2
  while :; do
    ask "Votre choix" "$default"
    case $answer in
      1) mode=service; return ;;
      2) mode=conteneur; return ;;
    esac
  done
}

need_docker() {
  if ! have docker; then
    yes "Docker n'est pas installé. L'installer avec les paquets de votre système ?" o \
      || die "installez Docker (https://docs.docker.com/engine/install/), puis relancez le script"
    step "Installation de Docker"
    if have apt-get; then
      apt-get update -q && DEBIAN_FRONTEND=noninteractive apt-get install -y -q docker.io
    elif have dnf; then dnf install -y moby-engine || dnf install -y docker
    elif have zypper; then zypper --non-interactive install docker
    elif have pacman; then pacman -S --noconfirm --needed docker
    else die "installez Docker (https://docs.docker.com/engine/install/), puis relancez le script"
    fi
    have docker || die "l'installation de Docker a échoué"
    [ ! -d /run/systemd/system ] || systemctl enable --now docker
  fi
  docker info >/dev/null 2>&1 || die "Docker ne répond pas : démarrez-le, puis relancez le script"
}

ask_port() {
  while :; do
    ask "Port d'écoute" 8443
    port=$answer
    case $port in
      '' | *[!0-9]* | ??????*) ;;
      *) if [ "$port" -ge 1 ] && [ "$port" -le 65535 ]; then return; fi ;;
    esac
    say "  Port invalide (1 à 65535)."
  done
}

ask_file() {
  while :; do
    ask "$1" ""
    [ -f "$answer" ] && return
    say "  Fichier introuvable."
  done
}

# Choix du certificat dans $tls : letsencrypt, auto, fichiers ou proxy.
ask_tls() {
  say "Certificat (chiffrement entre les applications et le serveur) :"
  if is_ip "$host"; then
    default=2
    say "  1) Let's Encrypt : demande un nom de domaine, impossible avec une adresse IP"
  else
    default=1
    say "  1) Let's Encrypt : gratuit, reconnu partout, renouvelé tout seul."
    say "     Le domaine doit déjà désigner ce serveur, joignable d'Internet sur le port 80"
  fi
  say "  2) Auto-signé : aucune condition, mais chaque application demandera une fois"
  say "     d'approuver l'empreinte du serveur"
  say "  3) Fichiers PEM que vous possédez déjà"
  say "  4) Aucun : un proxy inverse HTTPS (Caddy, nginx…) sur cette machine s'en charge"
  while :; do
    ask "Votre choix" "$default"
    case $answer in
      1) if is_ip "$host"; then say "  Il faut un nom de domaine."; else tls=letsencrypt; return; fi ;;
      2) tls=auto; return ;;
      3)
        tls=fichiers
        ask_file "Certificat, chaîne complète (fullchain.pem)"
        cert_file=$answer
        ask_file "Clé privée (privkey.pem)"
        key_file=$answer
        return ;;
      4) tls=proxy; return ;;
    esac
  done
}

ask_letsencrypt() {
  # Déjà un certificat pour ce domaine : le reprendre, sans y toucher.
  [ ! -f "/etc/letsencrypt/live/$host/fullchain.pem" ] || return 0
  if ! yes "Acceptez-vous les conditions de Let's Encrypt (https://letsencrypt.org/repository/) ?" o; then
    say "Sans cet accord, le certificat sera auto-signé."
    tls=auto
    return
  fi
  while :; do
    ask "E-mail pour Let's Encrypt (facultatif)" ""
    email=$answer
    case $email in
      '' | ?*@?*.?*) return ;;
    esac
    say "  Adresse e-mail invalide."
  done
}

# --- Installation ---

# Prépare le binaire dans $new et sa version dans $version.
fetch() {
  if [ -n "$archive" ]; then
    step "Archive $archive"
    tar xzf "$archive" -C "$tmp" || die "archive illisible"
    new=$(find "$tmp" -mindepth 1 -maxdepth 1 -type d -name 'synkeus-server-*' | head -n 1)
    [ -n "$new" ] && [ -f "$new/synkeus-server" ] || die "ce n'est pas une archive du serveur SynKeus"
  else
    download
  fi
  "$new/synkeus-server" --help 2>/dev/null | grep -q -- --hash-password \
    || die "ce serveur ne fonctionne pas ici : version trop ancienne (0.8.0 au moins) ou autre système"
  version=$("$new/synkeus-server" --version | sed 's/.* //')
}

download() {
  if [ -z "$version" ]; then
    version=$(curl -fsSL "https://api.github.com/repos/$REPO/releases/latest" \
      | sed -n 's/.*"tag_name": *"v\{0,1\}\([^"]*\)".*/\1/p' | head -n 1)
  fi
  [ -n "$version" ] || die "dernière version introuvable ; indiquez-la : sudo sh installer-serveur.sh 0.10.0"
  name=synkeus-server-$version-$arch-unknown-linux-musl
  base=https://github.com/$REPO/releases/download/v$version
  step "Téléchargement du serveur $version et vérification SHA-256"
  (
    cd "$tmp"
    curl -fsSL -O "$base/$name.tar.gz" -O "$base/SHA256SUMS.txt"
    grep " $name.tar.gz\$" SHA256SUMS.txt >somme.txt
    sha256sum -c somme.txt
    tar xzf "$name.tar.gz"
  ) || die "téléchargement ou vérification impossible"
  new=$tmp/$name
}

install_files() {
  if ! getent passwd synkeus >/dev/null; then
    nologin=$(command -v nologin || echo /bin/false)
    useradd --system --user-group --home-dir "$DATA_DIR" --shell "$nologin" synkeus
  fi
  install -d -o synkeus -g synkeus -m 700 "$DATA_DIR"
  install -d -m 755 "$CONF_DIR"
  if [ "$mode" = conteneur ]; then build_image; return; fi
  step "Installation de $BIN et du service $SERVICE"
  [ ! -f "$BIN" ] || cp -p "$BIN" "$BIN.precedent"
  install -m 755 "$new/synkeus-server" "$BIN"
  # Une unité déjà en place a pu être adaptée : on la garde.
  [ -f "$UNIT" ] || install -m 644 "$new/synkeus-server.service" "$UNIT"
}

# Image faite du seul binaire statique : rien à compiler ni à télécharger.
# Celle de la version précédente reste là : « installer-serveur.sh 0.10.0 ».
build_image() {
  step "Image Docker $IMAGE:$version"
  old=$(docker image inspect -f '{{.Id}}' "$IMAGE:$version" 2>/dev/null) || old=
  chmod 755 "$new/synkeus-server"
  tar cf - -C "$new" --owner=0 --group=0 synkeus-server \
    | docker import --change 'ENTRYPOINT ["/synkeus-server"]' - "$IMAGE:$version" >/dev/null \
    || die "création de l'image impossible"
}

install_certbot() {
  have certbot && return
  step "Installation de certbot"
  if have apt-get; then
    apt-get update -q && DEBIAN_FRONTEND=noninteractive apt-get install -y -q certbot
  elif have dnf; then dnf install -y certbot
  elif have yum; then yum install -y certbot
  elif have zypper; then zypper --non-interactive install certbot
  elif have pacman; then pacman -S --noconfirm --needed certbot
  else return 1
  fi
}

port_80_busy() {
  have ss && [ -n "$(ss -Hltn 'sport = :80' 2>/dev/null)" ]
}

get_letsencrypt() {
  live=/etc/letsencrypt/live/$host
  if [ -f "$live/fullchain.pem" ]; then
    say "Certificat Let's Encrypt déjà présent pour $host : il est repris."
  else
    install_certbot || return 1
    step "Demande du certificat pour $host"
    set -- certonly --non-interactive --agree-tos --cert-name "$host" -d "$host"
    if [ -n "$email" ]; then
      set -- "$@" -m "$email"
    else
      set -- "$@" --register-unsafely-without-email
    fi
    if port_80_busy; then
      say "Un serveur web occupe déjà le port 80 : certbot va passer par lui."
      ask "Dossier que ce serveur web publie pour http://$host/" /var/www/html
      [ -d "$answer" ] || { say "Dossier introuvable."; return 1; }
      set -- "$@" --webroot -w "$answer"
    else
      open_port 80 "Let's Encrypt, y compris les renouvellements"
      set -- "$@" --standalone
    fi
    certbot "$@" || return 1
  fi

  if [ "$mode" = conteneur ]; then
    restart="docker restart $CONTAINER"
  else
    restart="systemctl try-restart $SERVICE"
  fi
  # Le serveur n'a pas accès à /etc/letsencrypt : il lit une copie, refaite
  # à chaque renouvellement.
  install -d -m 755 "$(dirname "$HOOK")"
  cat >"$HOOK" <<EOF
#!/bin/sh
# Créé par installer-serveur.sh : donne au serveur SynKeus son certificat renouvelé.
set -eu
[ "\${RENEWED_LINEAGE:-}" = "$live" ] || exit 0
install -o root -g synkeus -m 640 "$live/fullchain.pem" "$TLS_DIR/fullchain.pem"
install -o root -g synkeus -m 640 "$live/privkey.pem" "$TLS_DIR/privkey.pem"
$restart
EOF
  chmod 755 "$HOOK"
  copy_cert "$live/fullchain.pem" "$live/privkey.pem"

  # Debian active la tâche de renouvellement seul, pas les autres.
  for timer in certbot.timer certbot-renew.timer snap.certbot.renew.timer; do
    if systemctl cat "$timer" >/dev/null 2>&1; then
      systemctl enable --now "$timer" >/dev/null 2>&1 && return 0
    fi
  done
  warning="Aucune tâche de renouvellement trouvée : lancez « certbot renew » chaque semaine (cron)."
}

copy_cert() {
  install -d -o root -g synkeus -m 750 "$TLS_DIR"
  install -o root -g synkeus -m 640 "$1" "$TLS_DIR/fullchain.pem"
  install -o root -g synkeus -m 640 "$2" "$TLS_DIR/privkey.pem"
}

hash_password() { printf '%s\n' "$1" | "$new/synkeus-server" --hash-password; }

write_config() {
  step "Configuration : $CONFIG"
  admin_hash=$(hash_password "$admin")
  client_hash=$(hash_password "$client")
  # Dans un conteneur, c'est Docker qui réserve l'accès à cette machine.
  if [ "$tls" = proxy ] && [ "$mode" = service ]; then listen=127.0.0.1:$port; else listen=0.0.0.0:$port; fi
  if [ -f "$CONFIG" ]; then
    cp -p "$CONFIG" "$CONFIG.precedent"
    say "Ancienne configuration gardée dans $CONFIG.precedent"
  fi
  {
    say "# Créé par installer-serveur.sh. Toutes les options :"
    say "# https://github.com/$REPO/blob/main/deploy/synkeus-server.example.toml"
    say "listen = \"$listen\""
    say "id_length = 9"
    say "data_dir = \"$DATA_DIR\""
    say ""
    if [ "$mode" = conteneur ]; then
      say "# Empreintes des mots de passe. Pour en changer, relancez installer-serveur.sh."
    else
      say "# Empreintes des mots de passe. Pour en changer, écrivez le nouveau à la place,"
      say "# puis : sudo synkeus-server --config $CONFIG --hash-config"
      say "#        sudo systemctl restart $SERVICE"
    fi
    say "admin_password = '$admin_hash'"
    say "password = '$client_hash'"
    say ""
    say "[tls]"
    case $tls in
      proxy) say "enabled = false" ;;
      auto) say "self_signed_names = [\"$host\", \"localhost\", \"127.0.0.1\"]" ;;
      *)
        say "cert = \"$TLS_DIR/fullchain.pem\""
        say "key = \"$TLS_DIR/privkey.pem\"" ;;
    esac
  } >"$tmp/config.toml"
  install -o root -g synkeus -m 640 "$tmp/config.toml" "$CONFIG"

  [ "$mode" = service ] || return 0
  dropin=$UNIT.d/port.conf
  if [ "$port" -lt 1024 ]; then
    install -d -m 755 "$UNIT.d"
    printf '[Service]\nAmbientCapabilities=CAP_NET_BIND_SERVICE\n' >"$dropin"
  else
    rm -f "$dropin"
  fi
}

# open_port port raison : seulement si un pare-feu connu est actif.
open_port() {
  if have ufw && LC_ALL=C ufw status 2>/dev/null | grep -q '^Status: active'; then
    if yes "Ouvrir le port $1 dans le pare-feu ufw ($2) ?" o; then ufw allow "$1/tcp"; fi
  elif have firewall-cmd && firewall-cmd --state >/dev/null 2>&1; then
    if yes "Ouvrir le port $1 dans le pare-feu firewalld ($2) ?" o; then
      firewall-cmd --quiet --permanent --add-port="$1/tcp"
      firewall-cmd --quiet --add-port="$1/tcp"
    fi
  fi
}

start_server() {
  if [ "$mode" = conteneur ]; then start_container; else start_service; fi
  say "Le serveur fonctionne."
}

# Lit dans la configuration ce qui sert à lancer le conteneur.
config_port() { sed -n 's/^listen *= *".*:\([0-9]*\)".*/\1/p' "$CONFIG" | head -n 1; }
config_proxy() { sed -n '/^\[tls\]/,$p' "$CONFIG" | grep -q '^enabled *= *false'; }

start_container() {
  step "Démarrage du conteneur"
  if [ -d /run/systemd/system ] && systemctl is-enabled --quiet "$SERVICE" 2>/dev/null; then
    say "Le service installé auparavant est arrêté : le conteneur prend sa place."
    systemctl disable --now "$SERVICE" >/dev/null 2>&1 || true
  fi
  port=$(config_port)
  [ -n "$port" ] || die "port d'écoute introuvable dans $CONFIG"
  publish=$port:$port
  if config_proxy; then publish=127.0.0.1:$publish; fi
  docker rm -f "$CONTAINER" >/dev/null 2>&1 || true
  docker run -d --name "$CONTAINER" --restart unless-stopped \
    --user "$(id -u synkeus):$(id -g synkeus)" --read-only --cap-drop ALL \
    --security-opt no-new-privileges --log-opt max-size=10m --log-opt max-file=3 \
    -p "$publish" -v "$CONF_DIR:$CONF_DIR:ro,z" -v "$DATA_DIR:$DATA_DIR:z" \
    "$IMAGE:$version" --config "$CONFIG" >/dev/null || die "le conteneur n'a pas pu être créé"
  sleep 3
  if [ "$(docker container inspect -f '{{.State.Status}} {{.RestartCount}}' "$CONTAINER")" != "running 0" ]; then
    docker logs --tail 15 "$CONTAINER" || true
    die "le serveur n'a pas démarré (messages ci-dessus)"
  fi
  # La même version, installée de nouveau, a remplacé cette image.
  [ -z "$old" ] || docker image rm "$old" >/dev/null 2>&1 || true
}

start_service() {
  step "Démarrage du service"
  if have docker && docker container inspect "$CONTAINER" >/dev/null 2>&1; then
    say "Le conteneur installé auparavant est retiré : le service prend sa place."
    docker rm -f "$CONTAINER" >/dev/null
  fi
  systemctl daemon-reload
  systemctl enable "$SERVICE" >/dev/null 2>&1
  systemctl restart "$SERVICE"
  sleep 3
  if ! systemctl is-active --quiet "$SERVICE"; then
    journalctl -u "$SERVICE" -n 15 --no-pager || true
    die "le serveur n'a pas démarré (messages ci-dessus)"
  fi
}

# Empreinte SHA-256 du certificat, au format affiché par les applications.
fingerprint() {
  sed -n '/BEGIN CERT/,/END CERT/{/CERT/!p;/END CERT/q;}' "$1" | base64 -d | sha256sum \
    | cut -d ' ' -f 1 | tr 'a-f' 'A-F' | sed 's/../&:/g; s/:$//'
}

summary() {
  case $host in *:*) shown="[$host]" ;; *) shown=$host ;; esac
  step "Installation terminée"
  if [ "$tls" = proxy ]; then
    say "Faites pointer votre proxy HTTPS (WebSocket compris) vers http://127.0.0.1:$port"
    say "Adresse à saisir dans l'application : $shown:443"
    say "Tableau de bord : https://$shown/"
  else
    say "Adresse à saisir dans l'application : $shown:$port"
    say "Tableau de bord : https://$shown:$port/"
  fi
  say ""
  if [ "$admin_generated" = 1 ]; then
    say "Mot de passe d'administration (tableau de bord) : $admin"
  else
    say "Mot de passe d'administration (tableau de bord) : celui que vous avez saisi"
  fi
  if [ "$client_generated" = 1 ]; then
    say "Mot de passe du serveur (applications)          : $client"
  else
    say "Mot de passe du serveur (applications)          : celui que vous avez saisi"
  fi
  say "Notez-les maintenant : le serveur n'en garde qu'une empreinte."
  case $tls in
    auto)
      say ""
      say "Empreinte du certificat, à comparer à la première connexion :"
      say "  $(fingerprint "$DATA_DIR/self-signed-cert.pem")" ;;
    fichiers)
      say ""
      say "Le certificat a été copié dans $TLS_DIR : à son renouvellement, remplacez cette"
      if [ "$mode" = conteneur ]; then
        say "copie puis lancez « sudo docker restart $CONTAINER »."
      else
        say "copie puis lancez « sudo systemctl restart $SERVICE »."
      fi ;;
  esac
  if [ -n "$warning" ]; then say ""; say "Attention : $warning"; fi
  if [ "$tls" != proxy ]; then
    say ""
    say "Le port $port (TCP) doit être ouvert chez votre hébergeur ou redirigé par votre box."
  fi
  if [ "$mode" = conteneur ]; then
    say "Messages du serveur : sudo docker logs $CONTAINER"
  else
    say "Messages du serveur : sudo journalctl -u $SERVICE"
  fi
  say "Pour le mettre à jour : relancez ce script."
}

main() {
  version=
  archive=
  if [ -f "${1:-}" ]; then archive=$1; else version=${1:-}; version=${version#v}; fi
  warning=
  email=
  [ "$(id -u)" -eq 0 ] || die "à lancer en administrateur : sudo sh installer-serveur.sh"
  [ "$(uname -s)" = Linux ] || die "ce script demande une machine Linux"
  case $(uname -m) in
    x86_64 | amd64) arch=x86_64 ;;
    aarch64 | arm64) arch=aarch64 ;;
    *) die "architecture non prise en charge : $(uname -m)" ;;
  esac
  for tool in curl tar gzip sha256sum base64 useradd; do
    have "$tool" || die "commande « $tool » absente : installez-la, puis relancez le script"
  done
  (: </dev/tty) 2>/dev/null || die "ce script pose des questions : lancez-le dans un terminal (avec ssh : ssh -t)"
  exec 3</dev/tty
  trap cleanup EXIT
  trap 'exit 130' INT TERM HUP
  # Pas dans /tmp : des serveurs y interdisent l'exécution.
  tmp=$(mktemp -d /var/lib/synkeus-installation.XXXXXX)

  say "Installation du serveur relais SynKeus"
  if [ -f "$CONFIG" ]; then
    say "Un serveur est déjà configuré sur cette machine."
    mode=$(current_mode)
    if [ -n "$mode" ] && ! yes "Refaire sa configuration ? Sinon, il est seulement mis à jour" n; then
      fetch
      install_files
      "$new/synkeus-server" --config "$CONFIG" --hash-config
      start_server
      return
    fi
  fi

  say ""
  ask_mode
  [ "$mode" = service ] || need_docker
  say ""
  ask_host
  ask_port
  say ""
  ask_tls
  [ "$tls" != letsencrypt ] || ask_letsencrypt
  say ""
  say "Deux mots de passe, différents : l'un pour administrer le serveur depuis son"
  say "tableau de bord, l'autre à donner aux personnes qui utiliseront l'application."
  ask_password "Mot de passe d'administration"
  admin=$password admin_generated=$generated
  while :; do
    ask_password "Mot de passe du serveur (applications)"
    client=$password client_generated=$generated
    [ "$client" = "$admin" ] || break
    say "  Il doit être différent du mot de passe d'administration."
  done

  fetch
  install_files
  case $tls in
    letsencrypt)
      if ! get_letsencrypt; then
        say ""
        say "Le certificat Let's Encrypt n'a pas pu être obtenu. Vérifiez que $host désigne"
        say "bien ce serveur et que le port 80 est ouvert ; vous pourrez relancer ce script."
        yes "Continuer pour l'instant avec un certificat auto-signé ?" o || die "installation interrompue"
        tls=auto
      fi ;;
    fichiers) copy_cert "$cert_file" "$key_file" ;;
  esac
  # Certificat auto-signé : il est repris s'il existe déjà, car les
  # applications ont approuvé son empreinte.
  write_config
  # Docker ouvre lui-même le pare-feu pour les ports qu'il publie.
  [ "$tls" = proxy ] || [ "$mode" = conteneur ] || open_port "$port" "applications SynKeus"
  start_server
  summary
}

# Tout est dans main : un téléchargement interrompu n'exécute rien.
main "$@"
