//! (Propriétaire) Les actes du propriétaire du jeu (`Request::Owner`) : certifier une carte FPS,
//! donner le droit de certifier (`depot::DROITS`), inviter des passeurs de confiance.
//!
//! Un acte est signé par une clé du propriétaire (`proto::owner_keys`), à part de tout compte :
//! le relais vérifie la signature, pas un pseudo. Il vaut pour ce relais seulement (sa clé est
//! dans l'acte), dix minutes autour de son heure, une fois. Le jeu l'envoie par une connexion
//! qui ne se connecte à aucun compte : ce relais voit d'où elle vient, pas quel compte l'envoie,
//! et le journal n'écrit pas d'où.

use minelib_net::depot as d;
use minelib_net::nostr;
use minelib_net::proto::{self, ErrorCode, OwnerAct, OwnerWhat, Response};

use super::{certify_map, err, passeur_owner, unix_now, State};

/// Actes retenus au plus (contre le rejeu), le temps de leur fenêtre.
const SEEN_MAX: usize = 4096;
/// Qui a invité, dans la liste des passeurs de confiance.
const BY: &str = "le propriétaire";

/// Un acte du propriétaire : vérifié, puis fait.
pub(crate) fn act(st: &mut State, key: [u8; 32], acte: &[u8], sig: &[u8]) -> Response {
    if !proto::owner_verify(&key, acte, sig) {
        return err(ErrorCode::Refused, "Acte du propriétaire refusé : la signature n'est pas la sienne.");
    }
    let Ok(a) = postcard::from_bytes::<OwnerAct>(acte) else {
        return err(ErrorCode::Refused, "Acte du propriétaire illisible.");
    };
    if a.relay != st.id.noise_public {
        return err(ErrorCode::Refused, "Cet acte est pour un autre relais.");
    }
    let now = unix_now();
    if a.when.abs_diff(now) > proto::OWNER_ACT_WINDOW_S {
        return err(
            ErrorCode::Refused,
            "Acte trop vieux, ou l'heure de ce PC (ou du relais) est fausse de plus de dix minutes.",
        );
    }
    st.owner_seen.retain(|_, t| now.saturating_sub(*t) <= 2 * proto::OWNER_ACT_WINDOW_S);
    if st.owner_seen.len() >= SEEN_MAX || st.owner_seen.insert(a.nonce, now).is_some() {
        return err(ErrorCode::Refused, "Acte déjà pris.");
    }
    match a.what {
        OwnerWhat::Certify { sig, on } => certify_map(st, sig, on),
        OwnerWhat::PasseurInvite { uses } => {
            passeur_owner(st, BY, proto::SERVER_PASSEUR_INVITE, "", &uses.to_string())
        }
        OwnerWhat::PasseurList => passeur_owner(st, BY, proto::SERVER_PASSEUR_LIST, "", ""),
        OwnerWhat::PasseurRemove { pseudo } => {
            passeur_owner(st, BY, proto::SERVER_PASSEUR_REMOVE, &pseudo, "")
        }
        OwnerWhat::Depot { evenement } => depot(st, &key, &evenement, now),
    }
}

/// Un objet du dépôt signé par cette clé du propriétaire, à son adresse : la liste des comptes
/// qui peuvent certifier (`depot::DROITS`), ou (v442) celle des cartes qu'il certifie
/// (`depot::CERTIFS`). Gardé ici hors des parts des comptes, posé dehors : tout relais la
/// retrouve.
fn depot(st: &mut State, key: &[u8; 32], evenement: &str, now: u64) -> Response {
    let refuse = |m: &str| err(ErrorCode::Refused, format!("Dépôt du propriétaire refusé : {m}."));
    let Ok(ev) = serde_json::from_str::<nostr::Event>(evenement) else {
        return refuse("objet illisible");
    };
    let Some(c) = d::colis(&ev) else {
        return refuse("ce n'est pas un objet scellé du jeu");
    };
    // (v442) Ou la liste des cartes qu'il certifie (`depot::CERTIFS`), de la même forme.
    let Some(genre) = [d::DROITS, d::CERTIFS].into_iter().find(|g| c.adresse == d::adresse(*g, key)) else {
        return refuse("ce n'est pas la place d'une liste du propriétaire");
    };
    let Ok(f) = d::ouvrir(&d::cle(genre, key), &c.scelle) else {
        return refuse("il ne s'ouvre pas");
    };
    if f.auteur != *key || f.genre != genre || f.serie != c.serie || f.expire != c.expire {
        return refuse("il n'est pas signé par cette clé");
    }
    if c.expire <= now || c.expire > now + d::VIE_MAX_S + 86_400 || c.serie > now + 600 {
        return refuse("dates hors des bornes");
    }
    if postcard::from_bytes::<Vec<([u8; 32], String)>>(&f.corps).is_err() {
        return refuse("liste illisible");
    }
    if st.depot.serie_de(&c.adresse, &ev.pubkey).is_some_and(|s| s >= c.serie) {
        return refuse("une version plus récente est déjà gardée");
    }
    if !st.depot.pose_relais(evenement, now) {
        return refuse("le dépôt de ce relais est plein");
    }
    if genre == d::CERTIFS {
        // Lue tout de suite par ce relais (sans attendre son prochain tour chez les gardiens).
        st.certifs.relire();
        log::info!("acte du propriétaire : liste des cartes certifiées mise à jour");
    } else {
        log::info!("acte du propriétaire : liste des comptes qui peuvent certifier mise à jour");
    }
    Response::Done
}
