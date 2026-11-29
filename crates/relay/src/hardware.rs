//! Machines vues par compte et machines bannies (3 mois). Seules des empreintes salées par
//! la clé du relais sont gardées, une par composant (`minelib_net::hw`) : une machine est
//! reconnue tant qu'elle garde au moins deux composants.

use std::collections::HashMap;
use std::path::PathBuf;

use minelib_net::hw::same_machine;
use serde::{Deserialize, Serialize};

/// Durée du ban d'une machine.
pub const BAN_SECS: u64 = 90 * 24 * 3600;

type Machine = Vec<[u8; 32]>;

#[derive(Serialize, Deserialize, Default)]
struct Data {
    seen: HashMap<String, Vec<Machine>>,
    bans: Vec<(Machine, u64)>,
}

pub struct Store {
    path: PathBuf,
    data: Data,
}

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

impl Store {
    pub fn open(path: PathBuf) -> Self {
        let data = std::fs::read(&path)
            .ok()
            .and_then(|b| postcard::from_bytes(&b).ok())
            .unwrap_or_default();
        Self { path, data }
    }

    fn save(&self) {
        if let Ok(b) = postcard::to_allocvec(&self.data) {
            let _ = crate::accounts::write_atomic(&self.path, &b);
        }
    }

    /// Le compte se connecte depuis cette machine.
    pub fn seen(&mut self, pseudo: &str, hw: Machine) {
        if hw.is_empty() {
            return;
        }
        let v = self
            .data
            .seen
            .entry(pseudo.to_ascii_lowercase())
            .or_default();
        match v.iter_mut().find(|m| same_machine(m, &hw)) {
            // Même machine : composants changés retenus aussi (le ban suivra).
            Some(m) => {
                for c in hw {
                    if !m.contains(&c) {
                        m.push(c);
                    }
                }
                m.truncate(32);
            }
            None => {
                v.push(hw);
                if v.len() > 8 {
                    v.remove(0);
                }
            }
        }
        self.save();
    }

    /// Ce compte s'est-il déjà connecté depuis cette machine ? Un jeton d'appareil de
    /// confiance ne dispense du code 2FA que là : copié sur un autre PC, il ne vaut rien.
    pub fn knows(&self, pseudo: &str, hw: &[[u8; 32]]) -> bool {
        !hw.is_empty()
            && self
                .data
                .seen
                .get(&pseudo.to_ascii_lowercase())
                .is_some_and(|v| v.iter().any(|m| same_machine(m, hw)))
    }

    /// Comptes vus sur une des machines de ce compte (lui compris, en minuscules).
    pub fn siblings(&self, pseudo: &str) -> Vec<String> {
        let me = pseudo.to_ascii_lowercase();
        let Some(mine) = self.data.seen.get(&me) else {
            return vec![me];
        };
        let mut out = vec![me.clone()];
        for (p, ms) in &self.data.seen {
            if *p != me && ms.iter().any(|m| mine.iter().any(|n| same_machine(m, n))) {
                out.push(p.clone());
            }
        }
        out
    }

    /// Ces deux comptes ont-ils été vus sur une même machine ?
    pub fn share_machine(&self, a: &str, b: &str) -> bool {
        let of = |p: &str| self.data.seen.get(&p.to_ascii_lowercase());
        match (of(a), of(b)) {
            (Some(x), Some(y)) => x.iter().any(|m| y.iter().any(|n| same_machine(m, n))),
            _ => false,
        }
    }

    /// Fin du ban de cette machine, si elle est bannie.
    pub fn banned_until(&self, hw: &[[u8; 32]]) -> Option<u64> {
        let t = now();
        self.data
            .bans
            .iter()
            .filter(|(m, until)| *until > t && same_machine(m, hw))
            .map(|(_, u)| *u)
            .max()
    }

    /// Bannit pour 3 mois toutes les machines de ce compte.
    pub fn ban_account_machines(&mut self, pseudo: &str) -> usize {
        let until = now() + BAN_SECS;
        let t = now();
        self.data.bans.retain(|(_, u)| *u > t);
        let machines = self
            .data
            .seen
            .get(&pseudo.to_ascii_lowercase())
            .cloned()
            .unwrap_or_default();
        for m in &machines {
            self.data.bans.push((m.clone(), until));
        }
        self.save();
        machines.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un jeton d'appareil de confiance volé avec les fichiers du jeu ne vaut rien d'un autre
    /// PC : la machine doit être une de celles d'où ce compte s'est déjà connecté.
    #[test]
    fn an_account_is_known_only_from_the_machines_it_used() {
        let path = std::env::temp_dir().join(format!("minelib-hw-{}.bin", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut s = Store::open(path.clone());
        let mine = vec![[1u8; 32], [2; 32], [3; 32]];
        let thief = vec![[7u8; 32], [8; 32], [9; 32]];
        assert!(!s.knows("Fox", &mine));
        s.seen("Fox", mine.clone());
        assert!(s.knows("fox", &mine));
        // Un composant changé (disque, carte réseau) : toujours la même machine.
        assert!(s.knows("Fox", &[[1u8; 32], [2; 32], [4; 32]]));
        assert!(!s.knows("Fox", &thief));
        // Sans empreinte du tout, jamais : on ne se dit pas connu en ne disant rien.
        assert!(!s.knows("Fox", &[]));
        // Une autre machine du même joueur ne vaut pas pour un autre compte.
        assert!(!s.knows("Haumax", &mine));
        let _ = std::fs::remove_file(path);
    }
}
