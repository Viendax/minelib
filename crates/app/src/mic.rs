//! (v388) Micro : un objet qu'on tient en main (« un micro et un bloc de haut-parleur ; si
//! j'ai le micro dans les mains, je peux clic molette pour l'allumer, un voyant passe de rouge à
//! vert dessus », Viendax, 29 novembre). Allumé, quand on parle, les haut-parleurs à portée de
//! soi (`pa::SPEAKER_REACH` : la distance des machines de la télé, 16 blocs avant la v493)
//! diffusent sa voix, deux fois plus loin, comme une sonorisation de scène (voir
//! `pa.rs`). La molette règle son volume tant qu'il est allumé (50 % au départ) ; éteint, elle
//! change d'objet comme d'habitude. Un modèle en volume, comme la lampe torche (mêmes places :
//! en main, en F5, dans les miroirs, chez les autres joueurs, au sol).

use glam::{Mat4, Vec3};
use minelib_render::VmVertex;

/// Couleurs (sRGB) : manche, bague, grille (et ses mailles plus sombres), interrupteur, voyant
/// éteint (rouge) et allumé (vert).
pub const BODY: [u8; 3] = [30, 30, 34];
const BAND: [u8; 3] = [86, 88, 96];
pub const GRILLE: [u8; 3] = [178, 180, 188];
const MESH: [u8; 3] = [132, 134, 142];
const SWITCH: [u8; 3] = [18, 18, 20];
pub const LED_OFF: [u8; 3] = [210, 32, 28];
pub const LED_ON: [u8; 3] = [40, 230, 70];

/// Un pavé du micro : coins (seizièmes de bloc), couleur sRGB, lumineux.
pub type Part = crate::flashlight::Part;

/// Pavés du micro debout (la grille en haut, sur +y ; le même gabarit que la lampe torche, pour
/// être tenu comme elle) : un manche qui s'évase vers la tête, l'interrupteur et son voyant sur
/// le côté, une bague, la grille ronde (trois étages) et ses mailles.
pub fn parts(on: bool) -> [Part; 10] {
    [
        // Manche : étroit au bout, plus large sous la tête.
        ([6.7, 0.0, 6.7], [9.3, 3.0, 9.3], BODY, false),
        ([6.4, 3.0, 6.4], [9.6, 6.5, 9.6], BODY, false),
        ([6.1, 6.5, 6.1], [9.9, 9.5, 9.9], BODY, false),
        // L'interrupteur, et son voyant au-dessus (rouge éteint, vert allumé, qui brille).
        ([7.2, 4.2, 9.5], [8.8, 5.8, 10.05], SWITCH, false),
        (
            [7.55, 6.2, 9.8],
            [8.45, 6.9, 10.15],
            if on { LED_ON } else { LED_OFF },
            on,
        ),
        // Bague sous la grille.
        ([5.7, 9.5, 5.7], [10.3, 10.3, 10.3], BAND, false),
        // La grille : une boule (trois étages), ses mailles en ceinture.
        ([5.0, 10.3, 5.0], [11.0, 13.2, 11.0], GRILLE, false),
        ([4.9, 11.4, 4.9], [11.1, 12.1, 11.1], MESH, false),
        ([5.6, 13.2, 5.6], [10.4, 14.2, 10.4], GRILLE, false),
        ([6.4, 14.2, 6.4], [9.6, 14.7, 9.6], GRILLE, false),
    ]
}

fn lin(c: [u8; 3]) -> [f32; 3] {
    c.map(|v| (v as f32 / 255.0).powf(2.2))
}

/// Micro en triangles de la vue à la première personne (`mvp` : du repère du bloc, 0..1,
/// micro debout sur +y, vers l'écran).
pub fn model(out: &mut Vec<VmVertex>, mvp: Mat4, light: [f32; 3], on: bool) {
    for (a, b, c, glow) in parts(on) {
        crate::hand::push_box(
            out,
            mvp,
            Vec3::from(a) / 16.0,
            Vec3::from(b) / 16.0,
            None,
            lin(c),
            light,
            glow,
        );
    }
}

/// Icône d'inventaire : le micro en 3D, penché, voyant rouge, centré en (`cx`, `cy`), haut
/// d'environ `size` pixels.
pub fn icon(cx: f32, cy: f32, size: f32) -> Vec<VmVertex> {
    let k = size / 1.0;
    let m = Mat4::from_translation(Vec3::new(cx, cy, 0.6))
        * Mat4::from_scale(Vec3::new(k, -k, 0.02))
        * Mat4::from_rotation_z(-0.7)
        * Mat4::from_rotation_x(0.45)
        * Mat4::from_rotation_y(-std::f32::consts::FRAC_PI_4)
        * Mat4::from_translation(Vec3::new(-0.5, -0.46, -0.5));
    let mut out = Vec::new();
    model(&mut out, m, [1.0; 3], false);
    out
}

/// Crans du volume (10 % chacun) : `minelib_net::voice::MIC_STEPS`.
pub const STEPS: u8 = minelib_net::voice::MIC_STEPS;
/// « Son du micro par défaut à 50 % » : le cran de départ.
pub const DEFAULT_STEP: u8 = 5;

/// Fichier du volume gardé (`.minelib/micro_volume`).
const VOLUME_FILE: &str = "micro_volume";

/// Le volume gardé (cran 0 à `STEPS`), sinon 50 %.
pub fn saved_step() -> u8 {
    std::fs::read_to_string(minelib_assets::data_dir().join(VOLUME_FILE))
        .ok()
        .and_then(|s| s.trim().parse::<u8>().ok())
        .map_or(DEFAULT_STEP, |s| s.min(STEPS))
}

pub fn save_step(step: u8) {
    if let Err(e) = std::fs::write(
        minelib_assets::data_dir().join(VOLUME_FILE),
        step.min(STEPS).to_string(),
    ) {
        log::warn!("micro : volume pas enregistré ({e})");
    }
}

/// « Si je scroll vers le bas avec le micro allumé, ça baisse le son ; vers le haut, ça
/// l'augmente » : le cran après un cran de molette (`scroll` > 0 : vers le haut).
pub fn stepped(step: u8, scroll: f32) -> u8 {
    if scroll > 0.0 {
        (step + 1).min(STEPS)
    } else if scroll < 0.0 {
        step.saturating_sub(1)
    } else {
        step
    }
}

/// Le volume d'un cran (0 à 1).
pub fn volume(step: u8) -> f32 {
    f32::from(step.min(STEPS)) / f32::from(STEPS)
}

/// (v493) La ligne sous le viseur quand le micro s'allume : son volume, et combien de
/// haut-parleurs vont diffuser la voix d'ici (ceux à `pa::SPEAKER_REACH` blocs).
pub fn on_note(volume: f32, speakers: usize) -> String {
    on_note_in(crate::i18n::current(), volume, speakers)
}

/// La même, dans la langue `lang` (`i18n`).
fn on_note_in(lang: usize, volume: f32, speakers: usize) -> String {
    use crate::i18n::{with_n_in, word_in};
    let tail = match speakers {
        0 => with_n_in(
            lang,
            "aucun haut-parleur à {n} blocs",
            &format!("{:.0}", crate::pa::SPEAKER_REACH),
        ),
        1 => word_in(lang, "1 haut-parleur le diffuse"),
        n => with_n_in(lang, "{n} haut-parleurs le diffusent", &n.to_string()),
    };
    let sep = if lang == 0 { " : " } else { ": " };
    format!(
        "{}{sep}{:.0} %, {tail}",
        word_in(lang, "Micro allumé"),
        volume * 100.0
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (v493) La ligne du micro qu'on allume dit combien de haut-parleurs vont diffuser la
    /// voix, et la distance (celle des machines de la télé) quand il n'y en a aucun.
    #[test]
    fn turning_the_mic_on_says_how_many_speakers_will_broadcast() {
        assert_eq!(
            on_note_in(0, 0.5, 0),
            format!(
                "Micro allumé : 50 %, aucun haut-parleur à {:.0} blocs",
                crate::machines::HEAR
            )
        );
        assert_eq!(
            on_note_in(0, 0.5, 1),
            "Micro allumé : 50 %, 1 haut-parleur le diffuse"
        );
        assert_eq!(
            on_note_in(0, 1.0, 3),
            "Micro allumé : 100 %, 3 haut-parleurs le diffusent"
        );
        // En anglais : tout est traduit.
        assert!(
            on_note_in(1, 1.0, 3).ends_with("100 %, 3 speakers broadcast it"),
            "{}",
            on_note_in(1, 1.0, 3)
        );
    }

    /// Le micro tient dans sa case (comme la lampe torche, pour être tenu comme elle) ; son
    /// voyant est rouge éteint, vert allumé (et brille) ; la molette règle son volume par
    /// crans de 10 %, de 0 à 100 %, 50 % au départ.
    #[test]
    fn the_mic_has_a_red_or_green_light_and_ten_volume_steps() {
        for on in [false, true] {
            let p = parts(on);
            for (a, b, _, _) in &p {
                assert!(a[1] < b[1] && a[1] >= 0.0 && b[1] <= 16.0, "{a:?} {b:?}");
                for k in [0, 2] {
                    assert!(a[k] < b[k] && a[k] >= 4.0 && b[k] <= 12.0, "{a:?} {b:?}");
                }
            }
            let leds: Vec<_> = p.iter().filter(|q| q.2 == LED_ON || q.2 == LED_OFF).collect();
            assert_eq!(leds.len(), 1);
            assert_eq!(leds[0].2, if on { LED_ON } else { LED_OFF });
            assert_eq!(leds[0].3, on, "il brille allumé");
        }
        assert_eq!(volume(DEFAULT_STEP), 0.5);
        assert_eq!(stepped(5, 1.0), 6);
        assert_eq!(stepped(5, -1.0), 4);
        assert_eq!(stepped(STEPS, 1.0), STEPS);
        assert_eq!(stepped(0, -1.0), 0);
        assert_eq!(volume(STEPS), 1.0);
        let mut v = Vec::new();
        model(&mut v, Mat4::IDENTITY, [1.0; 3], true);
        assert!(!v.is_empty());
        assert!(!icon(10.0, 10.0, 16.0).is_empty());
    }
}
