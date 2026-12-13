//! (v525) Les clés de signature des relais que ce jeu a vus lui-même, échangées contre celle du
//! relais de cet appareil, gardées sur cet appareil et données au relais de ce programme
//! (`minelib_relay::learn_sign`).
//!
//! « Ce relais n'a encore jamais parlé au relais de ce monde : il ne peut pas vérifier sa copie
//! au dépôt » (capture de Viendax, 13 décembre, sur l'iPhone : « Nouveau monde 18 (Fox) », le PC
//! éteint). Un relais ne lit au dépôt la copie d'un monde, ni les baux et les versions qu'y pose
//! un autre relais, que s'il connaît la clé de signature de ce relais, apprise en lui parlant
//! (relais fédérés, v432). Or un téléphone est joueur du relais du PC quand ce PC est allumé, et
//! devient son propre relais quand il est éteint : les deux relais ne sont jamais allumés en même
//! temps, et le téléphone ne pouvait jamais rouvrir les mondes du PC.
//!
//! Le jeu échange maintenant lui-même les clés avec chaque relais auquel il parle : celui où il
//! est connecté, et ceux du réseau local dont il lit la liste. La poignée de main se fait avec la
//! clé de canal du relais de cet appareil (`Channel::connect_as`, Noise XX : elle prouve qu'on la
//! tient) ; le relais appelé retient la clé de signature de celui de cet appareil et donne la
//! sienne (`Request::RelaySignSwap`). Chacun apprend donc la clé de l'autre en même temps : un
//! monde rouvert par le téléphone, le PC voit sa suite et son bail en revenant (sinon il aurait
//! rouvert sa propre copie, plus ancienne, et les deux suites se seraient séparées). Un relais
//! d'avant ne connaît pas l'échange : rien n'est appris, ni d'un côté ni de l'autre.
//!
//! La clé reçue est gardée (`signes_relais.txt`, à côté du dossier du relais, avec la clé du
//! relais de cet appareil au nom duquel elle a été échangée) et donnée au relais de ce programme
//! dès le lancement, s'il a toujours cette clé-là (sinon l'autre ne le connaît pas : l'échange est
//! refait). Rien n'arrive au relais de cet appareil par le réseau : il n'apprend une clé que de ce
//! jeu, qui l'a eue du relais lui-même.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Les clés que ce jeu a apprises : relais → (clé de signature, relais de cet appareil au nom
/// duquel elle a été échangée).
type Cles = HashMap<[u8; 32], ([u8; 32], [u8; 32])>;

/// Le fichier est relu et réécrit une fois à la fois (des échanges finissent sur plusieurs fils).
static FICHIER: Mutex<()> = Mutex::new(());
/// Les relais déjà questionnés à ce lancement (une fois chacun).
static DEMANDES: Mutex<Vec<[u8; 32]>> = Mutex::new(Vec::new());

/// Le fichier : à côté du dossier du relais de ce jeu (comme `mondes_ailleurs.json`).
pub fn fichier(relay_dir: &Path) -> PathBuf {
    relay_dir.with_file_name("signes_relais.txt")
}

/// Au lancement : les clés gardées, données au relais de ce programme. Seulement celles échangées
/// au nom de la clé qu'a aujourd'hui le relais de cet appareil : l'autre relais ne connaît que
/// celle-là (une clé de relais refaite, l'échange se refait).
pub fn charger(relay_dir: &Path) {
    let lues = lire(&fichier(relay_dir));
    let mien = minelib_relay::public_key(relay_dir);
    let mut donnees = 0;
    for (k, (v, au_nom_de)) in &lues {
        if Some(*au_nom_de) == mien {
            minelib_relay::learn_sign(*k, *v);
            donnees += 1;
        }
    }
    if donnees > 0 {
        log::info!(
            "clés de signature de {donnees} relais échangées par ce jeu : données au relais de ce programme"
        );
    }
}

/// Une ligne par relais : sa clé de canal, sa clé de signature, puis la clé de canal du relais de
/// cet appareil au nom duquel elles ont été échangées (hexadécimal) ; les lignes « # » et ce qui
/// ne se lit pas sont ignorés.
fn lire(path: &Path) -> Cles {
    let Ok(texte) = std::fs::read_to_string(path) else {
        return HashMap::new();
    };
    texte
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .filter_map(|l| {
            let mut mots = l.split_whitespace();
            let k = cle(mots.next()?)?;
            let v = cle(mots.next()?)?;
            let au_nom_de = cle(mots.next()?)?;
            Some((k, (v, au_nom_de)))
        })
        .collect()
}

fn cle(hex: &str) -> Option<[u8; 32]> {
    minelib_net::crypto::unhex(hex).and_then(|v| v.try_into().ok())
}

fn ecrire(path: &Path, cles: &Cles) {
    let hex = minelib_net::crypto::hex;
    let mut lignes: Vec<String> = cles
        .iter()
        .map(|(k, (v, au_nom_de))| format!("{} {} {}", hex(k), hex(v), hex(au_nom_de)))
        .collect();
    lignes.sort();
    let texte = format!(
        "# Clés de signature des relais échangées par ce jeu (v525) : de quoi rouvrir leurs \
         mondes depuis le dépôt quand ils sont éteints. Rien de secret.\n{}\n",
        lignes.join("\n")
    );
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, &texte).is_err() || std::fs::rename(&tmp, path).is_err() {
        let _ = std::fs::write(path, texte);
    }
}

/// Faut-il échanger avec le relais `key` ? Pas avec celui de cet appareil (`le_mien`), ni deux
/// fois avec le même à ce lancement, ni s'il est déjà connu de ce programme.
fn a_demander(key: [u8; 32], le_mien: Option<[u8; 32]>) -> bool {
    if key == [0; 32] || Some(key) == le_mien || minelib_relay::known_sign(&key).is_some() {
        return false;
    }
    let mut d = DEMANDES.lock().unwrap();
    if d.contains(&key) {
        return false;
    }
    d.push(key);
    true
}

/// Ce jeu est connecté au relais `key`, joint à `addr` (`Event::Relay`) : l'échange des clés se
/// fait sur un fil à part, si ce programme ne connaît pas encore la sienne.
pub fn demander(relay_dir: &Path, le_mien: Option<[u8; 32]>, addr: String, key: [u8; 32]) {
    if !a_demander(key, le_mien) {
        return;
    }
    let dir = relay_dir.to_path_buf();
    std::thread::spawn(move || echanger(&dir, &addr, key));
}

/// Même chose sur le fil où l'on est (lecture des relais du réseau local, déjà sur un fil).
pub fn demander_ici(relay_dir: &Path, le_mien: Option<[u8; 32]>, addr: &str, key: [u8; 32]) {
    if a_demander(key, le_mien) {
        echanger(relay_dir, addr, key);
    }
}

/// L'échange, au nom du relais de cet appareil (ses clés sont créées s'il n'a jamais tourné).
fn echanger(relay_dir: &Path, addr: &str, key: [u8; 32]) {
    let court = &minelib_net::crypto::hex(&key)[..8];
    let Some((private, public, sign)) = minelib_relay::swap_keys(relay_dir) else {
        log::info!(
            "échange des clés avec le relais {court}… : pas de clés de relais sur cet appareil"
        );
        return;
    };
    if public == key {
        return;
    }
    match minelib_net::client::relay_sign_swap(addr, key, &private, sign) {
        Ok(sa_cle) => noter(&fichier(relay_dir), key, sa_cle, public),
        Err(e) => log::info!("échange des clés avec le relais {court}… : pas fait ({e})"),
    }
}

/// Une clé reçue du relais lui-même, en échange de celle du relais de cet appareil (`au_nom_de`) :
/// au relais de ce programme, et dans le fichier.
fn noter(path: &Path, key: [u8; 32], sign: [u8; 32], au_nom_de: [u8; 32]) {
    minelib_relay::learn_sign(key, sign);
    let _seul = FICHIER.lock().unwrap_or_else(|e| e.into_inner());
    let mut cles = lire(path);
    if cles.insert(key, (sign, au_nom_de)) != Some((sign, au_nom_de)) {
        ecrire(path, &cles);
        log::info!(
            "clés de signature échangées avec le relais {}… : chacun lira au dépôt ce que l'autre \
             y pose (ses mondes se rouvriront d'ici même ce relais éteint)",
            &minelib_net::crypto::hex(&key)[..8]
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (v525) Une clé reçue d'un relais est gardée sur l'appareil, relue au lancement suivant et
    /// donnée au relais de ce programme, si le relais de cet appareil a toujours la clé au nom de
    /// laquelle elle a été échangée ; on ne la redemande pas, ni au relais de cet appareil.
    #[test]
    fn a_relay_key_seen_by_the_game_is_kept_and_given_to_its_relay() {
        let dir = std::env::temp_dir().join(format!("minelib-cles-relais-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let relay_dir = dir.join("relay");
        let path = fichier(&relay_dir);
        assert_eq!(path, dir.join("signes_relais.txt"));
        // Les clés du relais de cet appareil : créées pour l'échange s'il n'a jamais tourné.
        let (_, mien, _) = minelib_relay::swap_keys(&relay_dir).unwrap();
        assert_eq!(minelib_relay::public_key(&relay_dir), Some(mien));
        let (k, v) = ([0x5a; 32], [0xc3; 32]);
        assert!(minelib_relay::known_sign(&k).is_none());
        noter(&path, k, v, mien);
        assert_eq!(minelib_relay::known_sign(&k), Some(v));
        // Le fichier : une ligne par relais, relue telle quelle (la ligne « # » ignorée).
        assert!(std::fs::read_to_string(&path).unwrap().starts_with('#'));
        let lu = lire(&path);
        assert_eq!(lu.len(), 1);
        assert_eq!(lu.get(&k), Some(&(v, mien)));
        // Connue : plus demandée ; le relais de cet appareil ne l'est jamais.
        assert!(!a_demander(k, None));
        let autre = [0x77; 32];
        assert!(!a_demander(autre, Some(autre)));
        assert!(a_demander(autre, None));
        assert!(!a_demander(autre, None), "une fois par lancement");
        // Un autre lancement : la clé échangée au nom du relais de cet appareil est donnée à son
        // relais ; celle échangée au nom d'une autre clé (relais refait depuis) ne l'est pas.
        let (k2, v2) = ([0x6b; 32], [0xd4; 32]);
        let (k3, v3) = ([0x6c; 32], [0xd5; 32]);
        let mut cles = lire(&path);
        cles.insert(k2, (v2, mien));
        cles.insert(k3, (v3, [0x01; 32]));
        ecrire(&path, &cles);
        charger(&relay_dir);
        assert_eq!(minelib_relay::known_sign(&k2), Some(v2));
        assert_eq!(
            minelib_relay::known_sign(&k3),
            None,
            "échangée pour une autre clé"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// (v525) De bout en bout, avec un vrai relais : le jeu d'un appareil dont le relais n'a
    /// jamais tourné échange les clés avec lui, au nom du relais de cet appareil (ses clés sont
    /// créées pour l'occasion) ; chacun connaît ensuite la clé de signature de l'autre, et le jeu
    /// la garde pour son relais.
    #[test]
    fn the_game_swaps_keys_with_a_relay_for_its_own_relay() {
        let dir = std::env::temp_dir().join(format!("minelib-echange-jeu-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let x = minelib_relay::start(minelib_relay::Config {
            dir: dir.join("pc"),
            bind: "127.0.0.1:0".into(),
            pow_bits: 4,
            name: "Relais du PC".into(),
        })
        .unwrap();
        let x_addr = x.addr.to_string();
        let mien_dir = dir.join("telephone").join("relay");
        assert!(minelib_relay::public_key(&mien_dir).is_none());
        demander_ici(&mien_dir, None, &x_addr, x.public);
        let (_, mien, mien_sign) = minelib_relay::swap_keys(&mien_dir).unwrap();
        let x_sign = minelib_net::client::relay_sign(&x_addr, x.public).unwrap();
        // Le relais de l'appareil (par son jeu) connaît le PC, et le PC le connaît.
        assert_eq!(minelib_relay::known_sign(&x.public), Some(x_sign));
        assert_eq!(minelib_relay::known_sign(&mien), Some(mien_sign));
        assert_eq!(
            lire(&fichier(&mien_dir)).get(&x.public),
            Some(&(x_sign, mien))
        );
        x.stop();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
