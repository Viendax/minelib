//! (v445) Casque Bluetooth relié à deux appareils (multipoint) : le jeu passe en premier.
//!
//! « En dual Bluetooth, tu peux faire que le jeu prenne la priorité sur le dernier appareil
//! actif ? (C'est chiant si je dois redémarrer mon casque pour que l'autre appareil n'ait plus
//! la priorité) » (Viendax, 5 décembre).
//!
//! Un casque multipoint joue le son d'un seul appareil à la fois : en général celui qui s'est
//! mis à jouer le dernier, et il ne revient pas tout seul au PC. Le jeu, lui, joue sans arrêt
//! (même en silence) : pour le casque, le PC ne « recommence » jamais à jouer. Redémarrer le
//! casque refait sa liaison avec le PC, qui se remet alors à jouer : le casque le prend.
//!
//! Le jeu fait la même chose sans toucher au casque : il demande à Windows de couper puis de
//! refaire la liaison Bluetooth de sa sortie son (les commandes « Déconnecter » et
//! « Connecter » du panneau Son de Windows : `KSPROPERTY_ONESHOT_DISCONNECT`, puis
//! `KSPROPERTY_ONESHOT_RECONNECT`, sur le filtre du pilote du casque, trouvé par la topologie
//! de la sortie). Aucun réglage de Windows n'est changé, l'autre appareil reste relié au
//! casque, et rien d'autre que cette sortie n'est touché. Pendant la coupure (1 à 3 s), le son
//! des autres programmes du PC passe par la sortie suivante de Windows ; celui du jeu attend
//! le casque (`audio::hold_output`). Ce que fait le casque ensuite dépend de lui : chaque
//! étape et ses durées vont au journal.
//!
//! Paramètres → Son, « Casque Bluetooth prioritaire » : mis à oui, le jeu le fait tout de
//! suite, puis à chaque lancement. Une sortie qui n'est pas un casque Bluetooth ne répond pas
//! à ces commandes : rien n'est fait.

use std::sync::mpsc::{channel, Receiver};

/// Ce qu'a donné une reprise du casque. (Hors de Windows, seul `Failed` sert.)
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(not(windows), allow(dead_code))]
pub enum Reclaim {
    /// Liaison coupée puis refaite : le nom de la sortie, la durée (s).
    Done { name: String, secs: f32 },
    /// La sortie du jeu n'est pas un casque Bluetooth (ou son pilote ne connaît pas ces
    /// commandes) : rien n'a été fait.
    NotBluetooth(String),
    /// Aucune sortie son.
    NoOutput,
    /// Pas fait, ou pas jusqu'au bout : pourquoi.
    Failed(String),
}

impl Reclaim {
    /// La ligne montrée sous le réglage.
    pub fn note(&self) -> String {
        match self {
            Reclaim::Done { name, secs } => {
                format!("« {name} » : liaison refaite en {}.", seconds(*secs))
            }
            Reclaim::NotBluetooth(name) if name.is_empty() => {
                "La sortie son n'est pas un casque Bluetooth : rien à faire.".to_string()
            }
            Reclaim::NotBluetooth(name) => {
                format!("« {name} » n'est pas un casque Bluetooth : rien à faire.")
            }
            Reclaim::NoOutput => "Aucune sortie son.".to_string(),
            Reclaim::Failed(why) => format!("Casque pas repris : {why}."),
        }
    }
}

/// « 2,3 s ».
fn seconds(s: f32) -> String {
    format!("{s:.1} s").replace('.', ",")
}

/// Reprend le casque de la sortie `output` (son nom ; vide : la sortie par défaut de Windows),
/// sur un fil à part (quelques secondes) : le résultat arrive par le canal rendu.
pub fn reclaim(output: String) -> Receiver<Reclaim> {
    let (tx, rx) = channel();
    let spawned = std::thread::Builder::new()
        .name("casque".into())
        .spawn(move || {
            // La sortie du jeu attend le casque ; rouverte à la fin quoi qu'il arrive (`Hold`).
            crate::audio::hold_output(true);
            let r = {
                let _hold = Hold;
                run(&output)
            };
            match &r {
                Reclaim::Done { name, secs } => log::info!(
                    "casque Bluetooth « {name} » : liaison refaite en {secs:.1} s (le son du PC \
                     passe en premier)"
                ),
                Reclaim::NotBluetooth(name) => {
                    log::info!("casque Bluetooth : « {name} » n'en est pas un, rien de fait")
                }
                Reclaim::NoOutput => log::info!("casque Bluetooth : aucune sortie son"),
                Reclaim::Failed(why) => log::warn!("casque Bluetooth : pas repris ({why})"),
            }
            let _ = tx.send(r);
        });
    if let Err(e) = spawned {
        log::warn!("casque Bluetooth : fil impossible à lancer ({e})");
    }
    rx
}

/// Rend la sortie du jeu à la surveillance du son en partant (même sur une panique).
struct Hold;

impl Drop for Hold {
    fn drop(&mut self) {
        crate::audio::hold_output(false);
    }
}

#[cfg(not(windows))]
fn run(_output: &str) -> Reclaim {
    Reclaim::Failed("seulement sous Windows".to_string())
}

#[cfg(windows)]
fn run(output: &str) -> Reclaim {
    win::run(output)
}

#[cfg(windows)]
mod win {
    use super::Reclaim;
    use std::time::{Duration, Instant};
    use windows::core::{Interface, GUID, PCWSTR};
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::Media::Audio::{
        eConsole, eRender, IConnector, IDeviceTopology, IMMDevice, IMMDeviceEnumerator, IPart,
        MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
    };
    use windows::Win32::Media::KernelStreaming::{
        IKsControl, KSIDENTIFIER, KSIDENTIFIER_0, KSIDENTIFIER_0_0, KSPROPERTY_BTAUDIO,
        KSPROPERTY_ONESHOT_DISCONNECT, KSPROPERTY_ONESHOT_RECONNECT, KSPROPERTY_TYPE_GET,
        KSPROPSETID_BtAudio,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CLSCTX_ALL, COINIT_MULTITHREADED,
        STGM_READ,
    };

    /// `PKEY_Device_FriendlyName` : le nom de la sortie (celui que montre le jeu).
    const FRIENDLY_NAME: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0xa45c254e_df1c_4efd_8020_67d146a850e0),
        pid: 14,
    };

    fn name_of(dev: &IMMDevice) -> String {
        unsafe {
            dev.OpenPropertyStore(STGM_READ)
                .and_then(|st| st.GetValue(&FRIENDLY_NAME))
                .map(|v| v.to_string())
                .unwrap_or_default()
        }
    }

    /// La sortie du jeu : celle choisie (son nom), sinon celle par défaut de Windows.
    fn endpoint(en: &IMMDeviceEnumerator, chosen: &str) -> Option<IMMDevice> {
        unsafe {
            if !chosen.is_empty() {
                if let Ok(all) = en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) {
                    for i in 0..all.GetCount().unwrap_or(0) {
                        if let Ok(d) = all.Item(i) {
                            if name_of(&d) == chosen {
                                return Some(d);
                            }
                        }
                    }
                }
            }
            en.GetDefaultAudioEndpoint(eRender, eConsole).ok()
        }
    }

    /// Le filtre du pilote derrière la sortie `dev` : le connecteur de la sortie mène au
    /// sien (topologie de la sortie).
    fn filter(en: &IMMDeviceEnumerator, dev: &IMMDevice) -> Option<IKsControl> {
        unsafe {
            let topo: IDeviceTopology = dev.Activate(CLSCTX_ALL, None).ok()?;
            let conn: IConnector = topo.GetConnector(0).ok()?;
            let other: IConnector = conn.GetConnectedTo().ok()?;
            let part: IPart = other.cast().ok()?;
            let ftopo: IDeviceTopology = part.GetTopologyObject().ok()?;
            let id = ftopo.GetDeviceId().ok()?;
            let fdev = en.GetDevice(PCWSTR(id.0));
            CoTaskMemFree(Some(id.0 as *const core::ffi::c_void));
            fdev.ok()?.Activate(CLSCTX_ALL, None).ok()
        }
    }

    /// Une commande Bluetooth (`KSPROPSETID_BtAudio`) au filtre `ks`.
    fn command(ks: &IKsControl, id: KSPROPERTY_BTAUDIO) -> windows::core::Result<()> {
        let prop = KSIDENTIFIER {
            Anonymous: KSIDENTIFIER_0 {
                Anonymous: KSIDENTIFIER_0_0 {
                    Set: KSPROPSETID_BtAudio,
                    Id: id.0 as u32,
                    Flags: KSPROPERTY_TYPE_GET,
                },
            },
        };
        let mut got = 0u32;
        unsafe {
            ks.KsProperty(
                &prop,
                std::mem::size_of::<KSIDENTIFIER>() as u32,
                std::ptr::null_mut(),
                0,
                &mut got,
            )
        }
    }

    /// Attend que la sortie soit (`active`) ou ne soit plus reliée, au plus `limit`.
    fn wait(dev: &IMMDevice, active: bool, limit: Duration) -> bool {
        let until = Instant::now() + limit;
        loop {
            let now = unsafe { dev.GetState() }.is_ok_and(|s| s == DEVICE_STATE_ACTIVE);
            if now == active {
                return true;
            }
            if Instant::now() >= until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    pub fn run(output: &str) -> Reclaim {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        let en: IMMDeviceEnumerator =
            match unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) } {
                Ok(e) => e,
                Err(e) => return Reclaim::Failed(format!("sorties son illisibles ({e})")),
            };
        let Some(dev) = endpoint(&en, output) else {
            return Reclaim::NoOutput;
        };
        let name = name_of(&dev);
        let Some(ks) = filter(&en, &dev) else {
            return Reclaim::NotBluetooth(name);
        };
        let t0 = Instant::now();
        // Un pilote qui n'est pas celui d'un casque Bluetooth ne connaît pas ces commandes.
        if let Err(e) = command(&ks, KSPROPERTY_ONESHOT_DISCONNECT) {
            log::info!("casque Bluetooth : « {name} » refuse la coupure ({e})");
            return Reclaim::NotBluetooth(name);
        }
        let cut = wait(&dev, false, Duration::from_secs(4));
        log::info!(
            "casque Bluetooth « {name} » : liaison {} en {:.1} s",
            if cut { "coupée" } else { "pas vue coupée" },
            t0.elapsed().as_secs_f32()
        );
        // Refaite quoi qu'il arrive : jamais un casque laissé coupé du PC. Le filtre est
        // repris par la topologie à chaque essai (il a pu changer pendant la coupure).
        let mut last = String::new();
        for attempt in 0..4 {
            if attempt > 0 {
                std::thread::sleep(Duration::from_millis(700));
            }
            let ks = if attempt == 0 { Some(ks.clone()) } else { filter(&en, &dev) };
            let Some(ks) = ks else {
                last = "pilote du casque introuvable".to_string();
                continue;
            };
            match command(&ks, KSPROPERTY_ONESHOT_RECONNECT) {
                Ok(()) if wait(&dev, true, Duration::from_secs(8)) => {
                    return Reclaim::Done {
                        name,
                        secs: t0.elapsed().as_secs_f32(),
                    };
                }
                Ok(()) => last = "le casque n'a pas répondu à temps".to_string(),
                Err(e) => last = e.to_string(),
            }
            log::warn!("casque Bluetooth « {name} » : liaison pas refaite ({last}), nouvel essai");
        }
        Reclaim::Failed(format!(
            "liaison coupée mais pas refaite ({last}) : reconnecte-le dans Windows"
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_outcome_says_what_happened() {
        let done = Reclaim::Done {
            name: "WH-1000XM4".into(),
            secs: 2.34,
        };
        assert_eq!(done.note(), "« WH-1000XM4 » : liaison refaite en 2,3 s.");
        assert!(Reclaim::NotBluetooth("Haut-parleurs".into())
            .note()
            .contains("n'est pas un casque Bluetooth"));
        assert!(Reclaim::NotBluetooth(String::new()).note().starts_with("La sortie son"));
        assert_eq!(Reclaim::NoOutput.note(), "Aucune sortie son.");
        assert!(Reclaim::Failed("x".into()).note().contains("pas repris : x"));
    }

    /// Hors de Windows : rien n'est touché, on le dit.
    #[cfg(not(windows))]
    #[test]
    fn only_windows_does_it() {
        let rx = reclaim(String::new());
        let r = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        assert_eq!(r, Reclaim::Failed("seulement sous Windows".to_string()));
    }
}
