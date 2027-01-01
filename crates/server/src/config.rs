//! Configuration du serveur : fichier TOML, surchargé par la ligne de commande
//! et les variables d'environnement.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use clap::Parser;
use serde::Deserialize;

use crate::secret::{self, Secret};

#[derive(Parser, Debug)]
#[command(name = "synkeus-server", version, about = "Serveur relais auto-hébergé de Synkeus")]
pub struct Args {
    /// Fichier de configuration TOML.
    #[arg(short, long, env = "SYNKEUS_CONFIG")]
    pub config: Option<PathBuf>,
    /// Adresse d'écoute, par exemple 0.0.0.0:8443.
    #[arg(long, env = "SYNKEUS_LISTEN")]
    pub listen: Option<SocketAddr>,
    /// Nombre de chiffres des numéros attribués (3 à 12).
    #[arg(long, env = "SYNKEUS_ID_LENGTH")]
    pub id_length: Option<u8>,
    /// Mot de passe commun accepté des clients, en plus de ceux créés depuis
    /// le tableau de bord (de préférence son empreinte, voir --hash-password).
    #[arg(long, env = "SYNKEUS_SERVER_PASSWORD", hide_env_values = true)]
    pub password: Option<String>,
    /// Mot de passe d'administration du tableau de bord web (sans lui, le
    /// tableau de bord est désactivé). Il ne permet pas de connecter un client.
    /// De préférence son empreinte, voir --hash-password.
    #[arg(long, env = "SYNKEUS_ADMIN_PASSWORD", hide_env_values = true)]
    pub admin_password: Option<String>,
    /// Dossier des données (numéros attribués, certificat auto-signé).
    #[arg(long, env = "SYNKEUS_DATA_DIR")]
    pub data_dir: Option<PathBuf>,
    /// Applications livrées avec le serveur, avec leur catalogue signé (déjà
    /// réglé dans l'image Docker). Une version plus récente déposée dans
    /// <données>/mises-a-jour passe devant.
    #[arg(long, env = "SYNKEUS_PACKAGES_DIR")]
    pub packages_dir: Option<PathBuf>,
    /// Certificat TLS (PEM). Sans certificat, un certificat auto-signé est généré.
    #[arg(long, env = "SYNKEUS_TLS_CERT", requires = "tls_key")]
    pub tls_cert: Option<PathBuf>,
    /// Clé privée TLS (PEM).
    #[arg(long, env = "SYNKEUS_TLS_KEY", requires = "tls_cert")]
    pub tls_key: Option<PathBuf>,
    /// Désactive TLS : uniquement derrière un proxy inverse HTTPS (Caddy, nginx…).
    #[arg(long, env = "SYNKEUS_NO_TLS")]
    pub no_tls: bool,
    /// Sites autorisés à afficher les pages du serveur dans un cadre (iframe),
    /// par exemple https://portail.exemple.org, séparés par des virgules.
    /// Aucun par défaut.
    #[arg(long, env = "SYNKEUS_FRAME_ORIGINS", value_delimiter = ',')]
    pub frame_origins: Option<Vec<String>>,
    /// Lit un mot de passe sur l'entrée standard, affiche son empreinte
    /// Argon2id (à mettre dans la configuration), puis s'arrête.
    #[arg(long)]
    pub hash_password: bool,
    /// Remplace par leur empreinte les mots de passe en clair du fichier de
    /// configuration, puis s'arrête.
    #[arg(long, conflicts_with = "hash_password")]
    pub hash_config: bool,
    /// Sans fichier de configuration (--config), propose de l'écrire depuis un
    /// navigateur, avec le code affiché dans les messages du serveur.
    #[arg(long, env = "SYNKEUS_SETUP", requires = "config")]
    pub setup: bool,
    /// Met la configuration de côté : la première configuration sera proposée
    /// de nouveau au prochain démarrage. Les numéros attribués sont conservés.
    #[arg(long, requires = "config")]
    pub reset_setup: bool,
}

/// Ce qu'il faut à la première configuration ([`crate::setup`]).
pub struct Setup {
    pub path: PathBuf,
    pub data_dir: PathBuf,
    pub listen: SocketAddr,
}

impl Args {
    /// Première configuration à faire : fichier absent, et mot de passe
    /// d'administration pas déjà donné par une variable.
    pub fn setup_target(&self) -> Option<Setup> {
        let path = self.config.clone().filter(|p| self.setup && !p.exists())?;
        self.admin_password.is_none().then(|| Setup {
            path,
            data_dir: self.data_dir.clone().unwrap_or_else(default_data_dir),
            listen: self.listen.unwrap_or_else(default_listen),
        })
    }
}

fn default_listen() -> SocketAddr {
    SocketAddr::from(([0, 0, 0, 0], synkeus_proto::DEFAULT_PORT))
}

fn default_data_dir() -> PathBuf {
    PathBuf::from("data")
}

/// `--reset-setup`.
pub fn reset_setup(args: &Args) -> Result<()> {
    let path = config_path(args).context("aucun fichier de configuration : indiquez-le avec --config")?;
    let old = path.with_extension("toml.precedent");
    std::fs::rename(&path, &old).with_context(|| format!("pas de configuration dans {}", path.display()))?;
    println!(
        "Configuration mise de côté dans {}. Redémarrez le serveur pour la refaire.",
        old.display()
    );
    Ok(())
}

#[derive(Deserialize, Debug, Default)]
#[serde(default, deny_unknown_fields)]
struct FileConfig {
    listen: Option<SocketAddr>,
    id_length: Option<u8>,
    password: Option<String>,
    admin_password: Option<String>,
    data_dir: Option<PathBuf>,
    frame_origins: Vec<String>,
    tls: FileTls,
}

#[derive(Deserialize, Debug, Default)]
#[serde(default, deny_unknown_fields)]
struct FileTls {
    enabled: Option<bool>,
    cert: Option<PathBuf>,
    key: Option<PathBuf>,
    /// Noms DNS ou adresses IP inscrits dans le certificat auto-signé.
    self_signed_names: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Config {
    pub listen: SocketAddr,
    pub id_length: u8,
    pub password: Option<Secret>,
    /// Mot de passe d'administration ; sans lui, le tableau de bord est désactivé.
    pub admin_password: Option<Secret>,
    pub data_dir: PathBuf,
    /// Applications livrées avec le serveur (image Docker).
    pub packages_dir: Option<PathBuf>,
    /// Valeur de `frame-ancestors` pour les pages : qui peut les encadrer.
    pub frame_ancestors: String,
    pub tls: TlsMode,
}

#[derive(Debug, Clone)]
pub enum TlsMode {
    /// Pas de TLS (derrière un proxy inverse qui le gère).
    Off,
    /// Certificat fourni.
    Files { cert: PathBuf, key: PathBuf },
    /// Certificat auto-signé conservé dans le dossier des données.
    SelfSigned { names: Vec<String> },
}

impl Config {
    pub fn load(args: Args) -> Result<Self> {
        let path = config_path(&args);
        let mut file = path.as_deref().map(read_file).transpose()?.unwrap_or_default();
        if is_clear(&args.password) || is_clear(&args.admin_password) {
            tracing::warn!(
                "mot de passe en clair dans une option ou une variable SYNKEUS_* : \
                 remplacez-le par son empreinte (synkeus-server --hash-password)"
            );
        }
        if let Some(path) = path.filter(|_| is_clear(&file.password) || is_clear(&file.admin_password)) {
            match hash_file(&path) {
                Ok(_) => {
                    tracing::info!(
                        "mots de passe en clair remplacés par leur empreinte dans {}",
                        path.display()
                    );
                    // L'empreinte enregistrée, dont dépend la clé des clients.
                    file = read_file(&path)?;
                }
                Err(e) => tracing::warn!(
                    "mot de passe en clair dans {0}, que le serveur ne peut pas modifier ({e:#}) : \
                     lancez « sudo synkeus-server --config {0} --hash-config »",
                    path.display()
                ),
            }
        }

        let listen = args.listen.or(file.listen).unwrap_or_else(default_listen);
        let id_length = args.id_length.or(file.id_length).unwrap_or(9);
        if !(3..=12).contains(&id_length) {
            bail!("id_length doit être compris entre 3 et 12 (reçu : {id_length})");
        }
        let password = args.password.or(file.password).filter(|p| !p.is_empty());
        // Jamais celui des clients : un client ne doit pas voir les autres.
        let admin_password = args.admin_password.or(file.admin_password).filter(|p| !p.is_empty());
        check_distinct(&password, &admin_password)?;
        let password = password.as_deref().map(Secret::from_config).transpose()?;
        let admin_password = admin_password.as_deref().map(Secret::from_config).transpose()?;
        let data_dir = args.data_dir.or(file.data_dir).unwrap_or_else(default_data_dir);

        let frame_ancestors = frame_ancestors(&args.frame_origins.unwrap_or(file.frame_origins))?;

        let tls_enabled = !args.no_tls && file.tls.enabled.unwrap_or(true);
        let tls = if !tls_enabled {
            TlsMode::Off
        } else if let (Some(cert), Some(key)) = (args.tls_cert.or(file.tls.cert), args.tls_key.or(file.tls.key)) {
            TlsMode::Files { cert, key }
        } else {
            let mut names = file.tls.self_signed_names;
            if names.is_empty() {
                names = vec!["localhost".into(), "127.0.0.1".into()];
            }
            TlsMode::SelfSigned { names }
        };

        Ok(Config {
            listen,
            id_length,
            password,
            admin_password,
            data_dir,
            packages_dir: args.packages_dir,
            frame_ancestors,
            tls,
        })
    }
}

fn config_path(args: &Args) -> Option<PathBuf> {
    let default = Path::new("synkeus-server.toml");
    args.config
        .clone()
        // Tout est donné par des variables : le fichier est facultatif.
        .filter(|p| !args.setup || p.exists())
        .or_else(|| default.exists().then(|| default.to_path_buf()))
}

/// Ces adresses finissent dans un en-tête HTTP et ouvrent le tableau de bord au
/// détournement de clic : ni joker, ni chemin, ni rien d'autre que
/// `https://nom[:port]`.
fn frame_ancestors(origins: &[String]) -> Result<String> {
    let mut out = Vec::new();
    for origin in origins.iter().map(|o| o.trim()).filter(|o| !o.is_empty()) {
        let valid = origin.strip_prefix("https://").is_some_and(|rest| {
            let (host, port) = rest.split_once(':').map_or((rest, None), |(h, p)| (h, Some(p)));
            !host.is_empty()
                && host.bytes().all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))
                && port.is_none_or(|p| p.bytes().all(|b| b.is_ascii_digit()) && p.parse::<u16>().is_ok())
        });
        if !valid {
            bail!("frame_origins : « {origin} » n'est pas de la forme https://nom ou https://nom:port");
        }
        out.push(origin);
    }
    Ok(if out.is_empty() { "'none'".into() } else { out.join(" ") })
}

fn is_clear(value: &Option<String>) -> bool {
    value.as_deref().is_some_and(|v| !v.is_empty() && !secret::is_hash(v))
}

/// Refuse un même mot de passe pour les clients et l'administration. Deux
/// empreintes ne se comparent pas : ce cas est vérifié à la connexion au
/// tableau de bord.
fn check_distinct(password: &Option<String>, admin: &Option<String>) -> Result<()> {
    let (Some(p), Some(a)) = (password, admin) else {
        return Ok(());
    };
    let same = match (secret::is_hash(p), secret::is_hash(a)) {
        (true, false) => Secret::from_config(p)?.verify(a),
        (false, true) => Secret::from_config(a)?.verify(p),
        _ => p == a,
    };
    if same && !p.is_empty() {
        bail!("admin_password doit être différent de password : un client ne doit pas pouvoir administrer le serveur");
    }
    Ok(())
}

/// `--hash-password`.
pub fn print_hash() -> Result<()> {
    use std::io::IsTerminal;
    if std::io::stdin().is_terminal() {
        eprintln!("Mot de passe (visible à la saisie), puis Entrée :");
    }
    let mut line = String::new();
    std::io::stdin().read_line(&mut line)?;
    let password = line.trim_end_matches(['\r', '\n']);
    if password.is_empty() {
        bail!("mot de passe vide");
    }
    println!("{}", Secret::hash(password)?);
    Ok(())
}

/// `--hash-config`.
pub fn hash_config(args: &Args) -> Result<()> {
    let path = config_path(args).context("aucun fichier de configuration : indiquez-le avec --config")?;
    match hash_file(&path)? {
        0 => println!("{} : aucun mot de passe en clair.", path.display()),
        n => println!(
            "{} : {n} mot(s) de passe remplacé(s) par leur empreinte.",
            path.display()
        ),
    }
    Ok(())
}

/// Remplace les mots de passe en clair du fichier par leur empreinte, sans
/// toucher au reste (commentaires, propriétaire, droits). Renvoie leur nombre.
fn hash_file(path: &Path) -> Result<usize> {
    let path = &path
        .canonicalize()
        .with_context(|| format!("fichier {} introuvable", path.display()))?;
    let file = read_file(path)?;
    check_distinct(&file.password, &file.admin_password)?;
    let mut doc: toml_edit::DocumentMut = std::fs::read_to_string(path)?.parse()?;
    let mut count = 0;
    for (key, value) in [("password", file.password), ("admin_password", file.admin_password)] {
        let Some(clear) = value.filter(|v| !v.is_empty() && !secret::is_hash(v)) else {
            continue;
        };
        let item = doc
            .get_mut(key)
            .and_then(|i| i.as_value_mut())
            .context("clé introuvable")?;
        let decor = item.decor().clone();
        *item = Secret::hash(&clear)?.to_string().into();
        *item.decor_mut() = decor;
        count += 1;
    }
    if count == 0 {
        return Ok(0);
    }
    let meta = std::fs::metadata(path)?;
    let tmp = path.with_extension("toml.tmp");
    let write = || -> std::io::Result<()> {
        crate::access::write_private(&tmp, doc.to_string().as_bytes())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            std::os::unix::fs::chown(&tmp, Some(meta.uid()), Some(meta.gid()))?;
        }
        std::fs::set_permissions(&tmp, meta.permissions())?;
        std::fs::rename(&tmp, path)
    };
    write().inspect_err(|_| drop(std::fs::remove_file(&tmp)))?;
    Ok(count)
}

fn read_file(path: &Path) -> Result<FileConfig> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("lecture de la configuration {}", path.display()))?;
    toml::from_str(&text).with_context(|| format!("configuration invalide dans {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frame_origins() {
        let list = |o: &[&str]| frame_ancestors(&o.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(list(&[]).unwrap(), "'none'");
        assert_eq!(list(&[""]).unwrap(), "'none'", "variable vide");
        assert_eq!(
            list(&["https://portail.exemple.org", " https://b.exemple.org:8443"]).unwrap(),
            "https://portail.exemple.org https://b.exemple.org:8443"
        );
        for bad in [
            "*",
            "https://",
            "https://*.exemple.org",
            "http://exemple.org",
            "exemple.org",
            "https://exemple.org/",
            "https://exemple.org:",
            "https://exemple.org:99999",
            "https://a.org; script-src *",
            "https://a.org\r\nX: y",
        ] {
            assert!(list(&[bad]).is_err(), "{bad}");
        }
    }

    #[test]
    fn hashes_file_in_place() {
        let dir = std::env::temp_dir().join(format!("synkeus-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("serveur.toml");
        let text = "# Commentaire\npassword = \"clients-2026\" # commun\nadmin_password = 'admin-2026'\n\n[tls]\nenabled = false\n";
        std::fs::write(&path, text).unwrap();
        let load = || Config::load(Args::parse_from(["x", "--config", path.to_str().unwrap()]));
        for _ in 0..2 {
            let cfg = load().unwrap();
            let password = cfg.password.unwrap();
            assert!(password.saved && password.verify("clients-2026"));
            assert!(cfg.admin_password.unwrap().verify("admin-2026"));
        }
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(!saved.contains("2026"), "{saved}");
        assert!(saved.starts_with("# Commentaire\npassword = ") && saved.contains(" # commun\n"));
        assert_eq!(hash_file(&path).unwrap(), 0);

        // Même mot de passe des deux côtés, l'un déjà haché.
        let hash = Secret::hash("pareil-2026").unwrap();
        std::fs::write(&path, format!("password = '{hash}'\nadmin_password = 'pareil-2026'\n")).unwrap();
        assert!(load().is_err() && hash_file(&path).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
