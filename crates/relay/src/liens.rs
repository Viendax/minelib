//! (v449) Liaison directe ami par ami.
//!
//! Le compte qui joue sur ce PC (le propriétaire du relais) dit à son relais pour quels amis
//! il accepte une liaison directe, et donne le nœud à part de son jeu
//! (`minelib_p2p::Node::start_friends`, le seul qui a un transport IP). Un ami connecté dit
//! de son côté s'il l'accepte (`Request::DirectLink`), avec le nœud à part de son propre jeu.
//!
//! Le nœud du propriétaire n'est donné qu'à un ami pour qui il a dit oui, ami dans les deux
//! sens, et qui vient de dire oui lui-même ; et le nœud à part n'accepte que les nœuds que
//! ces amis-là ont donnés. Rien n'est gardé sur le disque : tout se redit à chaque connexion.

use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub(crate) struct Liens {
    /// Le compte qui joue sur ce PC (vide : personne).
    owner: String,
    /// Les amis pour qui il a dit oui (en minuscules).
    yes: HashSet<String>,
    /// Son nœud à part, et ceux qu'il accepte.
    node: Option<[u8; 32]>,
    friends: Option<minelib_p2p::Friends>,
    /// Le nœud à part donné par chaque ami connecté qui a dit oui (pseudo en minuscules).
    given: HashMap<String, [u8; 32]>,
    /// (Essais) La version du jeu à partir de laquelle le relais pousse ce qui change, à la
    /// place de `proto::DIRECT_FRIENDS_SINCE` (les jeux des essais n'ont pas de version).
    pub(crate) depuis: Option<u32>,
}

impl Liens {
    pub(crate) fn owner(&self) -> &str {
        &self.owner
    }

    /// La version du jeu à partir de laquelle le relais lui pousse ce qui change.
    pub(crate) fn since(&self) -> u32 {
        self.depuis.unwrap_or(minelib_net::proto::DIRECT_FRIENDS_SINCE)
    }

    /// Le propriétaire a-t-il dit oui pour ce joueur ?
    pub(crate) fn wants(&self, pseudo: &str) -> bool {
        self.yes.contains(&pseudo.to_ascii_lowercase())
    }

    /// Le jeu redit qui joue sur ce PC, pour qui il a dit oui, et son nœud à part. Rend les
    /// joueurs (en minuscules) pour qui quelque chose change : à prévenir s'ils sont là.
    pub(crate) fn set(
        &mut self,
        owner: &str,
        yes: &[String],
        node: Option<([u8; 32], minelib_p2p::Friends)>,
    ) -> Vec<String> {
        let new_yes: HashSet<String> = yes.iter().map(|p| p.to_ascii_lowercase()).collect();
        let new_node = node.as_ref().map(|n| n.0);
        let mut tell: HashSet<String> = HashSet::new();
        if !self.owner.eq_ignore_ascii_case(owner) || new_node != self.node {
            // Un autre compte, ou un autre nœud à part : ce que les amis avaient donné valait
            // pour l'ancien. Tout se redit.
            for (_, n) in self.given.drain() {
                if let Some(f) = &self.friends {
                    f.forget(n);
                }
            }
            tell.extend(self.yes.iter().cloned());
            tell.extend(new_yes.iter().cloned());
        } else {
            tell.extend(self.yes.symmetric_difference(&new_yes).cloned());
            let cut: Vec<String> = self
                .given
                .keys()
                .filter(|p| !new_yes.contains(*p))
                .cloned()
                .collect();
            for p in cut {
                self.gone(&p);
            }
        }
        self.owner = owner.to_string();
        self.yes = new_yes;
        self.node = new_node;
        self.friends = node.map(|n| n.1);
        tell.into_iter().collect()
    }

    /// Un ami donne le nœud à part de son jeu (`node`), ou le retire. `ok` : la liaison lui
    /// est ouverte (bon propriétaire, oui du propriétaire, amis dans les deux sens). `game` :
    /// le nœud de son jeu, celui du lien par lequel il le demande : par le lien direct, le
    /// relais le verra comme ce nœud-là (le même joueur qu'avant). Rend le nœud à part du
    /// propriétaire, à lui donner : seulement quand tout y est.
    pub(crate) fn give(
        &mut self,
        pseudo: &str,
        node: Option<[u8; 32]>,
        ok: bool,
        game: Option<[u8; 32]>,
    ) -> Option<[u8; 32]> {
        let low = pseudo.to_ascii_lowercase();
        let (Some(n), true, Some(mine), Some(f)) = (node, ok, self.node, &self.friends) else {
            self.gone(&low);
            return None;
        };
        if self.given.get(&low) != Some(&n) {
            if let Some(old) = self.given.insert(low, n) {
                f.forget(old);
            }
            f.allow_as(n, game.unwrap_or(n));
        }
        Some(mine)
    }

    /// Ce joueur n'a plus de liaison directe (parti, plus ami, ou le oui est retiré) : son
    /// nœud n'est plus accepté, et son lien direct est fermé.
    pub(crate) fn gone(&mut self, pseudo: &str) {
        if let Some(n) = self.given.remove(&pseudo.to_ascii_lowercase()) {
            if let Some(f) = &self.friends {
                f.forget(n);
            }
        }
    }

    /// Les joueurs (en minuscules) qui ont donné leur nœud à part.
    pub(crate) fn given(&self) -> Vec<String> {
        self.given.keys().cloned().collect()
    }

    /// Ceux dont la liaison directe est ouverte en ce moment (en minuscules).
    pub(crate) fn linked(&self) -> Vec<String> {
        let Some(f) = &self.friends else {
            return Vec::new();
        };
        let open = f.linked();
        self.given
            .iter()
            .filter(|(_, n)| open.contains(n))
            .map(|(p, _)| p.clone())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Le nœud du propriétaire n'est donné que quand tout y est ; ce que donne un ami n'est
    /// accepté par le nœud à part que tant que la liaison lui est ouverte.
    #[test]
    fn the_owner_node_is_given_only_when_both_said_yes() {
        let mut l = Liens::default();
        let f = minelib_p2p::Friends::new();
        let (mine, bob, eve) = ([1u8; 32], [2u8; 32], [3u8; 32]);
        // Pas de propriétaire, pas de nœud à part : rien.
        assert_eq!(l.give("Bob", Some(bob), true, None), None);
        let tell = l.set("Alice", &["Bob".to_string()], Some((mine, f.clone())));
        assert_eq!(tell, vec!["bob".to_string()]);
        assert!(l.wants("BOB") && !l.wants("Eve"));
        // La liaison n'est pas ouverte à ce joueur (pas ami, ou pas de oui) : rien, et son
        // nœud n'est pas accepté.
        assert_eq!(l.give("Eve", Some(eve), false, None), None);
        assert!(!f.allowed(eve));
        // Il demande seulement où on en est : rien n'est donné non plus.
        assert_eq!(l.give("Bob", None, true, None), None);
        assert!(l.given().is_empty());
        // Tout y est : le nœud du propriétaire part, et celui de l'ami est attendu.
        assert_eq!(l.give("Bob", Some(bob), true, None), Some(mine));
        assert!(f.allowed(bob));
        assert_eq!(l.given(), vec!["bob".to_string()]);
        // Un autre essai de sa part (un autre nœud) : l'ancien n'est plus attendu.
        let bob2 = [4u8; 32];
        assert_eq!(l.give("Bob", Some(bob2), true, None), Some(mine));
        assert!(f.allowed(bob2) && !f.allowed(bob));
        // Le propriétaire retire son oui : le nœud de l'ami n'est plus attendu, il est prévenu.
        let tell = l.set("Alice", &[], Some((mine, f.clone())));
        assert_eq!(tell, vec!["bob".to_string()]);
        assert!(!f.allowed(bob2) && l.given().is_empty());
        assert_eq!(l.give("Bob", Some(bob2), false, None), None);
        // Il le redonne, l'ami aussi ; puis l'ami s'en va.
        l.set("Alice", &["Bob".to_string()], Some((mine, f.clone())));
        assert_eq!(l.give("bob", Some(bob2), true, None), Some(mine));
        l.gone("BOB");
        assert!(!f.allowed(bob2));
        // Le nœud à part change (un ami a été coupé) : ce qui avait été donné ne vaut plus.
        assert_eq!(l.give("Bob", Some(bob2), true, None), Some(mine));
        let autre = [9u8; 32];
        let f2 = minelib_p2p::Friends::new();
        l.set("Alice", &["Bob".to_string()], Some((autre, f2.clone())));
        assert!(!f.allowed(bob2) && l.given().is_empty());
        assert_eq!(l.give("Bob", Some(bob2), true, None), Some(autre));
        assert!(f2.allowed(bob2));
        // Un autre compte joue sur ce PC : plus rien pour les amis du premier.
        let tell = l.set("Foxy", &[], None);
        assert_eq!(tell, vec!["bob".to_string()]);
        assert!(!f2.allowed(bob2));
        assert_eq!(l.give("Bob", Some(bob2), true, None), None);
        assert!(l.linked().is_empty());
    }
}
