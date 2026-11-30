//! (v440) Les envois vers un tampon de la carte (`Queue::write_buffer`) qui n'y changeraient
//! rien ne sont pas refaits.
//!
//! Chaque `write_buffer` coûte à la carte, au début de l'image suivante, un tampon d'envoi, une
//! barrière et une copie, même quand les octets sont ceux qui y sont déjà. Sur la scène de
//! soirée (30 novembre, v439), 8 des 18 envois de chaque image (~130 Ko : le bras, la main et les
//! objets de l'interface, l'interface, l'objet tenu dans les miroirs…) étaient ceux de l'image
//! d'avant : sans eux, le temps de la carte entre deux images passait de 0,45 à 0,30 ms en
//! moyenne. Le tampon garde ce qu'il avait : mêmes pixels.
//!
//! Seulement pour des tampons que la carte ne fait que lire (sommets, constantes) et que rien
//! d'autre ne remplit : ce qu'on y a envoyé est alors ce qu'ils contiennent.

/// Ce qui a été envoyé dans un tampon de la carte : morceaux (début, octets), sans
/// chevauchement.
#[derive(Default)]
pub(crate) struct Sent {
    parts: Vec<(u64, Vec<u8>)>,
}

impl Sent {
    /// Envoie `data` à `offset`, sauf si ce sont exactement les octets du dernier envoi au même
    /// endroit (même début, même longueur), que rien n'a recouverts depuis.
    pub(crate) fn write(&mut self, queue: &wgpu::Queue, buffer: &wgpu::Buffer, offset: u64, data: &[u8]) {
        if self.needs(offset, data) {
            queue.write_buffer(buffer, offset, data);
        }
    }

    /// Envoie `data` à `offset` sans le garder (un envoi qui change presque à chaque fois : le
    /// comparer et le garder coûteraient pour rien) : les morceaux qu'il recouvre sont oubliés.
    pub(crate) fn write_changing(&mut self, queue: &wgpu::Queue, buffer: &wgpu::Buffer, offset: u64, data: &[u8]) {
        queue.write_buffer(buffer, offset, data);
        self.forget(offset, data.len());
    }

    /// Le tampon a été remplacé par un autre : rien n'y a encore été envoyé.
    pub(crate) fn clear(&mut self) {
        self.parts.clear();
    }

    /// `data` est-il à envoyer à `offset` ? Si oui, il est désormais compté comme envoyé (et les
    /// morceaux qu'il recouvre oubliés).
    fn needs(&mut self, offset: u64, data: &[u8]) -> bool {
        if data.is_empty() || self.parts.iter().any(|(o, b)| *o == offset && b.as_slice() == data) {
            return false;
        }
        // Le morceau d'avant au même début est réutilisé : pas de nouvelle allocation à chaque
        // envoi qui change.
        let end = offset + data.len() as u64;
        let mut kept = None;
        self.parts.retain_mut(|(o, b)| {
            let apart = *o + b.len() as u64 <= offset || *o >= end;
            if !apart && *o == offset && kept.is_none() {
                kept = Some(std::mem::take(b));
            }
            apart
        });
        let mut bytes = kept.unwrap_or_default();
        bytes.clear();
        bytes.extend_from_slice(data);
        self.parts.push((offset, bytes));
        true
    }

    /// Oublie les morceaux qui touchent `[offset, offset + len)`.
    fn forget(&mut self, offset: u64, len: usize) {
        let end = offset + len as u64;
        self.parts.retain(|(o, b)| *o + b.len() as u64 <= offset || *o >= end);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_envoi_identique_n_est_pas_refait() {
        let mut s = Sent::default();
        assert!(s.needs(0, &[1, 2, 3, 4]));
        assert!(!s.needs(0, &[1, 2, 3, 4]));
        // Autres octets, autre longueur, autre début : envoyés.
        assert!(s.needs(0, &[1, 2, 3, 5]));
        assert!(s.needs(0, &[1, 2, 3]));
        assert!(s.needs(4, &[1, 2, 3]));
        // Rien à envoyer.
        assert!(!s.needs(8, &[]));
    }

    #[test]
    fn deux_morceaux_du_meme_tampon_sont_gardes() {
        // La main au début, les objets de l'interface après (`ViewModel::prepare_with`).
        let mut s = Sent::default();
        assert!(s.needs(0, &[1; 8]));
        assert!(s.needs(8, &[2; 4]));
        assert!(!s.needs(0, &[1; 8]));
        assert!(!s.needs(8, &[2; 4]));
        // La main grandit : elle recouvre les objets d'avant, renvoyés à leur nouvelle place.
        assert!(s.needs(0, &[1; 12]));
        assert!(s.needs(12, &[2; 4]));
        assert!(!s.needs(12, &[2; 4]));
        // Revenus à leur ancienne place : ce qui y était a été recouvert, donc renvoyés.
        assert!(s.needs(0, &[1; 8]));
        assert!(s.needs(8, &[2; 4]));
    }

    #[test]
    fn un_envoi_non_garde_fait_oublier_ce_qu_il_recouvre() {
        // Les entités (envoyées sans être gardées), puis l'objet tenu juste après.
        let mut s = Sent::default();
        s.forget(0, 16);
        assert!(s.needs(16, &[7; 4]));
        s.forget(0, 16);
        assert!(!s.needs(16, &[7; 4]));
        // Plus d'entités : elles recouvrent l'objet tenu d'avant, envoyé après elles.
        s.forget(0, 20);
        assert!(s.needs(20, &[7; 4]));
        // Moins d'entités : l'objet tenu revient où il était, mais ce qui y était a été
        // recouvert.
        s.forget(0, 16);
        assert!(s.needs(16, &[7; 4]));
        assert!(!s.needs(16, &[7; 4]));
        // Le tampon remplacé : tout est à renvoyer.
        s.clear();
        assert!(s.needs(16, &[7; 4]));
    }
}
