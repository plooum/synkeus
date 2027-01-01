# Guide de démarrage

**Français** · [English](guide.en.md)

Trois étapes : [installer le serveur](#1-installer-le-serveur), [installer un client](#2-installer-un-client-linux) sur chaque ordinateur, puis [le configurer](#3-configurer-le-client).

## 1. Installer le serveur

Le serveur met les ordinateurs en relation. Il en faut un seul, sur une machine que tous les autres peuvent joindre : serveur loué, ou machine chez vous. Il faut [Docker](https://docs.docker.com/engine/install/) sur cette machine, et son **port 8443 (TCP)** ouvert, chez l'hébergeur ou sur votre box.

### Lancer le serveur

```bash
docker run -d --name synkeus --restart unless-stopped -p 8443:8443 -v synkeus-data:/data plooum/synkeus-server
```

Puis affichez le code de première configuration :

```bash
docker logs synkeus
```

### Le configurer

Ouvrez `https://<adresse du serveur>:8443/` dans un navigateur. Un avertissement sur le certificat s'affiche : c'est normal la première fois. Saisissez le code, puis répondez :

| Question | Que répondre |
|---|---|
| Adresse | Le nom de domaine ou l'adresse IP de cette machine, avec le port : `synkeus.exemple.org:8443` |
| Certificat | « Automatique », sauf si vous avez un proxy HTTPS ou votre propre certificat |
| Mot de passe d'administration | Pour vous seul : il ouvre le tableau de bord. Vide : généré |
| Mot de passe des applications | À donner aux personnes qui utiliseront SynKeus. Vide : généré |

À la fin, **notez ce qui s'affiche** : l'adresse à saisir dans les applications, les mots de passe générés et l'empreinte du certificat. Le serveur ne garde pas les mots de passe et ne pourra pas les réafficher.

### Administrer

La même adresse ouvre ensuite le tableau de bord, avec le mot de passe d'administration. Il montre les appareils en ligne et les sessions, et permet de créer un mot de passe par personne ou par groupe, supprimable à tout moment et récupérable pendant 30 jours.

### Ensuite

| Pour | Faire |
|---|---|
| Mettre à jour le serveur | `docker pull plooum/synkeus-server`, `docker rm -f synkeus`, puis la commande `docker run` ci-dessus : les données sont dans le volume `synkeus-data` |
| Refaire la configuration | `docker exec synkeus /synkeus-server --reset-setup`, puis `docker restart synkeus` |
| Voir les messages du serveur | `docker logs synkeus` |
| Redémarrer le serveur | `docker restart synkeus` |

Avec Docker Compose et le fichier [`docker-compose.yml`](../deploy/docker-compose.yml), la mise à jour tient en une ligne : `docker compose pull && docker compose up -d`. Pour un service sans Docker (un script s'en charge, certificat Let's Encrypt compris) ou une installation à la main, voir le [README](../README.md#héberger-le-serveur).

## 2. Installer un client (Linux)

L'application est la même pour aider et pour être aidé : installez-la sur chaque ordinateur.

Téléchargez le fichier qui convient sur la [page des versions](https://github.com/plooum/synkeus/releases/latest), ou sur votre serveur s'il les propose (`https://<votre serveur>:8443/telecharger`), puis, dans le dossier du téléchargement :

**Debian, Ubuntu, Linux Mint** (`.deb`, `amd64` pour la plupart des PC) :

```bash
sudo apt install ./Synkeus_*_amd64.deb
```

**Fedora** (`.rpm`) :

```bash
sudo dnf install ./Synkeus-*.x86_64.rpm
```

**Autres distributions** (`.AppImage`, sans installation ; elle ne permet pas le service système) :

```bash
chmod +x Synkeus_*_amd64.AppImage
./Synkeus_*_amd64.AppImage
```

Sur une machine ARM64, prenez les fichiers `arm64` ou `aarch64`. Lancez ensuite **Synkeus** depuis le menu des applications. Les versions suivantes s'installent depuis l'application : voir [Mises à jour](../README.md#mises-à-jour).

> **X11 ou Wayland ?** Un ordinateur Linux se laisse contrôler sans restriction dans une session X11 (« Xorg », à choisir sur l'écran de connexion quand elle est proposée). Sous Wayland, le bureau demande une autorisation. Pour contrôler un *autre* ordinateur, les deux conviennent.

Sous Windows et macOS, voir [Télécharger](../README.md#télécharger).

## 3. Configurer le client

### Se connecter au serveur

Au premier lancement, l'accueil demande :

1. **Adresse du serveur** : celle affichée à la fin du script, par exemple `synkeus.exemple.org:8443` (le port 8443 peut être omis).
2. **Mot de passe du serveur** : celui des utilisateurs, pas celui d'administration.

Cliquez sur **Se connecter**. Si le certificat est auto-signé, comparez l'empreinte affichée avec celle du serveur, et n'approuvez que si elles sont identiques. Votre **numéro** apparaît alors sous **Être aidé**. L'adresse est retenue pour la suite.

### Prendre la main

1. La personne à aider vous donne son numéro (**Être aidé**).
2. Saisissez-le sous **Aider quelqu'un**, puis **Se connecter**.
3. Comparez de vive voix le **code de sécurité** affiché des deux côtés. S'il est identique, la personne accepte ; sinon, elle refuse.

### Accéder à un ordinateur sans personne devant

Sur l'ordinateur à contrôler, onglet **Réglages** :

1. Sous **Accès à cet appareil**, choisissez **Sans surveillance**, saisissez un **mot de passe d'accès** (8 caractères au moins), puis **Enregistrer le mode d'accès**.
2. Sous **Service**, installez au choix :
   - **Service de session** : SynKeus démarre avec votre session, sans droits d'administrateur ;
   - **Service système** : l'ordinateur est joignable dès l'allumage, avant même l'ouverture de session. Il a son propre numéro, affiché sur l'accueil. Il demande les droits d'administrateur et, sous Linux, une installation `.deb` ou `.rpm` et X11 ; sous macOS, l'application doit être dans le dossier *Applications*.

Pour s'y connecter, ouvrez **Mot de passe d'accès** sous le numéro, dans **Aider quelqu'un**, et saisissez ce mot de passe.

### Autres réglages utiles

- **Nom de cet appareil** : ce que voit l'autre personne.
- **Cacher les curseurs colorés** : quand quelqu'un entre avec le mot de passe d'accès, sa flèche colorée n'apparaît pas sur l'écran de l'ordinateur contrôlé. Un réglage pour l'application (flèches montrées par défaut), un autre pour le service système (cachées par défaut).
- **Rester actif après la fermeture** : la fenêtre se ferme, SynKeus reste dans la zone de notification.
- Onglet **Ordinateurs** : les ordinateurs déjà contrôlés, à nommer et à ranger en groupes.

## En cas de problème

| Symptôme | À vérifier |
|---|---|
| Serveur injoignable | L'adresse et le port ; le port 8443 ouvert chez l'hébergeur, sur la box et dans le pare-feu ; `sudo systemctl status synkeus-server` |
| « Mot de passe du serveur refusé » | C'est bien celui des utilisateurs, et il n'a pas été supprimé dans le tableau de bord |
| Let's Encrypt échoue | Le nom de domaine désigne ce serveur, et le port 80 est ouvert |
| L'empreinte du certificat a changé | Si vous n'avez pas changé le certificat du serveur, ne vous connectez pas |
| Écran distant noir ou absent sous Linux | Session Wayland : ouvrez une session X11 |
| Mac distant : seul le fond d'écran est visible, ou la souris ne répond pas | Les autorisations de macOS, dans l'onglet **Réglages** du Mac ; après une mise à jour, retirez SynKeus de la liste et ajoutez-le de nouveau |
| Windows distant : l'image se fige sur une demande d'autorisation, ou Ctrl+Alt+Suppr est refusé | Installez le **service système** sur cet ordinateur |
