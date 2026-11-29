//! Répartition simple du travail selon les cartes graphiques présentes.
//!
//! | carte qui dessine        | rendu + reflets | reflets (raytracing) | échelle de rendu (1er lancement) | lumières du jeu   |
//! |--------------------------|-----------------|----------------------|----------------------------------|-------------------|
//! | dédiée (NVIDIA, AMD…)    | elle            | 144 fois/s           | 100 %                            | complètes         |
//! | intégrée au processeur   | elle            | 30 fois/s            | 75 %                             | au plus simple    |
//! | rendu logiciel           | processeur      | 10 fois/s            | 50 %                             | complètes         |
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
        DeviceType::IntegratedGpu => ("partie graphique intégrée", 30.0, 0.75),
        DeviceType::VirtualGpu => ("carte virtuelle", 60.0, 1.0),
        _ => ("rendu logiciel (processeur)", 10.0, 0.5),
    };
    r.set_raytracing_rate(rate);
    // (v384) « Sur la partie graphique intégrée, avec les lumières ponctuelles, vise 30 FPS au
    // plus bas, 60 en moyenne » : l'éclairage des lumières du jeu à moitié prix là-dessus.
    r.set_light_economy(light_economy(
        r.device_type,
        std::env::var("MINELIB_ECONOMIE").ok().as_deref(),
    ));
    if first_launch {
        options.render_scale = scale;
        r.set_render_scale(scale);
    }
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
        "répartition : rendu et reflets sur « {} » ({role}), reflets à chaque image (mode décalé : {rate:.0} fois/s), échelle de rendu {:.0} % ; \
         processeur : {cpu}",
        r.adapter_name,
        r.render_scale() * 100.0,
    );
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
