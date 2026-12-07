//! (Propriétaire) De bout en bout, avec le vrai client du jeu : les actes du propriétaire,
//! signés par sa clé et envoyés par une connexion où aucun compte ne se connecte. Donner le
//! droit de certifier à un joueur (la liste, signée par la clé, va au dépôt), la liste des
//! passeurs, et le refus d'une clé que le jeu ne connaît pas.
//!
//! (Un fichier d'essai à lui : la clé d'essai du propriétaire vaut pour tout le programme.)

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use minelib_net::client::{Client, Cmd, Event, OwnerCmd};
use minelib_net::ed25519_dalek::SigningKey;

fn wait_for(c: &Client, what: &str, mut pred: impl FnMut(&Event) -> bool) -> Event {
    let t0 = Instant::now();
    loop {
        while let Some(e) = c.poll() {
            if pred(&e) {
                return e;
            }
        }
        assert!(t0.elapsed() < Duration::from_secs(60), "{what} : rien après 60 s");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn the_owner_acts_by_key_through_a_connection_that_names_no_account() {
    minelib_net::client::GAME_VERSION.store(377, Ordering::Relaxed);
    let proprio = SigningKey::from_bytes(&[42; 32]);
    minelib_net::proto::add_owner_key_for_tests(proprio.verifying_key().to_bytes());
    let dir = std::env::temp_dir().join(format!("minelib-proprio-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let r = minelib_relay::start(minelib_relay::Config {
        dir: dir.clone(),
        bind: "127.0.0.1:0".into(),
        pow_bits: 4,
        name: "essai".into(),
    })
    .unwrap();
    // Le propriétaire joue sous un pseudo quelconque : rien ne le relie à sa clé.
    let chef = Client::spawn(r.addr.to_string(), Some(r.public));
    chef.send(Cmd::Register { pseudo: "Quelconque".into(), password: "un mot de passe assez long".into() });
    wait_for(&chef, "compte du propriétaire", |e| matches!(e, Event::LoggedIn { .. }));
    let joueur = Client::spawn(r.addr.to_string(), Some(r.public));
    joueur.send(Cmd::Register { pseudo: "Joueur".into(), password: "un autre mot de passe".into() });
    wait_for(&joueur, "joueur", |e| matches!(e, Event::LoggedIn { .. }));
    joueur.send(Cmd::CertifRight);
    assert!(matches!(wait_for(&joueur, "pas de droit", |e| matches!(e, Event::CertifRight(_))), Event::CertifRight(false)));

    // Le droit de certifier, donné au joueur par un acte du propriétaire.
    chef.send(Cmd::Owner { key: proprio.clone(), act: OwnerCmd::Delegate { pseudo: "Joueur".into(), on: true } });
    match wait_for(&chef, "droit donné", |e| matches!(e, Event::CertifPlayer { .. } | Event::Error(_))) {
        Event::CertifPlayer { pseudo, on, total } => assert_eq!((pseudo.as_str(), on, total), ("Joueur", true, 1)),
        e => panic!("{e:?}"),
    }
    joueur.send(Cmd::CertifRight);
    assert!(matches!(wait_for(&joueur, "droit reçu", |e| matches!(e, Event::CertifRight(_))), Event::CertifRight(true)));
    // Le relais le laisse certifier : il refuse seulement une carte qui n'est pas dans la liste
    // (pas « commande réservée »).
    joueur.send(Cmd::MapCertify { sig: [9; 32], on: true });
    match wait_for(&joueur, "certification", |e| matches!(e, Event::Error(_) | Event::MapCertified { .. })) {
        Event::Error(m) => assert!(m.contains("pas dans la liste FPS"), "{m}"),
        e => panic!("{e:?}"),
    }
    // Retiré : il ne peut plus.
    chef.send(Cmd::Owner { key: proprio.clone(), act: OwnerCmd::Delegate { pseudo: "Joueur".into(), on: false } });
    match wait_for(&chef, "droit retiré", |e| matches!(e, Event::CertifPlayer { .. } | Event::Error(_))) {
        Event::CertifPlayer { on, total, .. } => assert_eq!((on, total), (false, 0)),
        e => panic!("{e:?}"),
    }
    joueur.send(Cmd::MapCertify { sig: [9; 32], on: true });
    match wait_for(&joueur, "plus de droit", |e| matches!(e, Event::Error(_) | Event::MapCertified { .. })) {
        Event::Error(m) => assert!(m.contains("réservée"), "{m}"),
        e => panic!("{e:?}"),
    }

    // Une certification par le propriétaire passe la signature (la carte n'est pas listée ici).
    chef.send(Cmd::Owner { key: proprio.clone(), act: OwnerCmd::Certify { sig: [9; 32], on: true } });
    match wait_for(&chef, "certification du propriétaire", |e| matches!(e, Event::Error(_) | Event::MapCertified { .. })) {
        Event::Error(m) => assert!(m.contains("pas dans la liste FPS"), "{m}"),
        e => panic!("{e:?}"),
    }
    // La liste des passeurs de confiance.
    chef.send(Cmd::Owner { key: proprio.clone(), act: OwnerCmd::PasseurList });
    match wait_for(&chef, "liste des passeurs", |e| matches!(e, Event::ServerAdmin(_) | Event::Error(_))) {
        Event::ServerAdmin(t) => assert!(t.contains("Passeurs de confiance"), "{t}"),
        e => panic!("{e:?}"),
    }
    // Une clé que le jeu ne connaît pas (même sous le pseudo d'avant) : refusée.
    let intrus = SigningKey::from_bytes(&[7; 32]);
    joueur.send(Cmd::Owner { key: intrus, act: OwnerCmd::PasseurList });
    match wait_for(&joueur, "clé inconnue", |e| matches!(e, Event::ServerAdmin(_) | Event::Error(_))) {
        Event::Error(m) => assert!(m.contains("signature"), "{m}"),
        e => panic!("{e:?}"),
    }
    r.stop();
    let _ = std::fs::remove_dir_all(dir);
}

/// (v464) La reprise, sans rien demander : ce que le compte du propriétaire faisait en son nom
/// avant que sa clé soit inscrite dans le jeu (le joueur à qui il donnait le droit de certifier,
/// la carte qu'il certifiait, dans ses listes signées au dépôt) entre dans les listes de la
/// clé, par des actes du propriétaire ; une seconde fois, il n'y a plus rien à reprendre.
#[test]
fn the_owner_key_takes_over_what_the_account_did_in_his_name() {
    // (v469) La clé du propriétaire est inscrite dans le jeu : cet essai rejoue le passage du
    // pseudo à la clé, quand le compte certifiait encore à son nom.
    minelib_net::proto::owner_by_pseudo_for_tests();
    minelib_net::client::GAME_VERSION.store(377, Ordering::Relaxed);
    let proprio = SigningKey::from_bytes(&[42; 32]);
    minelib_net::proto::add_owner_key_for_tests(proprio.verifying_key().to_bytes());
    let dir = std::env::temp_dir().join(format!("minelib-proprio-reprise-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let r = minelib_relay::start(minelib_relay::Config {
        dir: dir.clone(),
        bind: "127.0.0.1:0".into(),
        pow_bits: 4,
        name: "essai".into(),
    })
    .unwrap();
    // « Fox » : le compte qui certifie tant que la clé n'est pas inscrite.
    let fox = Client::spawn(r.addr.to_string(), Some(r.public));
    fox.send(Cmd::Register { pseudo: minelib_net::proto::CERTIFIER.into(), password: "un mot de passe assez long".into() });
    wait_for(&fox, "compte du propriétaire", |e| matches!(e, Event::LoggedIn { .. }));
    let joueur = Client::spawn(r.addr.to_string(), Some(r.public));
    joueur.send(Cmd::Register { pseudo: "Joueur".into(), password: "un autre mot de passe".into() });
    wait_for(&joueur, "joueur", |e| matches!(e, Event::LoggedIn { .. }));
    let bytes = minelib_net::game::MapPackage {
        seed: 7,
        generator: "procedural2".into(),
        edits: (0..2000u32).map(|i| (i * 7 % 251) as u8).collect(),
        chunks: Vec::new(),
        torches: Vec::new(),
        fps: Default::default(),
    }
    .to_bytes();
    let sig = minelib_net::game::signature(&bytes);
    fox.send(Cmd::UploadMap { sig, name: "Arène".into(), bytes, fps: true });
    wait_for(&fox, "carte envoyée", |e| matches!(e, Event::MapUploaded(s) if *s == sig));
    fox.send(Cmd::MapCertify { sig, on: true });
    wait_for(&fox, "carte certifiée par le compte", |e| matches!(e, Event::CertifsPosted(1)));
    fox.send(Cmd::CertifPlayer { pseudo: "Joueur".into(), on: true });
    match wait_for(&fox, "droit donné par le compte", |e| matches!(e, Event::CertifPlayer { .. } | Event::Error(_))) {
        Event::CertifPlayer { on, total, .. } => assert_eq!((on, total), (true, 1)),
        e => panic!("{e:?}"),
    }
    // La clé reprend tout, puis plus rien n'est à reprendre.
    for want in [(1, 1, 0), (0, 0, 0)] {
        fox.send(Cmd::OwnerAdopt { key: proprio.clone() });
        match wait_for(&fox, "reprise", |e| matches!(e, Event::OwnerAdopted { .. } | Event::Error(_))) {
            Event::OwnerAdopted { rights, maps, failed } => assert_eq!((rights, maps, failed), want),
            e => panic!("{e:?}"),
        }
    }
    r.stop();
    let _ = std::fs::remove_dir_all(dir);
}
