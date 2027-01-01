<p align="center"><img src="crates/client/icons/128x128.png" alt="" width="96"></p>

# SynKeus

**Français** · [English](README.en.md)

[![CI](https://github.com/plooum/synkeus/actions/workflows/ci.yml/badge.svg)](https://github.com/plooum/synkeus/actions/workflows/ci.yml)
[![Dernière version](https://img.shields.io/github/v/release/plooum/synkeus?label=version)](https://github.com/plooum/synkeus/releases/latest)

**Prise en main à distance, libre et auto-hébergée**, pour Linux, Windows, macOS et Android.

Vous hébergez vous-même le serveur relais. Les clients s'y connectent en TLS, reçoivent un numéro facile à retenir, et chacun peut prendre la main sur un autre appareil en saisissant son numéro.

> Le nom vient du grec *syn* (« ensemble ») et de *Lynkeus* (Lyncée), l'Argonaute dont la vue perçait les murs et portait au loin.

**[Guide de démarrage](docs/guide.md)** : installer le serveur, installer un client, le configurer.

## Fonctionnalités

- **Serveur relais auto-hébergé**, installé par un script guidé : TLS avec échange de clés post-quantique, mots de passe par client ou par groupe, tableau de bord d'administration.
- **Numéro stable** pour chaque appareil, de 3 à 12 chiffres (paramétrable).
- **Chiffrement de bout en bout** entre les deux appareils, avec un code de sécurité à comparer.
- **Deux modes d'accès** : standard (chaque demande est acceptée à la main) ou sans surveillance (mot de passe d'accès).
- **Vidéo H.264** à la taille native de l'écran, jusqu'à la 4K (JPEG en secours), tous les écrans à la fois, zoom et plein écran.
- **Souris et clavier**, accents compris, et **jusqu'à 8 contrôleurs** en même temps, chacun avec son curseur et sa couleur.
- **Discussion, fichiers et presse-papier** (texte) dans les deux sens.
- **Carnet d'ordinateurs** : noms, groupes, recherche.
- **Client web** : prendre la main depuis le navigateur, sans rien installer.
- **Service de session** (démarrage caché) et **service système** (accès avant l'ouverture de session).

### Selon le système

| Appareil contrôlé | Linux X11 | Linux Wayland | Windows | macOS | Android |
|---|---|---|---|---|---|
| Prise en main | ✅ | ⚠️ après autorisation du bureau | ✅ | ✅ après autorisation | ✅ partage accepté sur l'appareil |
| Curseurs (appareil distant et contrôleurs) | ✅ | ❌ | ✅ | ✅ | ❌ |
| Plusieurs contrôleurs à la fois | ✅ | ⚠️ sans curseurs | ✅ | ✅ | ⚠️ sans curseurs |
| Ctrl+Alt+Suppr | — | — | ✅ avec le service système | — | — |
| Service système | ✅ | ❌ | ✅ | ✅ | ❌ |

## Feuille de route

L'essentiel est en place. Il reste à terminer :

- [ ] **Windows** : vérifier la reprise de l'image après une demande d'autorisation (UAC) sans le service système, et plusieurs écrans avec un affichage agrandi
- [ ] **Installateurs signés** pour Windows et macOS, sans avertissement à l'ouverture
- [ ] **Interface en anglais** : application, tableau de bord et script d'installation
- [ ] **Client Android** : l'essayer sur de vrais téléphones (il ne l'a été que dans l'émulateur, sous Android 15)
- [ ] **Client iPhone et iPad, prise en main** : contrôler un ordinateur depuis l'appareil, avec gestes tactiles et clavier virtuel
- [ ] **Client iPhone et iPad, hôte** : partager l'écran de l'appareil, en affichage seul

Limites connues :

- **Linux** : le service système et l'accès sans surveillance complet demandent X11, car Wayland impose une autorisation du bureau.
- **Android** (contrôlé) : le système demande une autorisation à chaque partage d'écran, ce qui exclut un accès sans surveillance complet ; le verrouillage de l'appareil peut arrêter le partage. Le contrôle demande en plus d'activer à la main le service d'accessibilité.
- **iPhone et iPad** (hôte, à venir) : iOS ne permet pas à une application de contrôler l'appareil à distance. L'écran pourra seulement être vu, et le partage devra être lancé sur l'appareil.

## Télécharger

Les installateurs et le serveur relais de chaque version sont sur la [page des versions](https://github.com/plooum/synkeus/releases/latest) :

| Système | Client | Serveur relais |
|---|---|---|
| Linux x86_64 et ARM64 | `.AppImage`, `.deb`, `.rpm` | `synkeus-server-…-linux-musl.tar.gz` (statique, toute distribution) ou `…-linux-gnu.tar.gz` (glibc 2.38 ou plus) |
| Windows 10/11 | `…-setup.exe` ou `.msi` | `synkeus-server-…-windows-msvc.zip` |
| macOS (Apple Silicon et Intel) | `.dmg` | `synkeus-server-…-apple-darwin.tar.gz` |

Pour Android, l'APK se compile pour l'instant soi-même (voir [Compiler](#compiler)).

Les installateurs ne sont pas signés par un éditeur reconnu. Sous Windows, SmartScreen peut demander une confirmation (*Informations complémentaires* → *Exécuter quand même*). Sous macOS, l'application est bloquée à la première ouverture : autorisez-la dans *Réglages Système → Confidentialité et sécurité → Ouvrir quand même*. Le service système demande, sous Linux, le paquet `.deb` ou `.rpm` plutôt que l'AppImage.

## Fonctionnement

```text
 Contrôleur                       Serveur relais                         Hôte
 (client SynKeus)                 (synkeus-server)                       (client SynKeus)
      │  ── wss:// (TLS) ──────────▶  attribue les numéros  ◀────────── wss:// (TLS) ──  │
      │  « je veux contrôler 415 486 » ───────────────────▶  « 896 518 demande l'accès » │
      │                                                         acceptation (ou mot de   │
      │  ◀──────────────── session ouverte ──────────────────── passe sans surveillance) │
      │  souris, clavier ──────────────▶ relais ──────────────────────────────────────▶  │
      │  ◀────────────────────────────── relais ◀────────────────────── vidéo H.264 ──  │
      │         (tout ce qui passe entre les deux appareils est chiffré de bout en bout)  │
```

Le dépôt est un espace de travail Cargo :

| Dossier | Rôle |
|---|---|
| [`crates/proto`](crates/proto) | Protocole partagé (messages JSON et binaires) |
| [`crates/server`](crates/server) | Serveur relais `synkeus-server` |
| [`crates/core`](crates/core) | Cœur du client : connexion, chiffrement de bout en bout, capture et vidéo, injection souris/clavier, fichiers, presse-papier |
| [`crates/system`](crates/system) | Intégration au système : démarrage automatique, service système et superviseur (sans dépendance C, vérifiable pour toutes les plateformes) |
| [`crates/update`](crates/update) | Catalogue signé des mises à jour, et outil de publication |
| [`crates/client`](crates/client) | Application de bureau `synkeus` (Tauri), interface dans [`ui/`](crates/client/ui) |
| [`crates/mobile`](crates/mobile) | Application Android (Tauri) : même interface, et le code Kotlin dans [`gen/android`](crates/mobile/gen/android) |
| [`docs`](docs) | Guide de démarrage, en français et en anglais |
| [`deploy`](deploy) | Installation guidée du serveur, exemple de configuration, Docker Compose, service systemd |

Une seule base de code sert pour les trois systèmes. La capture d'écran ([xcap](https://crates.io/crates/xcap)) et l'injection d'entrées (API du système sous Windows et macOS, [enigo](https://crates.io/crates/enigo) sous Linux) s'adaptent au système. La vidéo est encodée par [OpenH264](https://github.com/cisco/openh264), compilé depuis ses sources, et décodée par le moteur web de l'application (WebCodecs).

## Héberger le serveur

### Avec Docker (recommandé)

Pas à pas dans le [guide de démarrage](docs/guide.md#1-installer-le-serveur).

```bash
docker run -d --name synkeus --restart unless-stopped -p 8443:8443 -v synkeus-data:/data plooum/synkeus-server
docker logs synkeus   # affiche le code de première configuration
```

Ouvrez ensuite `https://<adresse du serveur>:8443/` dans un navigateur et saisissez ce code : la page demande l'adresse du serveur, le certificat et les deux mots de passe (administration et applications ; laissez vide pour les générer), puis le serveur démarre. Sans le code, personne ne peut le configurer à votre place. Pour le certificat, au choix :

- **automatique** (auto-signé) : rien à fournir, chaque application approuve une fois l'empreinte affichée ;
- **votre proxy HTTPS** (Caddy, nginx, Traefik…), avec votre nom de domaine ;
- **vos propres fichiers PEM**, à choisir dans la page.

L'image existe pour x86_64 et ARM64. Elle contient le serveur, qui tourne sans droits d'administration, et les applications de la même version, qu'il propose sur sa [page de téléchargement](#page-de-téléchargement) et comme [mises à jour](#mises-à-jour). Tout ce qu'il garde est dans le volume `synkeus-data`. Avec Docker Compose, prenez [`deploy/docker-compose.yml`](deploy/docker-compose.yml) ; la mise à jour tient alors en une commande :

```bash
docker compose pull && docker compose up -d
```

Pour refaire la configuration (mot de passe d'administration oublié, nouvelle adresse), sans perdre les numéros ni les mots de passe des clients :

```bash
docker exec synkeus /synkeus-server --reset-setup && docker restart synkeus
```

Pour fabriquer l'image depuis les sources, sans les applications : `docker build -t plooum/synkeus-server .`

### Sans Docker, en un script (Linux)

Sur un serveur Linux avec systemd (x86_64 ou ARM64), connecté en terminal :

```bash
curl -fsSLO https://raw.githubusercontent.com/plooum/synkeus/main/deploy/installer-serveur.sh
sudo sh installer-serveur.sh
```

Le [script](deploy/installer-serveur.sh) pose les mêmes questions, puis s'occupe du reste : binaire vérifié par sa somme SHA-256, compte système, configuration, service, et ouverture du port dans `ufw` ou `firewalld`. Il sait aussi obtenir et renouveler un certificat **Let's Encrypt**, avec un nom de domaine qui désigne ce serveur et le port 80 joignable d'Internet. Il affiche à la fin l'adresse à saisir dans l'application.

Relancez-le pour mettre à jour le serveur ou refaire sa configuration : les numéros attribués et les mots de passe créés depuis le tableau de bord sont conservés. Sans accès à GitHub depuis le serveur, donnez-lui l'archive d'une version : `sudo sh installer-serveur.sh synkeus-server-….tar.gz`.

### À la main

```bash
cargo build --release -p synkeus-server
./target/release/synkeus-server --listen 0.0.0.0:8443 --id-length 9
```

Options principales (aussi disponibles en variables `SYNKEUS_*` ou dans un fichier TOML, voir [`deploy/synkeus-server.example.toml`](deploy/synkeus-server.example.toml)) :

| Option | Rôle | Défaut |
|---|---|---|
| `--listen` | Adresse d'écoute | `0.0.0.0:8443` |
| `--id-length` | Chiffres des numéros (3 à 12) | `9` |
| `--password` | Mot de passe commun des clients, en plus de ceux créés depuis le tableau de bord | aucun |
| `--admin-password` | Mot de passe d'administration du tableau de bord (distinct de celui des clients) | aucun : tableau de bord désactivé |
| `--hash-password` | Lit un mot de passe sur l'entrée standard et affiche son empreinte Argon2id, à donner à la place du mot de passe | — |
| `--hash-config` | Remplace par leur empreinte les mots de passe en clair du fichier de configuration | — |
| `--data-dir` | Numéros attribués, mots de passe des clients, certificat auto-signé | `data` |
| `--tls-cert`, `--tls-key` | Certificat et clé PEM (Let's Encrypt…) | auto-signé |
| `--no-tls` | Uniquement derrière un proxy inverse HTTPS | — |
| `--frame-origins` | Sites HTTPS autorisés à afficher les pages du serveur dans un cadre (iframe), séparés par des virgules. La connexion au tableau de bord n'y fonctionne que si le site partage le domaine du serveur | aucun |

**Aucun mot de passe n'est enregistré en clair** : `password` et `admin_password` acceptent une empreinte Argon2id. Un mot de passe écrit en clair dans le fichier est remplacé par son empreinte au démarrage ; si le serveur n'a pas le droit de modifier ce fichier (cas du service systemd), il le signale, et cette commande s'en charge :

```bash
sudo synkeus-server --config /etc/synkeus/synkeus-server.toml --hash-config
```

Un service systemd prêt à l'emploi se trouve dans [`deploy/synkeus-server.service`](deploy/synkeus-server.service).

Pour mettre à jour un serveur installé ainsi avec le binaire statique de la dernière version (somme SHA-256 vérifiée, ancien binaire gardé, service redémarré), lancez [`deploy/mettre-a-jour-serveur.sh`](deploy/mettre-a-jour-serveur.sh) sur le serveur, ou depuis un autre ordinateur :

```bash
ssh mon-serveur 'sudo sh -s' < deploy/mettre-a-jour-serveur.sh
```

### Tableau de bord

Le serveur sert aussi une page web d'administration, à son adresse (par exemple `https://synkeus.exemple.org:8443/`). Elle s'ouvre **uniquement avec le mot de passe d'administration** (`admin_password`) ; sans lui, elle est désactivée. Les mots de passe des clients n'y donnent jamais accès : un client ne voit pas les autres. Le serveur refuse de démarrer si `admin_password` est égal à `password`.

Elle montre en direct les appareils en ligne (nom, numéro, mot de passe utilisé, version, adresse), les demandes en attente et les sessions en cours (qui contrôle qui, depuis quand).

Elle gère aussi les **mots de passe des clients** : un par client ou par groupe de clients (« Famille Martin », « Bureau »…). À la création, choisissez le mot de passe ou laissez-le générer (par exemple `k7mq-x3fa-29tn-pwe4`) ; il n'est montré qu'une fois, le serveur n'en garde qu'une empreinte Argon2id (`mots-de-passe.json` dans le dossier des données). La liste indique la date de dernière connexion et les appareils en ligne avec chacun. Supprimer un mot de passe déconnecte ces appareils, qui affichent « mot de passe du serveur incorrect » ; il reste récupérable pendant 30 jours (« Rétablir »). Créations, suppressions et rétablissements sont notés avec leur date et l'adresse de l'administrateur dans `mots-de-passe.journal`, au même endroit. Le mot de passe `password` du fichier de configuration reste accepté à côté ; sans aucun mot de passe, le serveur est ouvert à tous.

Depuis ce tableau de bord, **« Prendre la main »** ouvre le client web : on contrôle un ordinateur depuis le navigateur, sans rien installer (contrôleur seul : le navigateur ne partage pas son écran). Le chiffrement de bout en bout est le même que celui de l'application, compilé en WebAssembly ([`crates/web`](crates/web)) : code de sécurité à vérifier, ou mot de passe d'accès sans surveillance. La vidéo est décodée par WebCodecs (H.264, sinon JPEG). Le module WebAssembly est intégré au binaire du serveur ; après une modification de `crates/web`, `crates/e2e` ou `crates/proto`, reconstruisez-le avec [`crates/web/construire.sh`](crates/web/construire.sh).

### Page de téléchargement

`https://synkeus.exemple.org:8443/telecharger` donne les applications à vos proches, sans passer par GitHub. La page demande **un mot de passe de client**, celui qui servira ensuite dans l'application, puis propose d'abord le paquet de l'appareil et l'adresse de serveur à saisir. Le tableau de bord en copie le lien.

Avec l'image Docker, les applications sont déjà là. Sans Docker, elle propose les paquets déposés pour les [mises à jour](#mises-à-jour) ; tant qu'il n'y en a pas, elle le dit. Le mot de passe protège la page, pas les paquets : ce sont les mêmes pour tout le monde, et les applications les téléchargent sans mot de passe pour se mettre à jour.

### Certificat

- **Avec un nom de domaine** : utilisez un certificat Let's Encrypt (`--tls-cert`/`--tls-key`), ou placez le serveur derrière Caddy ou nginx avec `--no-tls`. Les clients le reconnaissent sans rien demander.
- **Sans nom de domaine** : le serveur génère un certificat auto-signé et affiche son **empreinte SHA-256** au démarrage. À la première connexion, le client affiche l'empreinte reçue : si elle est identique, approuvez-la. Le client la retient. Si elle change un jour, il refuse la connexion et prévient d'une possible interception.

## Le client

### Compiler

Prérequis : [Rust](https://rustup.rs) 1.92 ou plus récent. Sous Linux (Debian/Ubuntu), installez aussi :

```bash
sudo apt install libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev libxdo-dev libssl-dev libxcb1-dev libxrandr-dev libdbus-1-dev libpipewire-0.3-dev libwayland-dev libegl-dev libgbm-dev clang
```

Puis :

```bash
cargo run -p synkeus-client          # lancer en développement
cargo install tauri-cli --version '^2'
cd crates/client && cargo tauri build   # installateurs : .deb/.rpm/AppImage, .msi/.exe, .dmg
```

Pour Android : SDK (plateforme 36, NDK 28), Java 21 et `rustup target add aarch64-linux-android`, avec `ANDROID_HOME` et `NDK_HOME` définis. Sans clé de publication (`gen/android/keystore.properties`), l'APK est signé avec la clé d'essai d'Android.

```bash
cd crates/mobile && cargo tauri android build --apk --target aarch64
```

Les installateurs doivent être construits sur le système visé. L'intégration continue s'en charge : [`ci.yml`](.github/workflows/ci.yml) lance Clippy et les tests sous Linux et Windows à chaque envoi, et [`ci-macos.yml`](.github/workflows/ci-macos.yml) fait de même sous macOS, à part et sans bloquer (les machines macOS de GitHub manquent souvent). Lancés à la main, ils essaient aussi l'application sur de vrais bureaux : souris, clavier, curseurs, installateurs et service système. [`release.yml`](.github/workflows/release.yml) se lance à la main, y compris depuis une copie du projet, et publie une version avec l'étiquette `vX.Y.Z` donnée, dès qu'un des quatre groupes (clients Linux, client Windows, serveurs Linux, macOS) est construit ; les fichiers des autres s'y ajoutent ensuite. L'étiquette doit correspondre à la version de `Cargo.toml` et avoir son entrée dans [`CHANGELOG.md`](CHANGELOG.md).

### Utiliser

Première installation : suivez le [guide de démarrage](docs/guide.md#2-installer-un-client-linux).

1. Sur l'accueil, saisissez l'adresse du serveur (`serveur.exemple.org`, `192.168.1.10:8443` ou `wss://…`) et le mot de passe que son administrateur vous a donné, puis cliquez sur **Se connecter**. L'adresse est mémorisée, avec une clé tirée du mot de passe (jamais le mot de passe lui-même). Tant que le serveur n'est pas joignable ou refuse le mot de passe, l'accueil le signale et permet de corriger.
2. Votre **numéro** s'affiche dans **Être aidé** : communiquez-le à la personne qui doit prendre la main.
3. Pour contrôler un autre appareil, saisissez son numéro dans **Aider quelqu'un**, puis cliquez sur **Se connecter**. L'onglet **Ordinateurs** garde les appareils déjà contrôlés.
4. Sur l'appareil distant, la demande s'affiche et doit être acceptée, sauf en mode **sans surveillance** si vous avez fourni le bon mot de passe d'accès.

Les explications de l'interface sont dans les infobulles des icônes « i ».

Pendant la session, le panneau **Discussion et fichiers** (tiroir à droite chez le contrôleur, en haut de la fenêtre chez l'hôte) permet de :

- **discuter** par messages ;
- **envoyer des fichiers** avec *Choisir des fichiers…* ou en les déposant sur la fenêtre. Ils arrivent dans `Téléchargements/Synkeus` (réglage `download_dir`), sous un nom sans risque. Une empreinte SHA-256 vérifie leur intégrité. Chaque côté peut annuler un transfert en cours ;
- **partager le presse-papier** : un texte copié d'un côté pendant la session devient disponible de l'autre. Ce qui était copié avant la session n'est jamais envoyé. La case *Presse-papier partagé* coupe le partage à tout moment.

**Plusieurs contrôleurs** : jusqu'à huit personnes peuvent prendre la main sur le même appareil, chacune après sa propre demande (acceptée, ou mot de passe d'accès sans surveillance). Chacune reçoit une couleur : sa flèche, à son nom, s'affiche sur l'ordinateur contrôlé et chez les autres contrôleurs. (Sur l'ordinateur contrôlé, elle peut rester cachée en accès sans surveillance : c'est le réglage par défaut du service système.) Souris et clavier sont partagés (comme à plusieurs devant un même écran). Le chat et le presse-papier vont à tous ; un fichier envoyé par l'hôte va à tous, celui d'un contrôleur à l'hôte seul. L'hôte voit la liste des contrôleurs, chacun avec son code de sécurité, et peut en déconnecter un seul (×). Il faut une 0.6 sur l'ordinateur contrôlé et sur le serveur ; un contrôleur plus ancien peut rejoindre, mais ne voit pas les curseurs des autres.

`synkeus --hidden` démarre directement dans la zone de notification.

### Mises à jour

À partir de la 1.0.0, l'application cherche une nouvelle version sur votre serveur relais, à la connexion puis toutes les six heures. Un bandeau l'annonce ; **Mettre à jour** la télécharge, l'installe et rouvre SynKeus, sans rien désinstaller :

| Installation | Confirmation demandée |
|---|---|
| Windows (`.msi` ou `.exe`) | Autorisation d'administrateur (UAC) |
| Linux, `.deb` ou `.rpm` | Mot de passe d'administrateur (`pkexec`) |
| Linux, AppImage | Aucune : le fichier est remplacé sur place |
| macOS | Aucune le plus souvent, mais les autorisations *Enregistrement de l'écran* et *Accessibilité* sont à redonner, faute de signature Apple |
| Android | Celle d'Android |

Le service système peut aussi installer seul les nouvelles versions, quand aucune session n'est en cours : *Installer les mises à jour sans demander*, dans l'onglet **Réglages** (Windows et Linux, désactivé au départ).

**Proposer une version** : avec l'image Docker, mettez le conteneur à jour, elle contient les applications. Sans Docker, déposez les paquets dans `mises-a-jour/`, dans le dossier de données du serveur. Le catalogue `version.json` est signé avec une clé qui reste sur l'ordinateur du mainteneur ; les applications n'acceptent que cette signature, et seulement une version plus récente que la leur. Avec les paquets d'une version officielle, copiez donc aussi son `version.json`. Si vous compilez SynKeus vous-même, créez votre clé (`cargo run -p synkeus-update -- cle <fichier>`), inscrivez la clé publique affichée dans [`crates/update/cle-publique.txt`](crates/update/cle-publique.txt) avant de compiler, puis publiez avec [`deploy/publier-mise-a-jour.sh`](deploy/publier-mise-a-jour.sh).

### Code de sécurité

Les deux appareils négocient leurs clés de chiffrement pendant la demande, et chacun affiche le même **code de sécurité** à six chiffres : dans la demande à accepter, dans l'attente du demandeur, puis dans la barre de la session (🔒). Comparez-le de vive voix : s'il diffère, quelqu'un s'est placé au milieu (par exemple un serveur compromis), refusez.

### Service

L'onglet **Réglages** propose, sous **Service**, deux modes indépendants :

- **Service de session** (*Installer*) : SynKeus démarre, caché dans la zone de notification, à chaque ouverture de votre session. Aucun droit d'administration n'est nécessaire. Sous Linux, c'est une entrée de démarrage automatique (`~/.config/autostart/synkeus.desktop`) ; sous Windows, la clé `Run` de l'utilisateur ; sous macOS, un agent launchd de l'utilisateur.
- **Service système** (*Installer*, droits d'administrateur) : pour atteindre l'ordinateur même quand personne n'a ouvert de session, écran de connexion compris. Un superviseur démarre avec la machine et lance, dans la session graphique active, un agent sans fenêtre. Cet agent a **son propre numéro** (affiché sur l'accueil, sous celui de l'application) et n'accepte que l'accès sans surveillance, avec le mot de passe défini sur cet appareil : choisissez-en un avant l'installation. L'installation reprend aussi l'adresse du serveur et son certificat. Comme le service lance Synkeus avec les droits d'administrateur, il refuse un exécutable modifiable sans ces droits : installez Synkeus avec le paquet `.deb` ou `.rpm` (Linux, pas l'AppImage), avec l'installateur (Windows, dans Program Files) ou dans le dossier *Applications* (macOS).
  - **Linux** : unité systemd `synkeus.service` (root), configuration dans `/var/lib/synkeus`. La capture ne fonctionne que sous X11 (écran de connexion X11 compris) ; une session Wayland est signalée dans les réglages.
  - **Windows** : service `Synkeus` (compte SYSTEM), configuration dans `C:\ProgramData\Synkeus`. L'agent suit le bureau actif : bureau de l'utilisateur, écran de connexion, invites UAC. Il permet aussi d'envoyer Ctrl+Alt+Suppr. L'installateur l'arrête puis le relance lors d'une mise à jour, et le retire avec l'application.
  - **macOS** : agent launchd système (`/Library/LaunchAgents/org.synkeus.agent.plist`), actif aussitôt dans la session ouverte, puis à chaque ouverture de session et dans la fenêtre de connexion. Si plusieurs personnes ont une session ouverte, l'agent de la session affichée répond. Les autorisations *Enregistrement de l'écran* et *Accessibilité* restent nécessaires. Désinstallez le service depuis l'application avant de la supprimer.

L'exécutable peut aussi être piloté en ligne de commande par un administrateur : `synkeus --install-system-service <réglages.json>`, `synkeus --uninstall-system-service`.

Les réglages sont dans `~/.config/synkeus/config.toml` (Linux), `%APPDATA%\Synkeus\Synkeus\config\config.toml` (Windows) ou `~/Library/Application Support/org.Synkeus.Synkeus/config.toml` (macOS). Le dossier peut être changé avec la variable `SYNKEUS_CONFIG_DIR`.

### Particularités selon le système

- **macOS** : pour être contrôlé, SynKeus a besoin de deux autorisations, *Enregistrement de l'écran* et *Accessibilité* ; l'onglet **Réglages** montre celles qui manquent et ouvre la bonne page. L'application n'étant pas signée par un éditeur reconnu, macOS les redemande après une mise à jour : retirez alors SynKeus de la liste (−), puis ajoutez-le de nouveau. Depuis macOS 15, le système demande en plus, à la première prise en main puis de temps en temps, si SynKeus peut accéder directement à l'écran : choisissez *Autoriser* (l'image continue d'arriver, le contrôleur peut donc répondre à distance).
- **Raccourcis entre Mac et PC** : depuis un Mac, Commande devient Ctrl sur un PC (⌘C copie) ; depuis un PC, Ctrl (gauche) devient Commande sur un Mac, et la touche Windows devient Ctrl. Option sert à écrire les caractères du Mac (@, {, €…) et devient Alt avec les autres touches.
- **Linux, Wayland** : la capture passe par le portail du bureau, qui demande une autorisation. Le contrôle sans surveillance est donc limité. Sous X11, tout fonctionne directement.
- **Windows** : les fenêtres lancées en administrateur, les demandes d'autorisation (UAC), l'écran de verrouillage et Ctrl+Alt+Suppr demandent le service système. Sans lui, l'image se fige pendant une demande d'autorisation, puis reprend.
- **Android, être contrôlé** : le partage de l'écran s'accepte sur l'appareil au début de chaque session, ou d'avance dans l'onglet **Réglages**. Pour toucher l'écran et écrire, activez « SynKeus : contrôle à distance » dans les réglages d'accessibilité d'Android ; sans lui, on ne fait que voir. Une application installée hors du Play Store y est d'abord bloquée (« paramètre restreint ») : ouvrez *Infos sur l'application* → ⋮ → *Autoriser les paramètres restreints*. Avant Android 13, le texte ne s'écrit que dans les champs ordinaires. Les écrans protégés (banque, mots de passe) restent noirs.
- **Android, prendre la main** : Retour cache l'application sans couper la session. Fermée depuis la liste des applications récentes, ou longtemps cachée, elle n'est plus joignable.
- **Vidéo** : le contrôleur annonce s'il sait décoder le H.264. Sous Linux, WebKitGTK s'appuie sur GStreamer : sans greffon H.264 (`gstreamer1.0-libav` ou `gstreamer1.0-plugins-bad` avec OpenH264), l'hôte envoie du JPEG.

## Sécurité

- Tout passe par TLS 1.2/1.3, avec un échange de clés hybride post-quantique quand les deux côtés le prennent en charge. Les adresses `ws://` et `http://` sont refusées par le client.
- Chaque appareil possède une clé secrète aléatoire. Le serveur n'en garde que l'empreinte SHA-256, pour lui redonner toujours le même numéro.
- **Chiffrement de bout en bout** : pendant la demande, les deux appareils échangent des clés X25519, avec engagement préalable du demandeur pour qu'un serveur malveillant ne puisse pas forger le même code de sécurité des deux côtés. Ensuite, messages, frappes, images, fichiers et presse-papier sont chiffrés avec ChaCha20-Poly1305 (une clé par sens, compteurs anti-rejeu). Le serveur ne voit que le type des messages binaires, qui lui sert à les acheminer. Un message altéré met fin à la session.
- L'ordinateur contrôlé n'ouvre une session que s'il l'a lui-même acceptée (par la personne, ou par le mot de passe d'accès), quoi qu'annonce le serveur. Si un mot de passe d'accès a été saisi et que la réponse ne le demande pas, la demande est annulée.
- **Sans mot de passe d'accès, la protection contre un serveur malveillant repose sur la comparaison du code de sécurité** : faites-la à chaque fois.
- **Client web** : son code est fourni par le serveur. Il protège d'un serveur qui écoute, pas d'un serveur modifié qui enverrait un autre code. Si vous ne faites pas confiance au serveur, utilisez l'application.
- Le mot de passe sans surveillance **ne circule jamais**, pas même chiffré : il authentifie l'échange de clés par SPAKE2, à partir de l'empreinte Argon2 que l'hôte conserve. Ni le serveur ni un intermédiaire ne peuvent le tester hors ligne : chaque essai demande une connexion, et après 5 échecs en 10 minutes l'accès sans surveillance est suspendu.
- Le serveur n'enregistre les mots de passe (clients et administration) que sous forme d'empreintes Argon2id. Ceux passés en clair par une option ou une variable d'environnement ne sont pas enregistrés par lui, mais restent lisibles là où ils sont définis : donnez-y plutôt l'empreinte.
- Le serveur limite le rythme des demandes et ralentit les essais de mot de passe serveur. Une demande sans réponse expire au bout de 45 s.
- Les fichiers reçus ne peuvent pas sortir de leur dossier : chemins, caractères interdits et noms réservés de Windows sont neutralisés, et un fichier existant n'est jamais écrasé. Les images de l'écran peuvent être abandonnées si le réseau sature ; les morceaux de fichier, jamais (le serveur ralentit l'expéditeur).
- Le serveur connaît en revanche les numéros des appareils, les heures et les volumes des sessions.
- Le service système conserve sa configuration (clé de l'appareil, empreinte du mot de passe) dans un dossier réservé à root ou aux administrateurs. Sous macOS, l'agent tourne sous l'identité de l'utilisateur connecté : cette configuration y est lisible par les utilisateurs locaux.
- L'application n'enregistre pas le mot de passe du serveur, mais une clé Argon2id qui en est tirée avec un sel propre à ce serveur ; le serveur ne garde que l'empreinte SHA-256 de cette clé. Le fichier du client ne révèle donc pas le mot de passe, et celui du serveur ne permet pas de se connecter. La clé suffit en revanche pour se connecter à ce serveur : le fichier de configuration du client reste à protéger. Il n'est lisible que par son propriétaire (Linux et macOS).

## Tests

```bash
cargo test --workspace
```

Test de bout en bout avec deux clients (hôte et contrôleur) : chiffrement et code de sécurité, demande, image, souris et clavier, chat, fichiers dans les deux sens, annulation d'un transfert. Avec `SYNKEUS_E2E_H264=1`, le contrôleur demande la vidéo H.264, que le test décode et dont il réclame une image clé. De préférence sur un écran virtuel, pour ne pas déplacer votre souris :

```bash
cargo run -p synkeus-server -- --listen 127.0.0.1:18443 --data-dir /tmp/synkeus-test &
Xvfb :99 & DISPLAY=:99 xterm &
DISPLAY=:99 cargo run -p synkeus-core --example e2e -- localhost:18443 prompt /tmp/ecran.jpg "echo bonjour"
DISPLAY=:99 SYNKEUS_E2E_H264=1 cargo run -p synkeus-core --example e2e -- localhost:18443 unattended
```

Plusieurs contrôleurs (un hôte, un contrôleur en H.264 et un autre en JPEG : couleurs, curseurs des autres, chat à trois, fichiers, départ de l'un sans couper l'autre) :

```bash
DISPLAY=:99 cargo run -p synkeus-core --example multi -- localhost:18443
```

Le crate d'intégration au système se vérifie aussi pour les autres plateformes :

```bash
rustup target add x86_64-pc-windows-gnu aarch64-apple-darwin
cargo clippy -p synkeus-system --target x86_64-pc-windows-gnu
cargo clippy -p synkeus-system --target aarch64-apple-darwin
```

## Licence

[GNU AGPL v3 ou ultérieure](LICENSE) : toute version modifiée mise à disposition, y compris via un réseau, doit publier son code source.

---

Assisté par IA.
