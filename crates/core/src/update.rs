//! Recherche et téléchargement d'une nouvelle version sur le serveur relais.
//! La signature du catalogue et la somme du paquet sont vérifiées ici ;
//! l'installation, qui demande souvent d'autres droits, les revérifie.

use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result, ensure};
use synkeus_update::{CATALOG_FILE, Catalog, MAX_CATALOG, Package};

use crate::Config;
use crate::net;

/// Version de ce programme.
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// Une version plus récente, avec un paquet pour cet appareil.
pub struct Update {
    pub catalog: Catalog,
    pub package: Package,
    signed: Vec<u8>,
}

async fn get(cfg: &Config, name: &str) -> Result<Option<net::Download>> {
    let addr = net::parse_address(&cfg.server_address).map_err(anyhow::Error::msg)?;
    let pinned = cfg.trusted_certificates.get(&addr.key).cloned();
    Ok(net::get(&addr, pinned, &format!("/maj/{name}")).await?)
}

/// Cherche une version plus récente que `current`. `format` : type
/// d'installation de cet appareil (`deb`, `msi`…).
pub async fn find(cfg: &Config, format: &str, current: &str) -> Result<Option<Update>> {
    let Some(mut download) = get(cfg, CATALOG_FILE).await? else {
        return Ok(None);
    };
    let mut signed = Vec::new();
    loop {
        let data = download.next().await?;
        if data.is_empty() {
            break;
        }
        signed.extend_from_slice(&data);
        ensure!(signed.len() as u64 <= MAX_CATALOG, "catalogue des versions trop gros");
    }
    let catalog = synkeus_update::open(&signed)?;
    if !catalog.newer_than(current) {
        return Ok(None);
    }
    Ok(catalog.package(format).cloned().map(|package| Update {
        catalog,
        package,
        signed,
    }))
}

/// Télécharge la mise à jour dans `dir`, vidé auparavant. `progress` reçoit
/// la part déjà reçue, en pour cent.
pub async fn download(cfg: &Config, update: &Update, dir: &Path, mut progress: impl FnMut(u8)) -> Result<()> {
    let _ = std::fs::remove_dir_all(dir);
    std::fs::create_dir_all(dir).with_context(|| format!("création de {}", dir.display()))?;
    std::fs::write(dir.join(CATALOG_FILE), &update.signed)?;
    let package = &update.package;
    let mut file = std::fs::File::create(dir.join(&package.name))?;
    let mut download = get(cfg, &package.name)
        .await?
        .context("le serveur n'a pas le fichier de cette mise à jour")?;
    let mut check = package.check();
    let mut shown = 0;
    loop {
        let data = download.next().await?;
        if data.is_empty() {
            break;
        }
        check.update(&data)?;
        file.write_all(&data)?;
        let percent = (check.received() * 100 / package.size.max(1)) as u8;
        if percent != shown {
            shown = percent;
            progress(percent);
        }
    }
    file.sync_all()?;
    check.finish()
}
