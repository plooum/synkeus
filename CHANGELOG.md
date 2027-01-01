# Journal des versions

## 1.0.4 — 2027-01-01

Compatible avec les 0.3.x à 1.0.3 (même protocole) : clients et serveur peuvent être mis à jour séparément. Les applications sont identiques à la 1.0.2, seul le serveur change.

- **Un mot de passe de client ne se supprime plus par erreur** : un double-clic sur « Supprimer » suffisait à l'effacer. Le tableau de bord ouvre maintenant une fenêtre qui nomme le mot de passe, et dont le bouton ne répond qu'après une seconde.
- **Mot de passe supprimé récupérable pendant 30 jours** : bouton « Rétablir » dans le tableau de bord. Les appareils qui l'avaient enregistré n'ont rien à ressaisir.
- **Journal des mots de passe** : chaque création, suppression et rétablissement est noté avec sa date et l'adresse de l'administrateur dans `mots-de-passe.journal`, à côté des données. Il est conservé quand le conteneur est remplacé.
- Des mots de passe réunis depuis une sauvegarde fonctionnent tous : un seul était accepté quand leurs sels différaient.

## 1.0.3 — 2027-01-01

Compatible avec les 0.3.x à 1.0.2 (même protocole) : clients et serveur peuvent être mis à jour séparément. Les applications sont identiques à la 1.0.2, seul le serveur change.

- **Serveur affiché dans un autre site** : le réglage `frame_origins` (`--frame-origins`, `SYNKEUS_FRAME_ORIGINS`) donne les sites autorisés à afficher les pages du serveur dans un cadre, par exemple un portail. Aucun par défaut, comme avant. Mettez le serveur à jour avant d'ajouter ce réglage : les versions précédentes ne le connaissent pas et refuseraient de démarrer.

## 1.0.2 — 2027-01-01

Compatible avec les 0.3.x à 1.0.1 (même protocole) : clients et serveur peuvent être mis à jour séparément.

- **Fenêtre « À propos »** : le numéro de la version installée, l'auteur et la licence, par le nom SynKeus en haut à gauche ou par les Réglages.

## 1.0.1 — 2026-12-30

Compatible avec les 0.3.x à 1.0.0 (même protocole) : clients et serveur peuvent être mis à jour séparément. Les applications sont identiques à la 1.0.0, seul le serveur change.

- **Applications incluses dans l'image Docker** : la page de téléchargement et les mises à jour proposent aussitôt les applications de la même version, sans rien déposer ni passer par GitHub. Mettre à jour le conteneur suffit. L'image pèse environ 270 Mo.
- Une version plus récente déposée dans `mises-a-jour/` passe devant celle de l'image, et un dépôt plus ancien ne la cache pas.
- Le catalogue signé `version.json` accompagne les paquets de chaque version sur GitHub : un serveur installé sans Docker peut proposer les applications en les copiant avec lui.

## 1.0.0 — 2026-12-30

Pour profiter des mises à jour, installez cette version à la main une dernière fois, et mettez aussi le serveur à jour.

**Android** (10 ou plus, APK à installer soi-même)

- **Prendre la main depuis un téléphone ou une tablette** : le doigt déplace le curseur comme sur un pavé tactile (toucher : clic, deux doigts : clic droit ou défilement, appui long : glisser-déposer, pincer : zoom). Barre de touches (Échap, Tab, Ctrl, Alt, flèches) et clavier du téléphone.
- **Se faire aider sur un téléphone** : écran, gestes, texte, boutons Retour, Accueil et Applis récentes. Android demande d'accepter le partage de l'écran à chaque fois, et le contrôle demande d'activer le service d'accessibilité de SynKeus.
- Discussion, fichiers (reçus dans *Téléchargements/SynKeus*) et presse-papier dans les deux sens.

**Tous les systèmes**

- **Mises à jour depuis l'application** : quand votre serveur relais propose une nouvelle version, un bandeau l'annonce ; un clic la télécharge, l'installe et rouvre SynKeus. Réglages, numéro et service système sont conservés. Chaque version est signée, et l'application refuse un paquet altéré ou plus ancien, même venu de votre serveur.
- **Ordinateurs sans surveillance** (Windows, Linux) : en option, le service système installe lui-même les mises à jour quand aucune session n'est en cours.
- **Curseurs colorés facultatifs** en accès sans surveillance : la flèche et le nom d'un contrôleur entré avec le mot de passe d'accès peuvent rester cachés sur l'ordinateur contrôlé. Le service système les cache par défaut (y compris après une mise à jour), l'application les montre. À régler dans l'onglet Réglages, séparément pour l'application et pour le service.
- **Majuscules et Verr. Maj sur un ordinateur Linux contrôlé** (X11) : majuscules, chiffres et signes passent par leur vraie touche. Des programmes les ignoraient, comme la fenêtre d'une machine virtuelle. Le caractère est aussi le bon quand Verr. Maj n'est enclenchée que d'un côté.
- **Accents composés** : « ^ » puis « e » donne « ê », de même pour le tréma, le tilde… Seule la lettre nue arrivait. Dans l'application et le client web.
- **Touches spéciales** : Maj+Alt (pris pour la touche Windows) et Maj+Tab (perdu) depuis un ordinateur Linux, touche Menu vers un ordinateur Linux, Maj qui pouvait rester enfoncée depuis Chrome.
- **Verr. Maj vers Windows et macOS** : les majuscules passent par leur vraie touche, comme sous Linux, pour les programmes qui lisent les touches et non le texte.

**Serveur**

- **Page de téléchargement** (`/telecharger`) : après un mot de passe de client, vos proches y trouvent l'application adaptée à leur appareil et l'adresse à saisir. Lien à copier depuis le tableau de bord.
- **Image Docker prête à l'emploi**, pour x86_64 et ARM64 : une commande pour l'installer, une pour la mettre à jour.
- **Première configuration dans le navigateur** : la page demande l'adresse, le certificat et les mots de passe, protégée par un code affiché dans les messages du serveur. Avec `--setup`, déjà activé dans l'image ; `--reset-setup` la propose de nouveau.
- **Adresse saisie sans `https://`** : le navigateur est renvoyé vers la bonne page au lieu d'une erreur.
- Le script d'installation accepte une archive déjà téléchargée, et fonctionne quand `/tmp` interdit l'exécution.

## 0.10.0 — 2026-12-26

Compatible avec les 0.3.x à 0.9.0 (même protocole) : clients et serveur peuvent être mis à jour séparément. Mettez à jour le serveur pour profiter du clavier amélioré dans le client web.

**Windows et macOS**

- **Souris et clavier refaits** avec les fonctions du système : pointeur juste sur plusieurs écrans et avec un affichage agrandi (125 %, 150 %…), accents et caractères AltGr (@, {, €…) quelle que soit la disposition du clavier distant, touche tenue enfoncée répétée (effacer, flèches).
- **Raccourcis entre Mac et PC** : Commande devient Ctrl sur un PC, Ctrl devient Commande sur un Mac.
- **L'écran distant revient tout seul** après une demande d'autorisation (UAC), un verrouillage ou une mise en veille ; la capture s'arrêtait définitivement.

**Windows**

- **Ctrl+Alt+Suppr** : un bouton de l'application et du client web l'envoie à l'ordinateur contrôlé, si le service système y est installé.
- **Les installateurs s'occupent du service système** : arrêté puis relancé lors d'une mise à jour, retiré avec l'application.
- Les flèches des contrôleurs s'affichent aussi avec le service système, et sur tous les écrans.
- Relancer SynKeus montre la fenêtre déjà ouverte, au lieu d'ouvrir une seconde application qui prenait le numéro de la première.

**macOS**

- **Curseur de l'ordinateur distant et flèches des contrôleurs**, comme sous Linux et Windows.
- **Frappe au clavier** : elle pouvait fermer l'application sur le Mac contrôlé.
- **Autorisations** : l'onglet Réglages montre celles qui manquent et ouvre la bonne page de Réglages Système.
- **Service système** : actif dès l'installation, il publie son état, reçoit les fichiers (dans les Téléchargements de la personne connectée) et suit la session affichée quand plusieurs sont ouvertes.
- **SynKeus s'ouvre aussi quand son service système tourne** : macOS le croyait déjà lancé et n'affichait rien.
- L'icône du Dock rouvre la fenêtre cachée ; l'application reste joignable quand sa fenêtre est cachée.

## 0.9.0 — 2026-12-24

Compatible avec les 0.3.x à 0.8.2 (même protocole) : clients et serveur peuvent être mis à jour séparément. Les versions précédentes ne sont plus proposées au téléchargement.

- **Installation guidée du serveur** : sous Linux, `deploy/installer-serveur.sh` pose quelques questions (adresse, port, certificat, mots de passe) et installe le serveur : certificat Let's Encrypt renouvelé automatiquement ou auto-signé, service systemd, pare-feu.
- Le module WebAssembly du client web ne contient plus les chemins de la machine qui l'a construit.

## 0.8.2 — 2026-12-24

Compatible avec les 0.3.x à 0.8.1 (même protocole) : clients et serveur peuvent être mis à jour séparément.

- **Notifications lisibles** : les messages en bas à droite de l'application (« Service système installé. », « Numéro copié. »…) s'affichaient en petit texte italique cerclé, sans fond, par-dessus l'interface.

## 0.8.1 — 2026-12-23

Compatible avec les 0.3.x à 0.8.0 (même protocole) : clients et serveur peuvent être mis à jour séparément.

**Correctifs de sécurité : mettez à jour toutes les applications.** Jusqu'à la 0.8.0, un serveur relais malveillant ou compromis pouvait contourner le chiffrement de bout en bout.

- **Une session ne démarre plus sans votre accord** : l'ordinateur contrôlé l'ouvrait dès que le serveur l'annonçait. Un serveur malveillant pouvait ainsi voir son écran et le commander, sans acceptation ni mot de passe, service système compris.
- **Mot de passe d'accès saisi : plus de repli sans lui** : si la réponse ne demandait pas le mot de passe, la demande continuait sans authentification, et le serveur pouvait se faire passer pour l'ordinateur distant. Elle est désormais annulée. Laissez le champ vide pour demander l'accord de la personne.

## 0.8.0 — 2026-12-23

Compatible avec les 0.3.x à 0.7.x (même protocole). **Mettez à jour le serveur avant les applications**, après avoir noté ses mots de passe (premier point).

- **Plus aucun mot de passe en clair sur le serveur** : `password` et `admin_password` s'enregistrent sous forme d'empreinte Argon2id dans `synkeus-server.toml`. Ceux qui y sont en clair sont remplacés par leur empreinte au démarrage si le serveur peut écrire le fichier, sinon par `synkeus-server --hash-config` (lancé par le script de mise à jour) ; le reste du fichier ne change pas. `synkeus-server --hash-password` calcule une empreinte, par exemple pour une variable `SYNKEUS_*`. Les mots de passe eux-mêmes ne changent pas. **Notez-les avant la mise à jour** : ils ne pourront plus être relus. Pour revenir à la 0.7.0 ou avant, qui ne connaît pas ces empreintes, il faut les saisir de nouveau dans le fichier.
- **Ni sur les ordinateurs des clients** : l'application n'enregistre plus le mot de passe du serveur, mais une clé qui en est tirée (Argon2id), propre à ce serveur, et n'envoie plus qu'elle ensuite. Un mot de passe déjà enregistré en clair est remplacé par cette clé à la première connexion à un serveur à jour. Avec un serveur plus ancien, un mot de passe nouvellement saisi n'est pas enregistré : il est redemandé à chaque lancement. Le mot de passe n'est plus affiché dans les réglages (champ vide : inchangé) et doit être saisi de nouveau si l'adresse du serveur change. Pour un service système déjà installé sous macOS, réinstallez-le : il ne peut pas modifier sa configuration.
- **Mots de passe des clients mieux protégés** : l'empreinte SHA-256 salée de la 0.7.0 devient une empreinte Argon2id, bien plus lente à attaquer. Chacune est convertie à la prochaine connexion d'un client avec ce mot de passe. `mots-de-passe.json` n'est plus lisible que par le compte du serveur.

## 0.7.0 — 2026-12-23

Compatible avec les 0.3.x à 0.6.x (même protocole) : clients et serveur peuvent être mis à jour séparément. **Avant de mettre à jour un serveur**, lisez le premier point : sa configuration peut demander une modification.

- **Tableau de bord réservé à l'administrateur** : il ne s'ouvre plus qu'avec `admin_password`, qui ne reprend plus par défaut le mot de passe des clients (`password`). Un client ne peut donc plus voir les autres appareils. Sans `admin_password`, le tableau de bord est désactivé ; le serveur refuse de démarrer si `admin_password` est égal à `password`. Le mot de passe d'administration ne permet pas de connecter un client.
- **Un mot de passe par client ou par groupe de clients** : le tableau de bord crée des mots de passe nommés (« Famille Martin », « Bureau »…), choisis ou générés, montrés une seule fois ; le serveur n'en garde qu'une empreinte salée (`mots-de-passe.json` dans le dossier des données). Il affiche leur dernière utilisation, les appareils en ligne avec chacun, et le mot de passe utilisé par chaque appareil. Supprimer un mot de passe déconnecte ces appareils. `password` reste accepté à côté.
- **Nouvelle interface de l'application, plus simple** : l'accueil présente deux grands choix, « Être aidé » (votre numéro, à donner) et « Aider quelqu'un » (le numéro à saisir) ; le carnet d'adresses et les réglages passent dans les onglets « Ordinateurs » et « Réglages ». Les demandes restent à accepter par défaut. Tant que le serveur n'est pas configuré, injoignable ou refuse le mot de passe, l'accueil le signale et permet d'y saisir directement l'adresse et le mot de passe. Les explications sont rangées dans des infobulles (icônes « i »).
- **Nouvelle apparence et nouveau nom affiché** : palette « Encre et sable » (bleu nuit et sable), icône à deux écrans côte à côte portant les lettres S et K, nom écrit « SynKeus ». Le tableau de bord et le client web du serveur prennent la même apparence. Les noms de programme, de service et de dossiers ne changent pas.

## 0.6.2 — 2026-12-22

Compatible avec les 0.3.x à 0.6.1 (même protocole). Seule l'application de bureau change : le serveur 0.6.2 est identique au 0.6.0.

- **Pointeur au bon endroit sur un écran Linux mis à l'échelle** : sur un ordinateur sous Linux (X11) dont l'affichage est agrandi (par exemple à 200 % sur un écran haute densité), le pointeur de celui qui prend la main arrivait à mi-chemin de l'endroit visé, et le curseur de l'ordinateur n'était pas montré au bon endroit. Les positions des écrans sont maintenant lues en pixels réels.

## 0.6.1 — 2026-12-22

Compatible avec les 0.3.x à 0.6.0 (même protocole). Seule l'application de bureau change : le serveur 0.6.1 est identique au 0.6.0.

- **Le nom de chaque contrôleur sous sa flèche, sur l'ordinateur contrôlé** : la personne assise devant voit qui pointe où (seule la couleur les distinguait). Sous Linux (X11), le nom s'écrit avec la police « fixed » du serveur X (paquet `xfonts-base`, présent presque partout) ; près du bord de l'écran, il passe de l'autre côté de la flèche.

## 0.6.0 — 2026-12-22

Compatible avec les 0.3.x à 0.5.x (même protocole) : clients et serveur peuvent être mis à jour séparément. Plusieurs contrôleurs demandent une 0.6 sur l'ordinateur contrôlé et sur le serveur ; sinon, comme avant, un second contrôleur est refusé (« déjà en session »).

- **Plusieurs contrôleurs** : jusqu'à huit personnes peuvent prendre la main en même temps sur un appareil, chacune avec sa demande et son propre chiffrement de bout en bout (son code de sécurité). Chacune a sa couleur : sa flèche, avec son nom, s'affiche sur l'ordinateur contrôlé et chez les autres contrôleurs (application et client web). Le chat (avec le nom de l'auteur) et le presse-papier vont à tous ; les fichiers de l'hôte vont à tous. L'hôte voit la liste des contrôleurs et peut en déconnecter un seul. Si l'un ne décode pas le H.264, tous reçoivent du JPEG le temps de sa présence.

## 0.5.2 — 2026-12-20

Compatible avec les 0.3.x, 0.4.x et 0.5.x (même protocole). Seule l'application de bureau change : le serveur 0.5.2 est identique au 0.5.0.

- **Le numéro du service système ne change plus** : désinstaller le service effaçait sa clé d'appareil, si bien qu'une réinstallation (pour une mise à jour, par exemple) lui donnait un nouveau numéro. La désinstallation garde désormais cette seule clé (mots de passe et adresse du serveur sont effacés) et la réinstallation retrouve le même numéro. Pour mettre à jour un poste, installez d'abord le paquet 0.5.2, puis désinstallez et réinstallez le service depuis l'application : une désinstallation faite par une version antérieure efface encore la clé.

## 0.5.1 — 2026-12-20

Compatible avec les 0.3.x, 0.4.x et 0.5.0 (même protocole). Seule l'application de bureau change : le serveur 0.5.1 est identique au 0.5.0.

- **Numéro du service système visible** : quand le service système est installé, la carte « Cet appareil » affiche son numéro (celui de l'accès sans surveillance) sous celui de l'application, avec un bouton « Copier » et l'état du service (en attente de connexion, erreur, session en cours). Il n'apparaissait jusque-là qu'en bas de la carte « Service », et seulement une fois le service connecté.

## 0.5.0 — 2026-12-20

Compatible avec les 0.3.x et 0.4.x (même protocole) : clients et serveur peuvent être mis à jour séparément. L'affichage de tous les écrans demande une 0.5 sur l'ordinateur contrôlé ; le zoom, une 0.5 chez celui qui prend la main (ou le client web d'un serveur 0.5).

- **Tous les écrans** : sur un ordinateur à plusieurs écrans, celui qui prend la main voit tout le bureau, chaque écran à sa place (les zones vides en noir), et la souris va sur n'importe lequel. Un écran branché, débranché ou déplacé pendant la session est repris dans les 3 secondes.
- **Zoom** : boutons « − », « Ajusté » et « + » dans l'application et le client web, jusqu'à 4 fois l'écran ajusté (ou 2 fois sa taille réelle si c'est plus). L'écran zoomé défile ; le zoom garde le milieu de la vue en place.

## 0.4.0 — 2026-12-20

Compatible avec les 0.3.x (même protocole) : clients et serveur peuvent être mis à jour séparément. Les noms d'appareils et le client web demandent une 0.4 du serveur ; le nom montré lors d'une demande demande une 0.4 des deux côtés.

- **Nom de l'appareil** : chacun peut nommer son appareil (« PC du salon »). Le nom s'affiche dans la demande de prise en main et pendant la session, à côté du numéro. Il n'est qu'indicatif : seul le code de sécurité prouve à qui l'on parle.
- **Carnet d'adresses** : les ordinateurs dont on prend la main s'ajoutent à une liste « Ordinateurs », avec la date de la dernière connexion. On peut leur donner un nom, les ranger en groupes, les réordonner par glisser-déposer, les rechercher, et s'y connecter d'un clic.
- **Fermer la fenêtre quitte Synkeus** par défaut. L'option « Fermer la fenêtre garde Synkeus actif dans la zone de notification » reste disponible.
- **Tableau de bord du serveur** : à l'adresse du serveur (`https://<serveur>:8443/`), après connexion avec son mot de passe, les appareils en ligne, les demandes et les sessions (qui contrôle qui) en direct. Un mot de passe distinct peut être choisi avec `admin_password`.
- **Client web** : depuis le tableau de bord, « Prendre la main » contrôle un ordinateur depuis le navigateur, sans rien installer, avec le même chiffrement de bout en bout que l'application (WebAssembly). Vidéo H.264 par WebCodecs, souris, clavier, Ctrl+Alt+Suppr, plein écran.

## 0.3.3 — 2026-12-20

Compatible avec les 0.3.x (même protocole) : le serveur n'a pas besoin d'être mis à jour.

- **Curseur du contrôleur sous Linux** : la flèche orange ne s'affichait pas sur certains bureaux (Cinnamon/Linux Mint…). Elle est maintenant dessinée directement en X11, sans fenêtre transparente : elle s'affiche avec ou sans compositeur, y compris quand la session est tenue par le service système. Elle est agrandie sur les écrans très denses.

## 0.3.2 — 2026-12-20

Compatible avec la 0.3.0 et la 0.3.1 (même protocole) : le serveur n'a pas besoin d'être mis à jour.

- **Curseur du contrôleur** : sur l'écran de l'ordinateur contrôlé, une flèche orange montre où pointe celui qui prend la main, et s'éclaire à chacun de ses clics.
  - Linux X11 : elle remplace le curseur habituel, qui revient dès que la personne devant l'écran bouge sa souris.
  - Windows : une flèche plus grande entoure le curseur habituel.
  - macOS : pas encore.

## 0.3.1 — 2026-12-20

Compatible avec la 0.3.0 (même protocole) : clients et serveur peuvent être mis à jour séparément.

- **Image plus nette** : l'écran est transmis à sa taille native, jusqu'à la 4K, au lieu d'être réduit à 1920 pixels de large.
- **Curseur de l'ordinateur distant** (Linux X11 et Windows) : le curseur du contrôleur prend la forme du curseur distant (flèche, texte, main…), et le curseur distant s'affiche sur l'image quand quelqu'un s'en sert là-bas. Il faut une 0.3.1 des deux côtés.
- **Serveur relais statique** (`linux-musl`, x86_64 et ARM64) dans les releases : il fonctionne sur n'importe quel Linux, même ancien.
- Script de mise à jour du serveur : `deploy/mettre-a-jour-serveur.sh`.
- L'unité systemd d'exemple fonctionne aussi avec systemd < 235 (Debian 9…).

## 0.3.0 — 2026-12-20

Le protocole passe en version 2 : mettez à jour le serveur et tous les clients en même temps.

- **Chiffrement de bout en bout** entre les deux appareils (X25519, ChaCha20-Poly1305). Un code de sécurité à six chiffres, identique des deux côtés, permet de vérifier qu'aucun intermédiaire ne s'est glissé dans la connexion.
- Le mot de passe d'accès sans surveillance ne circule plus : il authentifie l'échange de clés (SPAKE2).
- **Vidéo H.264**, avec retour au JPEG si le contrôleur ne sait pas la décoder.
- **Service de session** : démarrage automatique et caché à l'ouverture de session.
- **Service système** (droits d'administrateur) : accès sans surveillance avant l'ouverture de session, écran de connexion compris, avec un numéro propre au service.
  Il n'accepte qu'un Synkeus installé dans un emplacement protégé (paquet .deb ou .rpm, Program Files, Applications).

## 0.2.0 — 2026-12-20

- Discussion intégrée pendant la session.
- Transfert de fichiers dans les deux sens (sélecteur ou glisser-déposer, vérification SHA-256, annulation).
- Presse-papier partagé (texte), désactivable.

## 0.1.0 — 2026-12-20

- Serveur relais auto-hébergé en TLS, numéros attribués par le serveur, mot de passe du serveur facultatif.
- Client de bureau : affichage de l'écran distant, souris et clavier, mode standard et mode sans surveillance, icône dans la zone de notification.
