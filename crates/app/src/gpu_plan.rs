//! Répartition simple du travail selon les cartes graphiques présentes.
//!
//! | carte qui dessine        | rendu + reflets | reflets (raytracing) | échelle de rendu (1er lancement) | lumières du jeu   | anticrénelage |
//! |--------------------------|-----------------|----------------------|----------------------------------|-------------------|---------------|
//! | dédiée (NVIDIA, AMD…)    | elle            | 144 fois/s           | 100 %                            | complètes         | complet       |
//! | intégrée au processeur   | elle            | 30 fois/s            | 50 %, son réglage à elle         | au plus simple    | allégé        |
//! | rendu logiciel           | processeur      | 10 fois/s            | 50 %                             | complètes         | complet       |
//!
//! (v448) « Carte intégrée : échelle de rendu, anticrénelage allégé » (Viendax, 5 décembre). Sur
//! la partie graphique intégrée, l'échelle de rendu a son réglage à elle (`echelle_integree`,
//! 50 % au départ), appliqué à chaque lancement : avant, l'échelle n'était choisie qu'au premier
//! lancement, et un PC passé de sa carte dédiée à l'intégrée y gardait 100 % (PC fixe de
//! Viendax, HD 630 à 1 920 × 1 080 : 35 images par seconde, l'anticrénelage seul 12 ms). Et
//! l'anticrénelage y fait moitié moins de lectures (`Renderer::set_aa_economy`).
//!
//! (v384) Lumières du jeu au plus simple : torches et blocs lumineux prennent leur ombre en
//! une lecture et leur teinte par le verre sans suivre le chemin bloc par bloc (voir
//! `Renderer::set_light_economy`) ; les lumières posées dans l'éditeur gardent tout.
//! `MINELIB_ECONOMIE=0|1` l'impose (essais).
//!
//! Une partie graphique intégrée qui s'ajoute à une carte dédiée reste au repos : partager
//! une image entre les deux coûte plus que ce qu'elle rapporte, et sa mémoire est la mémoire
//! vive (voir `gpu_report`). Le processeur (voir `jobs`) : par défaut tous les cœurs font
//! tourner les tâches de fond à la priorité la plus basse, et le thread du jeu et du rendu
//! a une priorité haute : chaque cœur sert d'abord au jeu, le reste de son temps au monde.
//! Option « cœurs réservés » : 1 cœur jeu, 1 pilote, les autres pour les tâches de fond.

use minelib_assets::Options;
use minelib_render::wgpu::DeviceType;
use minelib_render::Renderer;

/// Applique la répartition ; `first_launch` : pas encore d'options enregistrées, on choisit
/// aussi l'échelle de rendu.
pub fn apply(r: &mut Renderer, options: &mut Options, first_launch: bool) {
    let (role, rate, scale) = match r.device_type {
        DeviceType::DiscreteGpu => ("carte dédiée", 144.0, 1.0),
        DeviceType::IntegratedGpu => (
            "partie graphique intégrée",
            30.0,
            minelib_assets::IGPU_SCALE,
        ),
        DeviceType::VirtualGpu => ("carte virtuelle", 60.0, 1.0),
        _ => ("rendu logiciel (processeur)", 10.0, 0.5),
    };
    r.set_raytracing_rate(rate);
    // (v384) « Sur la partie graphique intégrée, avec les lumières ponctuelles, vise 30 FPS au
    // plus bas, 60 en moyenne » : l'éclairage des lumières du jeu à moitié prix là-dessus.
    let economy = light_economy(
        r.device_type,
        std::env::var("MINELIB_ECONOMIE").ok().as_deref(),
    );
    r.set_light_economy(economy);
    // (v448) Et l'anticrénelage allégé, sur la même carte.
    r.set_aa_economy(economy);
    if first_launch && r.device_type != DeviceType::IntegratedGpu {
        options.render_scale = scale;
    }
    // (v448) L'échelle qui vaut pour cette carte (la partie intégrée a la sienne).
    r.set_render_scale(*scale_option(options, r.device_type));
    let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
    let cpu = if crate::jobs::uniform_sharing() {
        format!(
            "{cores} cœurs, tous pour le jeu en priorité et {} tâches de fond à basse priorité",
            crate::jobs::worker_count(cores)
        )
    } else {
        format!(
            "{cores} cœurs (1 jeu + rendu, 1 pilote, {} tâches de fond)",
            crate::jobs::worker_count(cores)
        )
    };
    log::info!(
        "répartition : rendu et reflets sur « {} » ({role}), reflets à chaque image (mode décalé : {rate:.0} fois/s), échelle de rendu {:.0} %, anticrénelage {} ; \
         processeur : {cpu}",
        r.adapter_name,
        r.render_scale() * 100.0,
        if r.aa_economy() { "allégé" } else { "complet" },
    );
}

/// (v448) Le réglage d'échelle de rendu qui vaut pour cette carte : la partie graphique intégrée
/// a le sien (`Options::render_scale_igpu`), les autres le réglage de toujours.
pub fn scale_option(options: &mut Options, kind: DeviceType) -> &mut f32 {
    if kind == DeviceType::IntegratedGpu {
        &mut options.render_scale_igpu
    } else {
        &mut options.render_scale
    }
}

/// (v384) Lumières du jeu au plus simple sur cette carte ? `forced` : `MINELIB_ECONOMIE`.
fn light_economy(kind: DeviceType, forced: Option<&str>) -> bool {
    match forced {
        Some("1") => true,
        Some("0") => false,
        _ => kind == DeviceType::IntegratedGpu,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (v448) L'échelle de rendu de la partie graphique intégrée est un réglage à part.
    #[test]
    fn the_integrated_gpu_has_its_own_render_scale() {
        let mut o = Options::default();
        assert_eq!(o.render_scale, 1.0);
        assert_eq!(
            *scale_option(&mut o, DeviceType::IntegratedGpu),
            minelib_assets::IGPU_SCALE
        );
        assert_eq!(*scale_option(&mut o, DeviceType::DiscreteGpu), 1.0);
        // Réglée sur l'une, l'autre ne bouge pas.
        *scale_option(&mut o, DeviceType::IntegratedGpu) = 0.6;
        assert_eq!((o.render_scale, o.render_scale_igpu), (1.0, 0.6));
        *scale_option(&mut o, DeviceType::Cpu) = 0.75;
        assert_eq!((o.render_scale, o.render_scale_igpu), (0.75, 0.6));
    }

    /// (v384) Au plus simple sur la partie graphique intégrée seulement, sauf si on l'impose.
    #[test]
    fn the_integrated_gpu_lights_the_game_for_less() {
        assert!(light_economy(DeviceType::IntegratedGpu, None));
        assert!(!light_economy(DeviceType::DiscreteGpu, None));
        assert!(!light_economy(DeviceType::Cpu, None));
        assert!(!light_economy(DeviceType::IntegratedGpu, Some("0")));
        assert!(light_economy(DeviceType::DiscreteGpu, Some("1")));
        assert!(light_economy(DeviceType::IntegratedGpu, Some("oui")));
    }
}
