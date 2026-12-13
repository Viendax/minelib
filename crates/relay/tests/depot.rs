//! (Dépôt, secours) De bout en bout, avec le vrai client du jeu, des relais qui ne se
//! connaissent pas et de faux gardiens du dehors (dont un qui ne suit pas les effacements) : le
//! skin d'un joueur et son compte le suivent sur un relais qui ne l'a jamais vu, par sa clé de
//! secours ; une clé remplacée ne sert plus, nulle part.
//!
//! (Un fichier d'essai à lui : la version du jeu et les réglages du dépôt valent pour tout le
//! programme.)

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use minelib_net::client::{Client, Cmd, Event, Secret};
use minelib_net::depot::{self, Point};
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

/// Un skin compact n° 1 minimal : ce que le relais tient pour un skin.
fn skin(n: u8) -> Vec<u8> {
    let mut s = minelib_net::proto::SKIN_COMPACT.to_vec();
    s.extend([0, n, n, n, n, n, n, n, n]);
    s
}

#[test]
fn a_skin_and_an_account_follow_their_owner_through_the_recovery_key() {
    use minelib_net::totp;
    minelib_net::client::GAME_VERSION.store(377, Ordering::Relaxed);
    minelib_relay::set_depot_outside(true);
    let dir = std::env::temp_dir().join(format!("minelib-depot-bout-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let gardiens = [faux::lance(), faux::lance(), faux::lance(), faux::lance()];
    // Un gardien ne suit pas les demandes d'effacement (au vrai, un sur dix). (v511 : le
    // deuxième, un des trois qui gardent les objets ; le quatrième n'en reçoit pas.)
    gardiens[1].etat.lock().unwrap().sourd = true;
    let points: Vec<Point> = gardiens
        .iter()
        .zip(["a", "b", "c", "d"])
        .map(|(g, groupe)| Point { url: Box::leak(g.url.clone().into_boxed_str()), pays: "", groupe })
        .collect();
    let (r1, r2) = (relais(&dir.join("r1"), &points), relais(&dir.join("r2"), &points));
    let mdp = "un mot de passe assez long";

    // Fox crée son compte sur le premier relais, y met son skin, active la double
    // authentification : une clé de secours lui est donnée.
    let fox = Client::spawn(r1.addr.to_string(), Some(r1.public));
    fox.send(Cmd::Register { pseudo: "Fox".into(), password: mdp.into() });
    let mut cle_compte = None;
    let empreinte = match wait_for(&fox, "inscription", |e| {
        if let Event::Identity(id) = e {
            cle_compte = Some(id.clone());
        }
        matches!(e, Event::LoggedIn { .. })
    }) {
        Event::LoggedIn { fingerprint, .. } => fingerprint,
        _ => unreachable!(),
    };
    // (v522) L'avis de sa double authentification et son secret, à leurs adresses : comptés à
    // part (`hors_double`).
    let cle_compte = cle_compte.expect("clé du compte");
    let pk = cle_compte.verifying_key().to_bytes();
    let adresse_avis = minelib_net::crypto::hex(&depot::adresse(depot::DOUBLE, &pk));
    let adresse_secret = minelib_net::crypto::hex(&depot::adresse(
        depot::DOUBLE_SECRET,
        &depot::double_secret_sujet(&cle_compte.to_bytes()),
    ));
    let a_adresse = |g: &faux::Faux, a: &str| {
        g.etat
            .lock()
            .unwrap()
            .gardes
            .values()
            .filter(|ev| minelib_net::nostr::tag(ev, "d") == Some(a))
            .count()
    };
    let hors_double = |g: &faux::Faux| {
        let n = g.etat.lock().unwrap().gardes.len();
        n - a_adresse(g, &adresse_avis) - a_adresse(g, &adresse_secret)
    };
    fox.send(Cmd::SkinPut(skin(7)));
    fox.send(Cmd::TotpBegin);
    let secret = match wait_for(&fox, "secret 2FA", |e| matches!(e, Event::TotpSecret { .. })) {
        Event::TotpSecret { secret, .. } => secret,
        _ => unreachable!(),
    };
    let pas = totp::now_step();
    fox.send(Cmd::TotpConfirm(totp::code(&secret, pas)));
    let cle1 = match wait_for(&fox, "première clé de secours", |e| matches!(e, Event::RecoveryKey(_))) {
        Event::RecoveryKey(Secret(k)) => k,
        _ => unreachable!(),
    };
    assert_eq!(cle1.len(), 29, "{cle1}");
    assert_eq!(format!("{:?}", Event::RecoveryKey(Secret(cle1.clone()))), "RecoveryKey(Secret(…))", "jamais dans un journal");
    // Deux objets scellés (le skin, la sauvegarde de secours), posés chez les gardiens.
    // (v511) Chez trois gardiens, pas plus : « mets 3 au cas où ». (v522) Et l'avis de la double
    // authentification du compte, chez ses gardiens à lui (les mêmes pour tous : `DOUBLE_COPIES`,
    // ici les quatre), et son secret pour ses autres appareils (chez trois).
    until("objets rangés au dépôt du premier relais", || r1.depot_place().0 == 4);
    until("objets posés chez trois gardiens", || gardiens[..3].iter().all(|g| hors_double(g) == 2));
    assert_eq!(hors_double(&gardiens[3]), 0, "le quatrième n'a rien reçu de plus que l'avis");
    until("avis de double authentification chez les quatre", || gardiens.iter().all(|g| a_adresse(g, &adresse_avis) == 1));
    until("son secret chez trois gardiens", || gardiens.iter().filter(|g| a_adresse(g, &adresse_secret) == 1).count() == 3);
    // Ce que voient les gardiens ne dit rien : ni pseudo, ni skin, ni clé.
    for g in &gardiens {
        for ev in g.etat.lock().unwrap().gardes.values() {
            let vu = serde_json::to_string(ev).unwrap();
            assert!(!vu.contains("Fox") && ev.content.len() % 4 == 0 && ev.tags.len() == 2, "{vu}");
        }
    }

    // Une nouvelle clé, avec un code de la double authentification : l'ancienne ne vaut plus.
    // Sa sauvegarde est effacée chez les gardiens ; celui qui ne suit pas l'effacement garde la
    // demande à côté d'elle.
    fox.send(Cmd::RecoveryNew { code: Some(totp::code(&secret, pas + 1)) });
    let cle2 = match wait_for(&fox, "nouvelle clé de secours", |e| matches!(e, Event::RecoveryKey(_))) {
        Event::RecoveryKey(Secret(k)) => k,
        _ => unreachable!(),
    };
    assert_ne!(cle1, cle2);
    until("ancienne sauvegarde effacée chez les gardiens qui suivent", || {
        hors_double(&gardiens[0]) == 2 && hors_double(&gardiens[2]) == 2 && hors_double(&gardiens[1]) == 4
    });
    assert_eq!(hors_double(&gardiens[3]), 0, "le quatrième n'a toujours rien de plus");

    // Sur le premier relais, qui connaît Fox : l'ancienne clé ne trouve plus rien ; la nouvelle
    // lui donne un nouveau mot de passe, et retire sa double authentification (téléphone perdu).
    let perdu = Client::spawn(r1.addr.to_string(), Some(r1.public));
    perdu.send(Cmd::Recover { key: Secret(cle1.clone()), password: Secret("un nouveau mot de passe".into()) });
    match wait_for(&perdu, "ancienne clé refusée", |e| matches!(e, Event::Error(_))) {
        Event::Error(m) => assert!(m.contains("Aucune sauvegarde"), "{m}"),
        _ => unreachable!(),
    }
    perdu.send(Cmd::Recover { key: Secret(cle2.to_lowercase().replace('-', " ")), password: Secret("un nouveau mot de passe".into()) });
    assert!(matches!(
        wait_for(&perdu, "compte retrouvé ici", |e| matches!(e, Event::Recovered { .. })),
        Event::Recovered { reset: true, .. }
    ));
    match wait_for(&perdu, "connexion après secours", |e| matches!(e, Event::LoggedIn { .. })) {
        Event::LoggedIn { pseudo, totp, fingerprint } => {
            assert_eq!((pseudo.as_str(), totp, fingerprint.as_str()), ("Fox", false, empreinte.as_str()));
        }
        _ => unreachable!(),
    }
    // (v522) Sa double authentification est retirée : son avis le dit chez ses gardiens (les
    // autres relais ne la demandent plus), et son secret en est effacé chez ceux qui suivent les
    // effacements.
    let avis_de = |g: &faux::Faux| -> Option<bool> {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        let json: Vec<String> = g
            .etat
            .lock()
            .unwrap()
            .gardes
            .values()
            .filter(|ev| minelib_net::nostr::tag(ev, "d") == Some(adresse_avis.as_str()))
            .map(|ev| serde_json::to_string(ev).unwrap())
            .collect();
        depot::double_lu(&pk, now, json.iter().map(String::as_str)).map(|(_, a)| a.on)
    };
    until("avis « retirée » chez ses gardiens", || gardiens.iter().all(|g| avis_de(g) == Some(false)));
    until("son secret effacé chez ceux qui suivent", || {
        a_adresse(&gardiens[0], &adresse_secret) == 0 && a_adresse(&gardiens[2], &adresse_secret) == 0
    });
    // L'ancien mot de passe ne sert plus ; la clé non plus, sur ce relais (une seule fois).
    let vieux = Client::spawn(r1.addr.to_string(), Some(r1.public));
    vieux.send(Cmd::Login { pseudo: "Fox".into(), password: mdp.into(), totp: None, backup: None, device: None });
    wait_for(&vieux, "ancien mot de passe refusé", |e| matches!(e, Event::Error(_)));
    let encore = Client::spawn(r1.addr.to_string(), Some(r1.public));
    encore.send(Cmd::Recover { key: Secret(cle2.clone()), password: Secret("encore un autre mot de passe".into()) });
    match wait_for(&encore, "clé déjà servie", |e| matches!(e, Event::Error(_))) {
        Event::Error(m) => assert!(m.contains("refusée"), "{m}"),
        _ => unreachable!(),
    }

    // Le premier relais disparaît. Sur le second, personne ne connaît Fox, et ce « PC » n'a
    // rien de lui : l'ancienne clé ne trouve rien (le gardien sourd rend la sauvegarde, mais
    // avec sa demande d'effacement) ; la nouvelle l'y inscrit, avec la même clé de compte.
    drop((fox, perdu, vieux, encore));
    r1.stop();
    let ailleurs = Client::spawn(r2.addr.to_string(), Some(r2.public));
    ailleurs.send(Cmd::Recover { key: Secret(cle1.clone()), password: Secret("mot de passe d'ailleurs".into()) });
    match wait_for(&ailleurs, "ancienne clé refusée ailleurs", |e| matches!(e, Event::Error(_))) {
        Event::Error(m) => assert!(m.contains("Aucune sauvegarde"), "{m}"),
        _ => unreachable!(),
    }
    ailleurs.send(Cmd::Recover { key: Secret(cle2.clone()), password: Secret("mot de passe d'ailleurs".into()) });
    assert!(matches!(
        wait_for(&ailleurs, "compte inscrit ailleurs", |e| matches!(e, Event::Recovered { .. })),
        Event::Recovered { reset: false, .. }
    ));
    let mut coffre = None;
    match wait_for(&ailleurs, "connexion ailleurs", |e| {
        if let Event::AccountBackup { vault, .. } = e {
            coffre = Some(vault.clone());
        }
        matches!(e, Event::LoggedIn { .. })
    }) {
        Event::LoggedIn { pseudo, fingerprint, .. } => assert_eq!((pseudo.as_str(), fingerprint.as_str()), ("Fox", empreinte.as_str())),
        _ => unreachable!(),
    }
    assert!(coffre.is_some(), "le coffre est rendu au jeu, pour qu'il le garde sur ce PC");

    // Un autre joueur du second relais demande le skin de Fox : le relais va le chercher chez
    // les gardiens (une première réponse vide, puis le skin).
    let autre = Client::spawn(r2.addr.to_string(), Some(r2.public));
    autre.send(Cmd::Register { pseudo: "Haumax".into(), password: "un autre mot de passe".into() });
    wait_for(&autre, "second joueur", |e| matches!(e, Event::LoggedIn { .. }));
    let t0 = Instant::now();
    loop {
        autre.send(Cmd::SkinGet("Fox".into()));
        let e = wait_for(&autre, "skin de Fox", |e| matches!(e, Event::Skin { pseudo, .. } if pseudo == "Fox"));
        if matches!(&e, Event::Skin { png, .. } if *png == skin(7)) {
            break;
        }
        assert!(t0.elapsed() < Duration::from_secs(60), "le skin de Fox n'est pas arrivé");
        std::thread::sleep(Duration::from_millis(500));
    }

    // Une clé mal tapée ne part même pas.
    let mal = Client::spawn(r2.addr.to_string(), Some(r2.public));
    mal.send(Cmd::Recover { key: Secret("ABCD-EFGH".into()), password: Secret("un mot de passe assez long".into()) });
    match wait_for(&mal, "clé illisible", |e| matches!(e, Event::Error(_))) {
        Event::Error(m) => assert!(m.contains("illisible"), "{m}"),
        _ => unreachable!(),
    }
    let _ = std::fs::remove_dir_all(dir);
}
