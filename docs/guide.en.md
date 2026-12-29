# Getting started

[Français](guide.md) · **English**

Three steps: [install the server](#1-install-the-server), [install a client](#2-install-a-client-linux) on each computer, then [configure it](#3-configure-the-client).

> The application and the installation script are in French only for now. This guide gives each French label with its translation.

## 1. Install the server

The server puts the computers in touch with each other. You need just one, on a Linux machine (x86_64 or ARM64) that all the others can reach: a rented server, or a machine at home.

### Before you start

- **Port 8443 (TCP)** open to this machine, at your hosting provider or on your router.
- **With a domain name** (recommended): point it to this machine, and also open **port 80** to get a Let's Encrypt certificate.
- **Without a domain name**: the IP address is enough. Each client will have to approve the server's certificate once.

### Run the script

On the server:

```bash
curl -fsSLO https://raw.githubusercontent.com/plooum/synkeus/main/deploy/installer-serveur.sh
sudo sh installer-serveur.sh
```

It asks these questions; Enter accepts the value shown in brackets, and `o/n` means yes/no:

| Question | What to answer |
|---|---|
| *Comment installer le serveur* (how to install the server) | `1` (system service), unless you prefer a Docker container: `2` |
| *Adresse du serveur* (server address) | The domain name (`synkeus.example.org`), otherwise the IP address |
| *Port d'écoute* (listening port) | `8443`, unless you need another one |
| *Certificat* (certificate) | `1` (Let's Encrypt) with a domain name, `2` (self-signed) with an IP address |
| *Mot de passe d'administration* (administration password) | For you only: it opens the dashboard. Empty: generated |
| *Mot de passe du serveur* (server password) | To give to the people who will use SynKeus. Empty: generated |

At the end, **write down what is displayed**: the address to enter in the clients, the generated passwords and, for a self-signed certificate, its fingerprint (*empreinte*). The server does not keep the passwords and cannot show them again.

### Check and administer

Open `https://<server address>:8443/` and sign in with the administration password. This dashboard shows the online devices and the sessions, and lets you create one password per person or per group, which you can delete at any time.

With a self-signed certificate, the browser shows a warning: this is expected.

### Afterwards

| To | Do this |
|---|---|
| Update the server | Run the script again and answer `n` to *Refaire sa configuration ?* (redo its configuration?) |
| Change the address, certificate or passwords | Run the script again and answer `o` |
| Switch between service and container | Run the script again, answer `o`, then make the other choice |
| Read the server's messages | `sudo journalctl -u synkeus-server`, or `sudo docker logs synkeus-server` for a container |
| Restart the server | `sudo systemctl restart synkeus-server`, or `sudo docker restart synkeus-server` |

The configuration is in `/etc/synkeus/synkeus-server.toml` ([all options](../deploy/synkeus-server.example.toml), in French). For a manual installation, see the [README](../README.en.md#hosting-the-server).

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
