# Getting started

[Français](guide.md) · **English**

Three steps: [install the server](#1-install-the-server), [install a client](#2-install-a-client-linux) on each computer, then [configure it](#3-configure-the-client).

> The application and the installation script are in French only for now. This guide gives each French label with its translation.

## 1. Install the server

The server puts the computers in touch with each other. You need just one, on a machine that all the others can reach: a rented server, or a machine at home. That machine needs [Docker](https://docs.docker.com/engine/install/), and its **port 8443 (TCP)** open, at your hosting provider or on your router.

### Start the server

```bash
docker run -d --name synkeus --restart unless-stopped -p 8443:8443 -v synkeus-data:/data plooum/synkeus-server
```

Then show the first-time setup code:

```bash
docker logs synkeus
```

### Set it up

Open `https://<server address>:8443/` in a browser. It shows a warning about the certificate: this is expected the first time. Enter the code, then answer:

| Question | What to answer |
|---|---|
| *Adresse* (address) | This machine's domain name or IP address, with the port: `synkeus.example.org:8443` |
| *Certificat* (certificate) | *Automatique*, unless you have an HTTPS proxy (*Mon proxy HTTPS s'en charge*) or your own certificate (*J'ai mon certificat*) |
| *Administration* (administration password) | For you only: it opens the dashboard. Empty: generated |
| *Applications* (applications password) | To give to the people who will use SynKeus. Empty: generated |

At the end, **write down what is displayed**: the address to enter in the applications, the generated passwords and the certificate's fingerprint (*empreinte*). The server does not keep the passwords and cannot show them again.

### Administer

The same address then opens the dashboard, with the administration password. It shows the online devices and the sessions, and lets you create one password per person or per group, which you can delete at any time and restore for 30 days (***Rétablir***).

### Afterwards

| To | Do this |
|---|---|
| Update the server | `docker pull plooum/synkeus-server`, `docker rm -f synkeus`, then the `docker run` command above: the data is in the `synkeus-data` volume |
| Redo the setup | `docker exec synkeus /synkeus-server --reset-setup`, then `docker restart synkeus` |
| Read the server's messages | `docker logs synkeus` |
| Restart the server | `docker restart synkeus` |

With Docker Compose and the [`docker-compose.yml`](../deploy/docker-compose.yml) file, updating is one line: `docker compose pull && docker compose up -d`. For a service without Docker (a script does it, Let's Encrypt certificate included) or a manual installation, see the [README](../README.en.md#hosting-the-server).

## 2. Install a client (Linux)

The same application is used to help and to be helped: install it on each computer.

Download the right file from the [releases page](https://github.com/plooum/synkeus/releases/latest), or from your server if it offers them (`https://<your server>:8443/telecharger`), then, in the download folder:

**Debian, Ubuntu, Linux Mint** (`.deb`, `amd64` for most PCs):

```bash
sudo apt install ./Synkeus_*_amd64.deb
```

**Fedora** (`.rpm`):

```bash
sudo dnf install ./Synkeus-*.x86_64.rpm
```

**Other distributions** (`.AppImage`, no installation; it does not support the system service):

```bash
chmod +x Synkeus_*_amd64.AppImage
./Synkeus_*_amd64.AppImage
```

On an ARM64 machine, take the `arm64` or `aarch64` files. Then start **Synkeus** from the applications menu. When your relay server offers a new version, the application shows a banner: one click installs it and your settings are kept. You can also install the new version's file in the same way.

> **X11 or Wayland?** A Linux computer can be controlled without restriction in an X11 session ("Xorg", to select on the login screen when available). Under Wayland, the desktop asks for permission. To control *another* computer, both work.

For Windows and macOS, see [Download](../README.en.md#download).

## 3. Configure the client

### Connect to the server

On first launch, the home screen asks for:

1. ***Adresse du serveur*** (server address): the one displayed at the end of the script, for example `synkeus.example.org:8443` (port 8443 can be omitted).
2. ***Mot de passe du serveur*** (server password): the users' one, not the administration one.

Click ***Se connecter*** (connect). If the certificate is self-signed, compare the fingerprint displayed with the server's, and approve it only if they are identical. Your **number** then appears under ***Être aidé*** (get help). The address is remembered.

### Take control

1. The person you are helping gives you their number (***Être aidé***).
2. Enter it under ***Aider quelqu'un*** (help someone), then click ***Se connecter***.
3. Compare the **security code** (*code de sécurité*) shown on both sides, by voice. If it is identical, the person accepts; otherwise, they refuse.

### Access an unattended computer

On the computer to be controlled, in the ***Réglages*** (settings) tab:

1. Under ***Accès à cet appareil*** (access to this device), choose ***Sans surveillance*** (unattended), enter an **access password** (at least 8 characters), then click ***Enregistrer le mode d'accès*** (save the access mode).
2. Under ***Service***, install one of these:
   - ***Service de session*** (session service): SynKeus starts with your session, without administrator rights;
   - ***Service système*** (system service): the computer can be reached as soon as it is on, even before anyone logs in. It has its own number, shown on the home screen. It requires administrator rights and, on Linux, a `.deb` or `.rpm` installation and X11; on macOS, the application must be in the *Applications* folder.

To connect to it, open ***Mot de passe d'accès*** (access password) below the number, in ***Aider quelqu'un***, and enter that password.

### Other useful settings

- ***Nom de cet appareil*** (name of this device): what the other person sees.
- ***Cacher les curseurs colorés*** (hide the coloured cursors): when someone connects with the access password, their coloured arrow does not appear on the screen of the controlled computer. One setting for the application (arrows shown by default), another for the system service (hidden by default).
- ***Rester actif après la fermeture*** (stay active after closing): the window closes, SynKeus stays in the notification area.
- ***Ordinateurs*** (computers) tab: the computers you have already controlled, which you can name and sort into groups.

## Troubleshooting

| Symptom | What to check |
|---|---|
| Server unreachable | The address and port; port 8443 open at the hosting provider, on the router and in the firewall; `sudo systemctl status synkeus-server` |
| *Mot de passe du serveur refusé* (server password refused) | It is the users' password, and it has not been deleted in the dashboard |
| Let's Encrypt fails | The domain name points to this server, and port 80 is open |
| The certificate's fingerprint has changed | If you did not change the server's certificate, do not connect |
| Remote Linux screen black or missing | Wayland session: open an X11 session |
| Remote Mac: only the wallpaper is visible, or the mouse does not respond | The macOS permissions, in the Mac's ***Réglages*** tab; after an update, remove SynKeus from the list and add it again |
| Remote Windows: the image freezes on a permission prompt, or Ctrl+Alt+Del is refused | Install the ***Service système*** (system service) on that computer |
