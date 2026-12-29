//! Outil du propriétaire : clé des mises à jour, et catalogue signé.
//!
//! * `synkeus-publier cle <fichier>` : crée la clé privée (une seule fois),
//!   et affiche la clé publique à inscrire dans `crates/update/cle-publique.txt` ;
//! * `synkeus-publier signer <fichier de clé> <version> <dossier> [<nouveautés>]` :
//!   écrit `version.json` dans le dossier des paquets. `<nouveautés>` : fichier
//!   de texte montré aux utilisateurs.

use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result, bail, ensure};

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.iter().map(String::as_str).collect::<Vec<_>>()[..] {
        ["cle", file] => create_key(Path::new(file)),
        ["signer", key, version, dir] => publish(key, version, dir, ""),
        ["signer", key, version, dir, notes] => publish(
            key,
            version,
            dir,
            &std::fs::read_to_string(notes).context("nouveautés")?,
        ),
        _ => bail!(
            "utilisation :\n  synkeus-publier cle <fichier>\n  synkeus-publier signer <fichier de clé> <version> <dossier> [<nouveautés>]"
        ),
    }
}

fn create_key(path: &Path) -> Result<()> {
    let (private, public) = synkeus_update::new_key()?;
    let mut options = std::fs::OpenOptions::new();
    // Jamais par-dessus une clé existante : elle serait perdue.
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options
        .open(path)
        .with_context(|| format!("création de {}", path.display()))?
        .write_all(&private)?;
    println!("{public}");
    Ok(())
}

fn publish(key: &str, version: &str, dir: &str, notes: &str) -> Result<()> {
    let private = std::fs::read(key).with_context(|| format!("lecture de la clé {key}"))?;
    ensure!(
        synkeus_update::is_trusted(&private)?,
        "les applications n'acceptent pas cette clé (voir crates/update/cle-publique.txt)"
    );
    let catalog = synkeus_update::publish(Path::new(dir), version, notes, &private)?;
    println!("Version {} signée :", catalog.version);
    for (system, package) in &catalog.files {
        println!("  {system:<24} {}", package.name);
    }
    Ok(())
}
