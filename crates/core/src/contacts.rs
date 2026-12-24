//! Carnet d'adresses : les ordinateurs dont on a pris la main (ajoutés
//! automatiquement) ou ajoutés à la main, avec un alias, rangés en groupes et
//! dans l'ordre choisi par l'utilisateur.
//!
//! Enregistré à part de la configuration, dans `carnet.json`.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use synkeus_proto::{clean_name, normalize_id};

/// Au-delà, les entrées les plus anciennes hors groupe sont oubliées.
const MAX_CONTACTS: usize = 500;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AddressBook {
    /// Groupes, dans l'ordre d'affichage (les entrées sans groupe viennent
    /// avant).
    pub groups: Vec<String>,
    /// Entrées, dans l'ordre d'affichage au sein de leur groupe.
    pub contacts: Vec<Contact>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Contact {
    /// Numéro de l'appareil, sans espaces.
    pub id: String,
    /// Nom donné par l'utilisateur (vide : aucun).
    pub alias: String,
    /// Nom que l'appareil s'est donné, lors de la dernière connexion.
    pub name: String,
    /// Groupe (vide : aucun).
    pub group: String,
    /// Dernière prise en main (secondes depuis 1970 ; 0 : jamais).
    pub last_connected: u64,
    /// Nombre de prises en main.
    pub connections: u32,
}

/// Modification demandée par l'interface.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum BookEdit {
    /// Ajoute un appareil (ou le retrouve), dans un groupe.
    Add {
        id: String,
        alias: String,
        group: String,
    },
    Rename {
        id: String,
        alias: String,
    },
    Remove {
        id: String,
    },
    /// Place l'entrée dans `group`, à la position `index` parmi les entrées
    /// de ce groupe (au-delà : à la fin).
    Move {
        id: String,
        group: String,
        index: usize,
    },
    AddGroup {
        name: String,
    },
    RenameGroup {
        old: String,
        new: String,
    },
    /// Supprime le groupe ; ses entrées deviennent sans groupe.
    RemoveGroup {
        name: String,
    },
    MoveGroup {
        name: String,
        index: usize,
    },
}

impl AddressBook {
    /// Prise en main réussie de `id` : l'entrée est créée (en tête des
    /// entrées sans groupe) ou mise à jour.
    pub fn record(&mut self, id: &str, name: &str, now: u64) {
        let id = normalize_id(id);
        if id.is_empty() {
            return;
        }
        let name = clean_name(name);
        match self.contacts.iter_mut().find(|c| c.id == id) {
            Some(c) => {
                if !name.is_empty() {
                    c.name = name;
                }
                c.last_connected = now;
                c.connections = c.connections.saturating_add(1);
            }
            None => {
                self.contacts.insert(
                    0,
                    Contact {
                        id,
                        name,
                        last_connected: now,
                        connections: 1,
                        ..Contact::default()
                    },
                );
                self.trim();
            }
        }
    }

    pub fn apply(&mut self, edit: BookEdit) -> Result<()> {
        match edit {
            BookEdit::Add { id, alias, group } => {
                let id = normalize_id(&id);
                if id.is_empty() {
                    bail!("numéro d'appareil invalide");
                }
                let group = self.existing_group(&group)?;
                let alias = clean_name(&alias);
                match self.contacts.iter_mut().find(|c| c.id == id) {
                    Some(c) => {
                        if !alias.is_empty() {
                            c.alias = alias;
                        }
                    }
                    None => {
                        let pos = self.end_of_group(&group);
                        self.contacts.insert(
                            pos,
                            Contact {
                                id,
                                alias,
                                group,
                                ..Contact::default()
                            },
                        );
                        self.trim();
                    }
                }
            }
            BookEdit::Rename { id, alias } => self.contact_mut(&id)?.alias = clean_name(&alias),
            BookEdit::Remove { id } => {
                let id = normalize_id(&id);
                self.contacts.retain(|c| c.id != id);
            }
            BookEdit::Move { id, group, index } => {
                let group = self.existing_group(&group)?;
                let id = normalize_id(&id);
                let pos = self
                    .contacts
                    .iter()
                    .position(|c| c.id == id)
                    .context("appareil absent du carnet")?;
                let mut contact = self.contacts.remove(pos);
                contact.group = group;
                // Position absolue de la `index`-ième entrée du groupe.
                let at = self
                    .contacts
                    .iter()
                    .enumerate()
                    .filter(|(_, c)| c.group == contact.group)
                    .nth(index)
                    .map(|(i, _)| i)
                    .unwrap_or_else(|| self.end_of_group(&contact.group));
                self.contacts.insert(at, contact);
            }
            BookEdit::AddGroup { name } => {
                let name = valid_group(&name)?;
                if !self.groups.contains(&name) {
                    self.groups.push(name);
                }
            }
            BookEdit::RenameGroup { old, new } => {
                let new = valid_group(&new)?;
                if new != old && self.groups.contains(&new) {
                    bail!("le groupe « {new} » existe déjà");
                }
                let slot = self
                    .groups
                    .iter_mut()
                    .find(|g| **g == old)
                    .context("groupe introuvable")?;
                *slot = new.clone();
                for c in self.contacts.iter_mut().filter(|c| c.group == old) {
                    c.group = new.clone();
                }
            }
            BookEdit::RemoveGroup { name } => {
                self.groups.retain(|g| *g != name);
                for c in self.contacts.iter_mut().filter(|c| c.group == name) {
                    c.group.clear();
                }
            }
            BookEdit::MoveGroup { name, index } => {
                let pos = self
                    .groups
                    .iter()
                    .position(|g| *g == name)
                    .context("groupe introuvable")?;
                let g = self.groups.remove(pos);
                let index = index.min(self.groups.len());
                self.groups.insert(index, g);
            }
        }
        Ok(())
    }

    fn contact_mut(&mut self, id: &str) -> Result<&mut Contact> {
        let id = normalize_id(id);
        self.contacts
            .iter_mut()
            .find(|c| c.id == id)
            .context("appareil absent du carnet")
    }

    /// Groupe existant (ou vide pour « aucun »).
    fn existing_group(&self, group: &str) -> Result<String> {
        if group.is_empty() || self.groups.iter().any(|g| g == group) {
            Ok(group.to_string())
        } else {
            bail!("groupe introuvable : {group}")
        }
    }

    /// Position juste après la dernière entrée du groupe (fin de liste si le
    /// groupe est vide).
    fn end_of_group(&self, group: &str) -> usize {
        self.contacts
            .iter()
            .rposition(|c| c.group == group)
            .map_or(self.contacts.len(), |i| i + 1)
    }

    /// Oublie les entrées sans groupe ni alias les plus anciennes au-delà de
    /// la limite.
    fn trim(&mut self) {
        while self.contacts.len() > MAX_CONTACTS {
            let oldest = self
                .contacts
                .iter()
                .enumerate()
                .filter(|(_, c)| c.group.is_empty() && c.alias.is_empty())
                .min_by_key(|(_, c)| c.last_connected)
                .map(|(i, _)| i);
            match oldest {
                Some(i) => drop(self.contacts.remove(i)),
                None => break,
            }
        }
    }
}

fn valid_group(name: &str) -> Result<String> {
    let name = clean_name(name);
    if name.is_empty() {
        bail!("le nom du groupe est vide");
    }
    Ok(name)
}

fn file(dir: &Path) -> PathBuf {
    dir.join("carnet.json")
}

/// Lit le carnet. Un fichier illisible est mis de côté (et non écrasé).
pub fn load(dir: &Path) -> AddressBook {
    let path = file(dir);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                tracing::warn!("lecture de {} : {e}", path.display());
            }
            return AddressBook::default();
        }
    };
    match serde_json::from_str(&text) {
        Ok(book) => book,
        Err(e) => {
            let aside = path.with_extension("json.illisible");
            tracing::warn!("carnet illisible ({e}) : mis de côté dans {}", aside.display());
            let _ = std::fs::rename(&path, aside);
            AddressBook::default()
        }
    }
}

pub fn save(dir: &Path, book: &AddressBook) -> Result<()> {
    std::fs::create_dir_all(dir).with_context(|| format!("création de {}", dir.display()))?;
    let path = file(dir);
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(book)?).with_context(|| format!("écriture de {}", tmp.display()))?;
    std::fs::rename(&tmp, &path).with_context(|| format!("écriture de {}", path.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(book: &AddressBook) -> Vec<(&str, &str)> {
        book.contacts
            .iter()
            .map(|c| (c.id.as_str(), c.group.as_str()))
            .collect()
    }

    #[test]
    fn record_and_rename() {
        let mut b = AddressBook::default();
        b.record("111 222 333", "PC de Paul", 10);
        b.record("444", "", 20);
        b.record("111222333", "", 30);
        assert_eq!(ids(&b), [("444", ""), ("111222333", "")]);
        let c = &b.contacts[1];
        assert_eq!(
            (c.name.as_str(), c.last_connected, c.connections),
            ("PC de Paul", 30, 2)
        );
        b.apply(BookEdit::Rename {
            id: "111 222 333".into(),
            alias: " Bureau ".into(),
        })
        .unwrap();
        assert_eq!(b.contacts[1].alias, "Bureau");
        b.apply(BookEdit::Remove { id: "444".into() }).unwrap();
        assert_eq!(ids(&b), [("111222333", "")]);
    }

    #[test]
    fn groups_and_moves() {
        let mut b = AddressBook::default();
        for id in ["1", "2", "3"] {
            b.record(id, "", 0);
        }
        assert_eq!(ids(&b), [("3", ""), ("2", ""), ("1", "")]);
        b.apply(BookEdit::AddGroup { name: "Famille".into() }).unwrap();
        b.apply(BookEdit::AddGroup { name: "Travail".into() }).unwrap();
        assert!(
            b.apply(BookEdit::Move {
                id: "1".into(),
                group: "Inconnu".into(),
                index: 0
            })
            .is_err()
        );
        b.apply(BookEdit::Move {
            id: "1".into(),
            group: "Famille".into(),
            index: 0,
        })
        .unwrap();
        b.apply(BookEdit::Move {
            id: "3".into(),
            group: "Famille".into(),
            index: 0,
        })
        .unwrap();
        assert_eq!(ids(&b), [("2", ""), ("3", "Famille"), ("1", "Famille")]);
        // Réordonner au sein du groupe : « 3 » passe après « 1 ».
        b.apply(BookEdit::Move {
            id: "3".into(),
            group: "Famille".into(),
            index: 9,
        })
        .unwrap();
        assert_eq!(ids(&b), [("2", ""), ("1", "Famille"), ("3", "Famille")]);
        b.apply(BookEdit::RenameGroup {
            old: "Famille".into(),
            new: "Maison".into(),
        })
        .unwrap();
        assert_eq!(b.groups, ["Maison", "Travail"]);
        assert!(
            b.apply(BookEdit::RenameGroup {
                old: "Maison".into(),
                new: "Travail".into()
            })
            .is_err()
        );
        b.apply(BookEdit::MoveGroup {
            name: "Travail".into(),
            index: 0,
        })
        .unwrap();
        assert_eq!(b.groups, ["Travail", "Maison"]);
        b.apply(BookEdit::RemoveGroup { name: "Maison".into() }).unwrap();
        assert_eq!(b.groups, ["Travail"]);
        assert_eq!(ids(&b), [("2", ""), ("1", ""), ("3", "")]);
        b.apply(BookEdit::Add {
            id: "9 9".into(),
            alias: "Serveur".into(),
            group: "Travail".into(),
        })
        .unwrap();
        assert_eq!(
            b.contacts.last().map(|c| (c.id.as_str(), c.alias.as_str())),
            Some(("99", "Serveur"))
        );
    }

    #[test]
    fn storage() {
        let dir = std::env::temp_dir().join(format!("synkeus-carnet-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(load(&dir), AddressBook::default());
        let mut b = AddressBook::default();
        b.record("123", "PC", 5);
        save(&dir, &b).unwrap();
        assert_eq!(load(&dir), b);
        std::fs::write(file(&dir), "pas du json").unwrap();
        assert_eq!(load(&dir), AddressBook::default());
        assert!(dir.join("carnet.json.illisible").exists(), "fichier illisible gardé");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
