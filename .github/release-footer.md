
## Téléchargements

| Système | Client | Serveur relais |
|---|---|---|
| Linux x86_64 | `.AppImage`, `.deb` (Debian/Ubuntu), `.rpm` (Fedora) — `amd64` / `x86_64` | `synkeus-server-…-x86_64-unknown-linux-gnu.tar.gz` |
| Linux ARM64 | `.AppImage`, `.deb`, `.rpm` — `arm64` / `aarch64` | `synkeus-server-…-aarch64-unknown-linux-gnu.tar.gz` |
| Windows 10/11 | `…_x64-setup.exe` ou `…_x64_fr-FR.msi` | `synkeus-server-…-x86_64-pc-windows-msvc.zip` |
| macOS Apple Silicon | `…_aarch64.dmg` | `synkeus-server-…-aarch64-apple-darwin.tar.gz` |
| macOS Intel | `…_x64.dmg` | `synkeus-server-…-x86_64-apple-darwin.tar.gz` |
| Linux, toute distribution (serveur seul) | — | `synkeus-server-…-x86_64-unknown-linux-musl.tar.gz` ou `…-aarch64-unknown-linux-musl.tar.gz` |

Les serveurs `linux-gnu` demandent une distribution récente (glibc 2.38 ou plus : Debian 13, Ubuntu 24.04). Les serveurs `linux-musl` sont statiques et fonctionnent sur n'importe quel Linux, même ancien. Le serveur existe aussi en image Docker, à construire avec le `Dockerfile` du dépôt. `SHA256SUMS.txt` permet de vérifier les fichiers (`sha256sum -c SHA256SUMS.txt --ignore-missing`). Les clients Linux, Windows, les serveurs Linux et macOS sont construits séparément : un fichier qui manque arrive un peu après la publication.

Les installateurs ne sont pas signés par un éditeur reconnu :

- **Windows** : SmartScreen peut afficher « Windows a protégé votre ordinateur » ; cliquez sur *Informations complémentaires* puis *Exécuter quand même*.
- **macOS** : l'application n'est pas notariée. Après l'avoir copiée dans *Applications*, ouvrez-la une fois, puis autorisez-la dans *Réglages Système → Confidentialité et sécurité → Ouvrir quand même*, ou lancez `xattr -dr com.apple.quarantine /Applications/Synkeus.app`.
