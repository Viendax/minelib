//! (v522) De bout en bout, avec le vrai client du jeu, trois relais qui ne se connaissent pas et
//! de faux gardiens du dehors : la double authentification d'un compte le suit sur les relais qui
//! en ont une copie sans elle. « Je dois pas pouvoir finir sur une map sans jamais avoir rentré le
//! 2fa du compte s'il en a un » (Viendax, 13 décembre 2026).
//!
//! (Un fichier d'essai à lui : la version du jeu et les réglages du dépôt valent pour tout le
//! programme.)

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use minelib_net::client::{Client, Cmd, Event};
use minelib_net::depot::{self, Point};
use minelib_net::proto::{self, Request, Response};
use minelib_net::transport::Channel;
use minelib_net::{crypto, totp};
use minelib_relay::ws::faux;

fn wait_for(c: &Client, what: &str, mut pred: impl FnMut(&Event) -> bool) -> Event {
    let t0 = Instant::now();
    loop {
        while let Some(e) = c.poll() {
            if std::env::var("DEPOT_DEBUG").is_ok() {
                eprintln!("({what}) {e:?}");
            }
            if pred(&e) {
                return e;
            }
        }
        assert!(t0.elapsed() < Duration::from_secs(90), "{what} : rien après 90 s");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn until(what: &str, mut pred: impl FnMut() -> bool) {
    let t0 = Instant::now();
    while !pred() {
        assert!(t0.elapsed() < Duration::from_secs(60), "{what} : rien après 60 s");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn relais(dir: &std::path::Path, points: &[Point]) -> minelib_relay::Handle {
    let h = minelib_relay::start(minelib_relay::Config {
        dir: dir.to_path_buf(),
        bind: "127.0.0.1:0".into(),
        pow_bits: 4,
        name: "essai".into(),
    })
    .unwrap();
    h.depot_points(points.to_vec());
    h
}

fn connexion(pseudo: &str, password: &str, totp: Option<u32>, backup: Option<Vec<u8>>) -> Cmd {
    Cmd::Login {
        pseudo: pseudo.into(),
        password: password.into(),
        totp,
        backup,
        device: None,
    }
}

/// La réponse attendue (le relais pousse aussi d'autres messages, une fois le compte entré).
fn reponse(c: &mut Channel, pred: impl Fn(&Response) -> bool) -> Response {
    for _ in 0..50 {
        let r = c.recv::<Response>().unwrap();
        if pred(&r) || matches!(r, Response::Error { .. }) {
            return r;
        }
    }
    panic!("pas de réponse attendue");
}

/// Une connexion brute à un relais (bonjour d'un jeu d'avant la v522).
fn brut(h: &minelib_relay::Handle) -> Channel {
    let (mut c, _) = Channel::connect(&h.addr.to_string(), Duration::from_secs(5)).unwrap();
    c.send(&Request::Hello {
        protocol: proto::PROTOCOL,
        client: "essai v400".into(),
    })
    .unwrap();
    assert!(matches!(c.recv::<Response>().unwrap(), Response::Hello { .. }));
    c
}

#[test]
fn the_two_factor_of_an_account_follows_it_to_copies_that_lacked_it() {
    minelib_net::client::GAME_VERSION.store(522, Ordering::Relaxed);
    minelib_relay::set_depot_outside(true);
    let dir = std::env::temp_dir().join(format!("minelib-double-bout-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let gardiens = [faux::lance(), faux::lance(), faux::lance(), faux::lance()];
    let points: Vec<Point> = gardiens
        .iter()
        .zip(["a", "b", "c", "d"])
        .map(|(g, groupe)| Point { url: Box::leak(g.url.clone().into_boxed_str()), pays: "", groupe })
        .collect();
    let (pc_dir, portable_dir) = (dir.join("pc"), dir.join("portable"));
    let (ra, rb, rc) = (relais(&pc_dir, &points), relais(&portable_dir, &points), relais(&dir.join("ami"), &points));
    let mdp = "le mot de passe de Fox";

    // Fox s'inscrit sur le relais de son PC, puis se connecte depuis son portable, au relais du
    // portable, qui ne le connaît pas : son compte y est recopié (sans double authentification :
    // il n'en a pas encore), et il y entre sans code.
    let pc = Client::spawn(ra.addr.to_string(), Some(ra.public));
    pc.send(Cmd::Register { pseudo: "Fox".into(), password: mdp.into() });
    let (mut coffre, mut cle) = (None, None);
    wait_for(&pc, "inscription", |e| {
        match e {
            Event::AccountBackup { vault, .. } => coffre = Some(vault.clone()),
            Event::Identity(id) => cle = Some(id.clone()),
            _ => {}
        }
        matches!(e, Event::LoggedIn { .. })
    });
    let (coffre, cle) = (coffre.expect("coffre"), cle.expect("clé du compte"));
    let pk = cle.verifying_key().to_bytes();
    let portable = Client::spawn(rb.addr.to_string(), Some(rb.public));
    portable.send(connexion("Fox", mdp, None, Some(coffre.clone())));
    match wait_for(&portable, "copie sur le portable", |e| matches!(e, Event::LoggedIn { .. })) {
        Event::LoggedIn { totp, .. } => assert!(!totp),
        _ => unreachable!(),
    }
    drop(portable);

    // Il active sa double authentification sur son PC : son avis (chez les gardiens de tous) et
    // son secret (pour ses autres appareils) partent au dépôt.
    pc.send(Cmd::TotpBegin);
    let secret = match wait_for(&pc, "secret 2FA", |e| matches!(e, Event::TotpSecret { .. })) {
        Event::TotpSecret { secret, .. } => secret,
        _ => unreachable!(),
    };
    pc.send(Cmd::TotpConfirm(totp::code(&secret, totp::now_step())));
    wait_for(&pc, "2FA activée", |e| matches!(e, Event::TotpOn));
    let adresse_avis = crypto::hex(&depot::adresse(depot::DOUBLE, &pk));
    let a_adresse = |g: &faux::Faux, a: &str| {
        g.etat.lock().unwrap().gardes.values().filter(|ev| minelib_net::nostr::tag(ev, "d") == Some(a)).count()
    };
    until("avis chez les gardiens", || gardiens.iter().all(|g| a_adresse(g, &adresse_avis) == 1));

    // Sur le portable, la copie du relais du portable n'a pas la double authentification : rien
    // n'entre sans elle. Le jeu trouve le secret au dépôt (le coffre est sur ce portable), demande
    // le code, et l'apporte. (Le relais du portable avait lu « pas d'avis » à la connexion d'avant :
    // une demi-heure. Ici, il l'oublie.)
    rb.doubles_oublies();
    let portable = Client::spawn(rb.addr.to_string(), Some(rb.public));
    portable.send(connexion("Fox", mdp, None, Some(coffre.clone())));
    wait_for(&portable, "code demandé sur le portable", |e| {
        assert!(!matches!(e, Event::LoggedIn { .. }), "entré sans la double authentification");
        matches!(e, Event::NeedTotp)
    });
    portable.send(connexion("Fox", mdp, Some(totp::code(&secret, totp::now_step())), Some(coffre.clone())));
    match wait_for(&portable, "portable entré avec le code", |e| matches!(e, Event::LoggedIn { .. } | Event::Error(_))) {
        Event::LoggedIn { totp, .. } => assert!(totp, "la double authentification est sur le relais du portable"),
        e => panic!("{e:?}"),
    }

    // Un téléphone neuf, sans rien de Fox, sur le relais du portable : le code est demandé.
    let telephone = Client::spawn(rb.addr.to_string(), Some(rb.public));
    telephone.send(connexion("Fox", mdp, None, None));
    wait_for(&telephone, "code demandé au téléphone", |e| {
        assert!(!matches!(e, Event::LoggedIn { .. }), "entré sans la double authentification");
        matches!(e, Event::NeedTotp)
    });

    // Le relais d'un ami a une copie faite sans elle, par un jeu d'avant (comme avant la v522).
    // Un appareil qui n'a ni le coffre ni le secret n'y entre pas, et sait pourquoi ; un jeu
    // d'avant non plus.
    let keys = crypto::derive("Fox", mdp).unwrap();
    let mut c = brut(&rc);
    c.send(&Request::Register {
        pseudo: "Fox".into(),
        pubkey: pk,
        auth: keys.auth,
        vault: coffre.clone(),
        pow: crypto::pow_solve("Fox", &pk, 4),
    })
    .unwrap();
    assert!(matches!(c.recv::<Response>().unwrap(), Response::Registered { .. }));
    c.send(&Request::Login {
        pseudo: "Fox".into(),
        auth: keys.auth,
        totp: None,
        hw: Vec::new(),
        device: None,
    })
    .unwrap();
    match c.recv::<Response>().unwrap() {
        Response::Error { message, .. } => assert!(message.contains("double authentification"), "{message}"),
        r => panic!("un jeu d'avant est entré : {r:?}"),
    }
    let ailleurs = Client::spawn(rc.addr.to_string(), Some(rc.public));
    ailleurs.send(connexion("Fox", mdp, None, None));
    match wait_for(&ailleurs, "refus chez l'ami", |e| matches!(e, Event::Error(_) | Event::LoggedIn { .. } | Event::NeedTotp)) {
        Event::Error(m) => assert!(m.contains("double authentification"), "{m}"),
        e => panic!("{e:?}"),
    }

    // Un compte qui avait sa double authentification avant la v522 (sans avis au dépôt) : le PC
    // qui la garde dans son relais range son avis et son secret à sa connexion suivante.
    let ancien_keys = crypto::derive("Ancien", mdp).unwrap();
    let ancien_id = crypto::new_identity();
    let ancien_pk = ancien_id.verifying_key().to_bytes();
    let mut c = brut(&ra);
    c.send(&Request::Register {
        pseudo: "Ancien".into(),
        pubkey: ancien_pk,
        auth: ancien_keys.auth,
        vault: crypto::seal_identity(&ancien_keys, &ancien_id),
        pow: crypto::pow_solve("Ancien", &ancien_pk, 4),
    })
    .unwrap();
    assert!(matches!(c.recv::<Response>().unwrap(), Response::Registered { .. }));
    c.send(&Request::Login {
        pseudo: "Ancien".into(),
        auth: ancien_keys.auth,
        totp: None,
        hw: Vec::new(),
        device: None,
    })
    .unwrap();
    let Response::Vault { challenge, .. } = c.recv::<Response>().unwrap() else {
        panic!("pas de coffre");
    };
    use ed25519_dalek::Signer;
    c.send(&Request::Prove { signature: ancien_id.sign(&challenge).to_bytes().to_vec() }).unwrap();
    assert!(matches!(reponse(&mut c, |r| matches!(r, Response::Welcome { .. })), Response::Welcome { .. }));
    c.send(&Request::TotpBegin).unwrap();
    let Response::TotpSecret { secret: ancien_secret } = reponse(&mut c, |r| matches!(r, Response::TotpSecret { .. })) else {
        panic!("pas de secret");
    };
    c.send(&Request::TotpConfirm { code: totp::code(&ancien_secret, totp::now_step()) }).unwrap();
    assert!(matches!(reponse(&mut c, |r| matches!(r, Response::TotpOn)), Response::TotpOn));
    let adresse_ancien = crypto::hex(&depot::adresse(depot::DOUBLE, &ancien_pk));
    assert!(gardiens.iter().all(|g| a_adresse(g, &adresse_ancien) == 0), "pas d'avis : un jeu d'avant");
    let export = minelib_relay::export_account(&pc_dir, "Ancien").expect("le relais du PC garde le compte");
    let jeu = Client::spawn(ra.addr.to_string(), Some(ra.public));
    jeu.send(Cmd::MoveHome(Some(minelib_net::client::MoveHome {
        totp: export.totp.clone().expect("sa double authentification"),
        devices: export.devices.clone(),
        official: Vec::new(),
        relay: ra.public,
    })));
    jeu.send(connexion("Ancien", mdp, Some(totp::code(&ancien_secret, totp::now_step() + 1)), None));
    match wait_for(&jeu, "connexion de l'ancien compte", |e| matches!(e, Event::LoggedIn { .. } | Event::Error(_))) {
        Event::LoggedIn { totp, .. } => assert!(totp),
        e => panic!("{e:?}"),
    }
    until("avis de l'ancien compte chez les gardiens", || gardiens.iter().all(|g| a_adresse(g, &adresse_ancien) == 1));
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let avis: Vec<String> = gardiens[0]
        .etat
        .lock()
        .unwrap()
        .gardes
        .values()
        .filter(|ev| minelib_net::nostr::tag(ev, "d") == Some(adresse_ancien.as_str()))
        .map(|ev| serde_json::to_string(ev).unwrap())
        .collect();
    let (_, a) = depot::double_lu(&ancien_pk, now, avis.iter().map(String::as_str)).expect("avis lisible");
    assert!(a.on && a.empreinte == depot::double_empreinte(&ancien_pk, &ancien_secret));
    drop((pc, portable, telephone, ailleurs, jeu));
    let _ = std::fs::remove_dir_all(dir);
}
