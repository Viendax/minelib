//! Lanceur de Minelib. Il ne contient pas le jeu : il demande à GitHub la dernière version
//! publiée (Releases de `Viendax/minelib`), la télécharge avec une barre de progression si
//! elle est plus récente que celle installée, vérifie son empreinte SHA-256 publiée, puis
//! lance le jeu et se ferme.
//!
//! Le jeu est rangé dans `%APPDATA%\.minelib\bin` (`MINELIB_HOME` pour un autre dossier),
//! avec `version.txt`. GitHub injoignable : la version déjà installée est lancée.

#![cfg_attr(windows, windows_subsystem = "windows")]

use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use anyhow::{anyhow, bail, Context, Result};
use sha2::{Digest, Sha256};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Window, WindowId};

const API: &str = "https://api.github.com/repos/Viendax/minelib/releases/latest";
const PAGE: &str = "https://github.com/Viendax/minelib/releases";

/// (v407) Le logo, fond transparent (`assets/logo/minelib_lanceur.png`, 512 × 512).
const LOGO_PNG: &[u8] = include_bytes!("../../../assets/logo/minelib_lanceur.png");
/// Couleurs du logo, cyan à gauche et magenta à droite : nom du jeu, barre de progression.
const CYAN: u32 = 0x46e1ff;
const MAGENTA: u32 = 0xeb46ff;

/// Une version publiée : numéro, exécutable du jeu, sa taille et son empreinte.
#[derive(Clone, Debug, PartialEq)]
struct Release {
    version: u32,
    url: String,
    size: u64,
    sha256_url: Option<String>,
}

/// Client HTTPS : certificats du système (Windows), pour passer aussi derrière un
/// antivirus ou un réseau d'entreprise qui inspecte les connexions (sinon « certificat
/// inconnu » et le téléchargement échoue).
fn http() -> ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig};
    ureq::Agent::config_builder()
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into()
}

fn parse_tag(tag: &str) -> Option<u32> {
    let t = tag.trim().trim_start_matches(['v', 'V']);
    t.split(['.', '-']).next()?.parse().ok()
}

/// L'exécutable du jeu dans une Release (ni le relais, ni ce lanceur) et son empreinte.
fn parse_release(json: &str) -> Option<Release> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let version = parse_tag(v.get("tag_name")?.as_str()?)?;
    let assets = v.get("assets")?.as_array()?;
    let name_of = |a: &serde_json::Value| {
        a.get("name")
            .and_then(|n| n.as_str())
            .unwrap_or("")
            .to_lowercase()
    };
    let game = assets.iter().find(|a| {
        let n = name_of(a);
        n.ends_with(".exe")
            && n.contains("minelib")
            && !n.contains("relay")
            && !n.contains("launcher")
    })?;
    let exe = name_of(game);
    let sha256_url = assets
        .iter()
        .find(|a| name_of(a) == format!("{exe}.sha256"))
        .and_then(|a| a.get("browser_download_url")?.as_str())
        .map(str::to_string);
    Some(Release {
        version,
        url: game.get("browser_download_url")?.as_str()?.to_string(),
        size: game.get("size").and_then(|s| s.as_u64()).unwrap_or(0),
        sha256_url,
    })
}

fn parse_sha256(text: &str) -> Option<[u8; 32]> {
    let hex = text.split_whitespace().next()?;
    if hex.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(out)
}

/// Ce que dit GitHub.
enum Latest {
    Found(Release),
    /// Aucune version publiée.
    None,
}

/// Que faire, selon la version installée et la réponse de GitHub.
#[derive(Debug, PartialEq)]
enum Plan {
    Download(Release),
    Launch,
    Fail(String),
}

fn plan(installed: Option<u32>, latest: std::result::Result<Latest, String>) -> Plan {
    match (installed, latest) {
        (Some(v), Ok(Latest::Found(r))) if r.version <= v => Plan::Launch,
        (_, Ok(Latest::Found(r))) => Plan::Download(r),
        (Some(_), _) => Plan::Launch,
        (None, Ok(Latest::None)) => {
            Plan::Fail("Aucune version du jeu n'est encore publiée sur GitHub.".into())
        }
        (None, Err(e)) => Plan::Fail(format!("GitHub injoignable : {e}")),
    }
}

fn get(url: &str) -> std::result::Result<String, ureq::Error> {
    http()
        .get(url)
        .header("User-Agent", "minelib-launcher")
        .header("Accept", "application/vnd.github+json")
        .call()?
        .body_mut()
        .read_to_string()
}

fn fetch_latest() -> std::result::Result<Latest, String> {
    // Essais : une autre adresse que GitHub (`MINELIB_RELEASES_API`).
    let api = std::env::var("MINELIB_RELEASES_API").unwrap_or_else(|_| API.to_string());
    match get(&api) {
        Ok(text) => parse_release(&text)
            .map(Latest::Found)
            .ok_or_else(|| "réponse de GitHub illisible".to_string()),
        Err(ureq::Error::StatusCode(404)) => Ok(Latest::None),
        Err(ureq::Error::StatusCode(403)) => {
            Err("trop de demandes, réessaie dans un moment".into())
        }
        Err(e) => Err(e.to_string()),
    }
}

/// Dossier du jeu installé.
fn bin_dir() -> PathBuf {
    let home = std::env::var_os("MINELIB_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(".minelib")))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".minelib")))
        .unwrap_or_else(|| PathBuf::from(".minelib"));
    home.join("bin")
}

/// Version d'une partie FPS en ligne en cours (fichier du jeu `partie_en_cours.txt`, à
/// côté du dossier `bin`), si elle date de moins de 3 heures.
fn match_lock(bin: &Path) -> Option<u32> {
    let text = std::fs::read_to_string(bin.parent()?.join("partie_en_cours.txt")).ok()?;
    let get = |k: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(k)?.strip_prefix('='))
            .and_then(|v| v.trim().parse::<u64>().ok())
    };
    let (v, t) = (get("version")?, get("debut")?);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    (now.saturating_sub(t) < 3 * 3600).then_some(v as u32)
}

fn game_path(dir: &Path) -> PathBuf {
    dir.join(if cfg!(windows) {
        "minelib.exe"
    } else {
        "minelib"
    })
}

fn installed(dir: &Path) -> Option<u32> {
    if !game_path(dir).exists() {
        return None;
    }
    std::fs::read_to_string(dir.join("version.txt"))
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// Télécharge et vérifie la nouvelle version, puis la met en place (l'ancienne reste
/// jusqu'au dernier moment : un téléchargement raté ne casse rien).
fn install(dir: &Path, r: &Release, state: &Shared) -> Result<()> {
    use std::io::Read;
    let want = match &r.sha256_url {
        Some(u) => Some(
            parse_sha256(&get(u).map_err(|e| anyhow!("empreinte : {e}"))?)
                .ok_or_else(|| anyhow!("empreinte publiée illisible"))?,
        ),
        None => None,
    };
    let mut resp = http()
        .get(&r.url)
        .header("User-Agent", "minelib-launcher")
        .call()
        .map_err(|e| anyhow!("téléchargement : {e}"))?;
    let mut reader = resp
        .body_mut()
        .with_config()
        .limit(1024 * 1024 * 1024)
        .reader();
    let mut bytes = Vec::with_capacity(r.size as usize);
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf).context("téléchargement interrompu")?;
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&buf[..n]);
        state.lock().unwrap().phase = Phase::Downloading {
            version: r.version,
            done: bytes.len() as u64,
            total: r.size,
        };
    }
    if bytes.len() < 1024 || &bytes[..2] != b"MZ" || (r.size > 0 && bytes.len() as u64 != r.size) {
        bail!("fichier reçu invalide");
    }
    if let Some(want) = want {
        let got: [u8; 32] = Sha256::digest(&bytes).into();
        if got != want {
            bail!("l'empreinte ne correspond pas à celle publiée : fichier refusé");
        }
    }
    std::fs::create_dir_all(dir).context("dossier du jeu")?;
    let new = dir.join("minelib.new");
    std::fs::write(&new, &bytes).context("écriture du jeu")?;
    let exe = game_path(dir);
    let _ = std::fs::remove_file(&exe);
    std::fs::rename(&new, &exe).context("mise en place du jeu")?;
    std::fs::write(dir.join("version.txt"), r.version.to_string()).context("version.txt")?;
    Ok(())
}

/// Fichier que le jeu écrit quand sa fenêtre apparaît, entièrement chargée.
fn ready_path(dir: &Path) -> PathBuf {
    dir.join("pret")
}

/// Lance le jeu (qui sait alors qu'il est tenu à jour par le lanceur), puis attend qu'il
/// soit chargé : sa fenêtre n'apparaît qu'une fois prête, le lanceur reste affiché d'ici là.
/// Fermer le lanceur pendant le chargement annule le lancement : le jeu (gardé dans
/// `state.child`) est arrêté.
fn launch(dir: &Path, state: &Shared) -> Result<()> {
    let ready = ready_path(dir);
    let _ = std::fs::remove_file(&ready);
    if state.lock().unwrap().cancelled {
        bail!("lancement annulé");
    }
    let child = std::process::Command::new(game_path(dir))
        .current_dir(dir)
        .env("MINELIB_LAUNCHER", "1")
        .env("MINELIB_READY_FILE", &ready)
        .spawn()
        .context("lancement du jeu")?;
    state.lock().unwrap().child = Some(child);
    let start = Instant::now();
    loop {
        {
            let mut st = state.lock().unwrap();
            if st.cancelled {
                if let Some(mut c) = st.child.take() {
                    let _ = c.kill();
                    let _ = c.wait();
                }
                bail!("lancement annulé");
            }
            if ready.exists() {
                let _ = std::fs::remove_file(&ready);
                // Le jeu est à lui : on ne l'arrête plus.
                st.child = None;
                return Ok(());
            }
            if let Some(Ok(Some(status))) = st.child.as_mut().map(|c| c.try_wait()) {
                st.child = None;
                bail!("le jeu s'est fermé pendant son chargement ({status}) : voir minelib.log");
            }
        }
        // Très long : le jeu se montrera de lui-même, on n'attend plus.
        if start.elapsed().as_secs() > 120 {
            state.lock().unwrap().child = None;
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

#[derive(Clone, Debug)]
enum Phase {
    Checking,
    Downloading { version: u32, done: u64, total: u64 },
    Launching,
    Failed(String),
}

type Shared = Arc<Mutex<State>>;

struct State {
    phase: Phase,
    done: bool,
    /// Le lanceur a été fermé : on n'installe ni ne lance plus rien.
    cancelled: bool,
    /// Jeu lancé, pas encore chargé (arrêté si le lanceur est fermé).
    child: Option<std::process::Child>,
}

/// Le travail du lanceur (fil à part) : GitHub, téléchargement, lancement.
fn work(state: Shared, proxy: EventLoopProxy<()>) {
    let dir = bin_dir();
    let have = installed(&dir);
    // Partie FPS en ligne commencée avec la version installée : on la garde jusqu'à la fin
    // de la partie (une partie se finit dans la version où elle a commencé).
    let held = have.is_some() && match_lock(&dir) == have;
    let latest = if held {
        Err("partie en cours".to_string())
    } else {
        fetch_latest()
    };
    let result = match plan(have, latest) {
        Plan::Download(r) => {
            state.lock().unwrap().phase = Phase::Downloading {
                version: r.version,
                done: 0,
                total: r.size,
            };
            match install(&dir, &r, &state) {
                Ok(()) => Ok(()),
                // Raté mais une version est déjà là : on joue avec.
                Err(_) if have.is_some() => Ok(()),
                Err(e) => Err(format!("{e:#}")),
            }
        }
        Plan::Launch => Ok(()),
        Plan::Fail(e) => Err(e),
    };
    if result.is_ok() {
        state.lock().unwrap().phase = Phase::Launching;
    }
    let next = match result.and_then(|()| launch(&dir, &state).map_err(|e| format!("{e:#}"))) {
        Ok(()) => {
            state.lock().unwrap().done = true;
            Phase::Launching
        }
        Err(e) => Phase::Failed(e),
    };
    state.lock().unwrap().phase = next;
    let _ = proxy.send_event(());
}

struct App {
    state: Shared,
    proxy: EventLoopProxy<()>,
    window: Option<Arc<Window>>,
    surface: Option<softbuffer::Surface<Arc<Window>, Arc<Window>>>,
    started: Instant,
    /// Le logo tel qu'il est dans l'exécutable, et ramené à la taille de la fenêtre.
    logo: Option<Rgba>,
    logo_at: Option<Rgba>,
}

impl App {
    fn start_work(&self) {
        let (s, p) = (self.state.clone(), self.proxy.clone());
        std::thread::spawn(move || work(s, p));
    }

    fn draw(&mut self) {
        let (Some(window), Some(surface)) = (&self.window, &mut self.surface) else {
            return;
        };
        let size = window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return;
        };
        if surface.resize(w, h).is_err() {
            return;
        }
        // Le logo à la taille de la fenêtre (refait seulement si elle change).
        let side = (size.height as usize / 2).min(size.width as usize * 2 / 3);
        if self.logo_at.as_ref().map(|l| l.w) != Some(side) {
            self.logo_at = self.logo.as_ref().map(|l| resize(l, side.max(1)));
        }
        let Ok(mut buf) = surface.buffer_mut() else {
            return;
        };
        let mut c = Canvas {
            px: &mut buf,
            w: size.width as usize,
            h: size.height as usize,
        };
        let scale = (size.height as usize / 100).max(1);
        c.fill(0, 0, c.w, c.h, 0x1d1e22);
        // Damier discret, comme le fond du jeu.
        let tile = 8 * scale;
        for ty in 0..c.h / tile + 1 {
            for tx in 0..c.w / tile + 1 {
                if (tx + ty) % 2 == 0 {
                    c.fill(tx * tile, ty * tile, tile, tile, 0x212227);
                }
            }
        }
        let cx = c.w / 2;
        // (v407) Le logo en haut, puis le nom du jeu aux couleurs du logo, l'étape en cours
        // et la barre de progression.
        if let Some(l) = &self.logo_at {
            c.blit(l, cx.saturating_sub(l.w / 2), c.h * 2 / 100);
        }
        let name = "MINELIB";
        let last = (name.chars().count() - 1) as f32;
        c.text_center_by(name, cx, c.h * 55 / 100, scale, &|i| {
            mix(CYAN, MAGENTA, i as f32 / last)
        });
        let phase = self.state.lock().unwrap().phase.clone();
        let (title, frac): (String, Option<f32>) = match &phase {
            Phase::Checking => ("Recherche de la dernière version…".into(), None),
            Phase::Downloading {
                version,
                done,
                total,
            } => {
                let f = if *total > 0 {
                    (*done as f32 / *total as f32).min(1.0)
                } else {
                    0.0
                };
                let mo = |b: u64| format!("{:.1}", b as f64 / 1_048_576.0).replace('.', ",");
                (
                    format!(
                        "Version {version} : {} % ({} / {} Mo)",
                        (f * 100.0).round(),
                        mo(*done),
                        mo(*total)
                    ),
                    Some(f),
                )
            }
            Phase::Launching => ("Chargement du jeu et connexion au compte…".into(), None),
            Phase::Failed(e) => (e.clone(), None),
        };
        let failed = matches!(phase, Phase::Failed(_));
        // Taille des textes : la plus grande où tient une ligne de 42 caractères (l'adresse
        // de la page des versions), comme avant dans la fenêtre moins haute.
        let ts = (c.w.saturating_sub(16) / (42 * 8)).max(1);
        let title = fit(&title, c.w.saturating_sub(16), ts);
        c.text_center(
            &title,
            cx,
            c.h * 67 / 100,
            ts,
            if failed { 0xff8a70 } else { 0xffffff },
        );
        let (bw, bh) = (c.w * 3 / 4, 5 * scale);
        let (bx, by) = (cx - bw / 2, c.h * 76 / 100);
        c.fill(
            bx.saturating_sub(1),
            by.saturating_sub(1),
            bw + 2,
            bh + 2,
            0x000000,
        );
        c.fill(bx, by, bw, bh, 0x2c2d33);
        match frac {
            Some(f) => c.gradient(bx, by, (bw as f32 * f) as usize, bh, 0, bw),
            None if !failed => {
                let t = (self.started.elapsed().as_secs_f32() * 1.5).sin() * 0.5 + 0.5;
                let seg = bw / 5;
                let from = ((bw - seg) as f32 * t) as usize;
                c.gradient(bx + from, by, seg, bh, from, bw);
            }
            None => {}
        }
        if failed {
            c.text_center("Clic : réessayer", cx, by + bh + 4 * scale, ts, 0xbbbbbb);
            c.text_center(PAGE, cx, c.h - 10 * ts, ts, 0x777788);
        }
        let _ = buf.present();
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("Minelib")
            .with_inner_size(LogicalSize::new(560.0, 340.0))
            .with_resizable(false)
            .with_visible(false);
        let Ok(window) = el.create_window(attrs) else {
            el.exit();
            return;
        };
        let window = Arc::new(window);
        // Au centre de l'écran, puis montrée.
        if let Some(m) = window.current_monitor().or_else(|| el.primary_monitor()) {
            let (mp, ms, ws) = (m.position(), m.size(), window.outer_size());
            let x = mp.x + (ms.width as i32 - ws.width as i32) / 2;
            let y = mp.y + (ms.height as i32 - ws.height as i32) / 2;
            window.set_outer_position(winit::dpi::PhysicalPosition::new(x.max(mp.x), y.max(mp.y)));
        }
        #[cfg(windows)]
        set_exe_icon(&window);
        window.set_visible(true);
        let surface = softbuffer::Context::new(window.clone())
            .and_then(|ctx| softbuffer::Surface::new(&ctx, window.clone()))
            .ok();
        self.window = Some(window);
        self.surface = surface;
        self.start_work();
    }

    fn user_event(&mut self, _el: &ActiveEventLoop, _e: ()) {
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            // Fermé avant que le jeu soit chargé : le lancement est annulé.
            WindowEvent::CloseRequested => {
                let mut st = self.state.lock().unwrap();
                st.cancelled = true;
                if let Some(mut c) = st.child.take() {
                    let _ = c.kill();
                    let _ = c.wait();
                }
                drop(st);
                el.exit();
            }
            WindowEvent::RedrawRequested => self.draw(),
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let failed = matches!(self.state.lock().unwrap().phase, Phase::Failed(_));
                if failed {
                    self.state.lock().unwrap().phase = Phase::Checking;
                    self.start_work();
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        // Jeu chargé et affiché : le lanceur se ferme.
        if self.state.lock().unwrap().done {
            el.exit();
            return;
        }
        if let Some(w) = &self.window {
            w.request_redraw();
        }
        el.set_control_flow(ControlFlow::WaitUntil(
            Instant::now() + std::time::Duration::from_millis(33),
        ));
    }
}

/// Image de la fenêtre, en 0x00RRGGBB.
struct Canvas<'a> {
    px: &'a mut [u32],
    w: usize,
    h: usize,
}

impl Canvas<'_> {
    fn fill(&mut self, x: usize, y: usize, w: usize, h: usize, rgb: u32) {
        for yy in y.min(self.h)..(y + h).min(self.h) {
            let row = yy * self.w;
            for xx in x.min(self.w)..(x + w).min(self.w) {
                self.px[row + xx] = rgb;
            }
        }
    }

    /// Une image (alpha prémultiplié) posée en `x`, `y` par-dessus ce qui est dessiné.
    fn blit(&mut self, img: &Rgba, x: usize, y: usize) {
        for iy in 0..img.h {
            let yy = y + iy;
            if yy >= self.h {
                break;
            }
            for ix in 0..img.w {
                let xx = x + ix;
                if xx >= self.w {
                    break;
                }
                let [r, g, b, a] = img.px[iy * img.w + ix];
                if a == 0 {
                    continue;
                }
                let d = &mut self.px[yy * self.w + xx];
                let keep = 255 - a as u32;
                let over = |src: u8, shift: u32| {
                    let dst = (*d >> shift) & 0xff;
                    (src as u32 + (dst * keep + 127) / 255).min(255) << shift
                };
                *d = over(r, 16) | over(g, 8) | over(b, 0);
            }
        }
    }

    /// Rectangle aux couleurs du logo, de cyan à magenta sur une longueur `full` dont il
    /// commence à `from` (la barre de progression entière).
    fn gradient(&mut self, x: usize, y: usize, w: usize, h: usize, from: usize, full: usize) {
        for i in 0..w {
            let t = (from + i) as f32 / full.max(1) as f32;
            self.fill(x + i, y, 1, h, mix(CYAN, MAGENTA, t));
        }
    }

    /// Texte en police 8 × 8 (Latin-1), agrandi `s` fois, centré sur `cx`.
    fn text_center(&mut self, text: &str, cx: usize, y: usize, s: usize, rgb: u32) {
        self.text_center_by(text, cx, y, s, &|_| rgb);
    }

    /// Le même, chaque lettre de la couleur `color(rang de la lettre)`.
    fn text_center_by(&mut self, text: &str, cx: usize, y: usize, s: usize, color: &dyn Fn(usize) -> u32) {
        let width = text.chars().count() * 8 * s;
        let mut x = cx.saturating_sub(width / 2);
        for (i, ch) in text.chars().enumerate() {
            let rgb = color(i);
            let g = glyph(ch);
            for (row, bits) in g.iter().enumerate() {
                for col in 0..8 {
                    if bits >> col & 1 == 1 {
                        // Ombre puis lettre.
                        self.fill(
                            x + col * s + s / 2 + 1,
                            y + row * s + s / 2 + 1,
                            s,
                            s,
                            0x0a0a0c,
                        );
                        self.fill(x + col * s, y + row * s, s, s, rgb);
                    }
                }
            }
            x += 8 * s;
        }
    }
}

/// Mélange de deux couleurs 0x00RRGGBB (`t` = 0 : `a`, 1 : `b`).
fn mix(a: u32, b: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let ch = |s: u32| {
        let (x, y) = (((a >> s) & 0xff) as f32, ((b >> s) & 0xff) as f32);
        ((x + (y - x) * t).round() as u32) << s
    };
    ch(16) | ch(8) | ch(0)
}

/// (v407) Une image RGBA, alpha prémultiplié.
struct Rgba {
    w: usize,
    h: usize,
    px: Vec<[u8; 4]>,
}

/// Le logo, lu dans l'exécutable (PNG RGBA 8 bits).
fn decode_logo() -> Option<Rgba> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(LOGO_PNG))
        .read_info()
        .ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    let (w, h) = (info.width as usize, info.height as usize);
    let px = buf
        .get(..w * h * 4)?
        .chunks_exact(4)
        .map(|p| {
            let a = p[3] as u32;
            let m = |c: u8| ((c as u32 * a + 127) / 255) as u8;
            [m(p[0]), m(p[1]), m(p[2]), p[3]]
        })
        .collect();
    Some(Rgba { w, h, px })
}

/// L'image ramenée à `side` × `side` : chaque pixel est la moyenne de ceux qu'il couvre
/// (réduction nette, sans crénelage) ; agrandie, le pixel le plus proche.
fn resize(src: &Rgba, side: usize) -> Rgba {
    let mut px = Vec::with_capacity(side * side);
    for y in 0..side {
        let (y0, y1) = span(y, side, src.h);
        for x in 0..side {
            let (x0, x1) = span(x, side, src.w);
            let mut acc = [0u32; 4];
            for sy in y0..y1 {
                for p in &src.px[sy * src.w + x0..sy * src.w + x1] {
                    for (a, &c) in acc.iter_mut().zip(p) {
                        *a += c as u32;
                    }
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            px.push(acc.map(|a| ((a + n / 2) / n) as u8));
        }
    }
    Rgba { w: side, h: side, px }
}

/// Pixels de la source (sur `src`) couverts par le pixel `i` sur `n` : au moins un.
fn span(i: usize, n: usize, src: usize) -> (usize, usize) {
    let a = (i * src / n).min(src - 1);
    let b = ((i + 1) * src / n).clamp(a + 1, src);
    (a, b)
}

/// (v407) Le logo sur la fenêtre : barre de titre, barre des tâches, Alt+Tab. C'est l'icône
/// de l'exécutable (ressource 1, `assets/logo/minelib.ico`) à la taille exacte pour
/// l'échelle de l'écran.
#[cfg(windows)]
fn set_exe_icon(w: &Window) {
    use winit::platform::windows::{IconExtWindows, WindowExtWindows};
    let at = |base: f64| {
        let n = (base * w.scale_factor()).round().max(base) as u32;
        Some(winit::dpi::PhysicalSize::new(n, n))
    };
    if let Ok(icon) = winit::window::Icon::from_resource(1, at(16.0)) {
        w.set_window_icon(Some(icon));
    }
    if let Ok(icon) = winit::window::Icon::from_resource(1, at(32.0)) {
        w.set_taskbar_icon(Some(icon));
    }
}

fn glyph(ch: char) -> [u8; 8] {
    use font8x8::legacy::{BASIC_LEGACY, LATIN_LEGACY};
    match ch {
        '…' => [0, 0, 0, 0, 0, 0, 0b0100_1001, 0],
        c if (c as u32) < 128 => BASIC_LEGACY[c as usize],
        c if (0xA0..0x100).contains(&(c as u32)) => LATIN_LEGACY[c as usize - 0xA0],
        _ => BASIC_LEGACY['?' as usize],
    }
}

/// Coupe un texte trop long pour la fenêtre.
fn fit(text: &str, max_px: usize, s: usize) -> String {
    let max = (max_px / (8 * s)).max(4);
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut t: String = text.chars().take(max - 1).collect();
    t.push('…');
    t
}

fn main() {
    let Ok(event_loop) = EventLoop::<()>::with_user_event().build() else {
        return;
    };
    let mut app = App {
        state: Arc::new(Mutex::new(State {
            phase: Phase::Checking,
            done: false,
            cancelled: false,
            child: None,
        })),
        proxy: event_loop.create_proxy(),
        window: None,
        surface: None,
        started: Instant::now(),
        logo: decode_logo(),
        logo_at: None,
    };
    let _ = event_loop.run_app(&mut app);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(v: u32) -> Release {
        Release {
            version: v,
            url: "u".into(),
            size: 1,
            sha256_url: None,
        }
    }

    #[test]
    fn the_logo_is_drawn_above_the_text() {
        let logo = decode_logo().expect("logo lisible dans l'exécutable");
        assert_eq!((logo.w, logo.h), (512, 512));
        // Coin transparent (les rayons s'effacent vers le bord), centre opaque (le cube).
        assert_eq!(logo.px[0][3], 0);
        assert_eq!(logo.px[256 * 512 + 256][3], 255);
        let small = resize(&logo, 170);
        assert_eq!((small.w, small.h, small.px.len()), (170, 170, 170 * 170));
        assert_eq!(small.px[85 * 170 + 85][3], 255);
        assert_eq!(resize(&logo, 600).px.len(), 600 * 600);
        // Posé sur un fond sombre : le coin garde le fond, le centre prend le logo.
        let mut px = vec![0x1d1e22u32; 200 * 200];
        let mut c = Canvas { px: &mut px, w: 200, h: 200 };
        c.blit(&small, 15, 4);
        assert_eq!(px[4 * 200 + 15], 0x1d1e22);
        let [r, g, b, _] = small.px[85 * 170 + 85];
        assert_eq!(px[(4 + 85) * 200 + 15 + 85], (r as u32) << 16 | (g as u32) << 8 | b as u32);
        // Nom et barre : de cyan à magenta.
        assert_eq!((mix(CYAN, MAGENTA, 0.0), mix(CYAN, MAGENTA, 1.0)), (CYAN, MAGENTA));
    }

    #[test]
    fn picks_the_game_not_the_relay_or_the_launcher() {
        let json = r#"{"tag_name":"v80","assets":[
            {"name":"minelib-launcher.exe","browser_download_url":"https://x/l.exe","size":1},
            {"name":"minelib-relay_v80.exe","browser_download_url":"https://x/r.exe","size":1},
            {"name":"minelib_v80.exe","browser_download_url":"https://x/g.exe","size":9},
            {"name":"minelib_v80.exe.sha256","browser_download_url":"https://x/g.sha","size":65}]}"#;
        let r = parse_release(json).unwrap();
        assert_eq!(
            (r.version, r.url.as_str(), r.size),
            (80, "https://x/g.exe", 9)
        );
        assert_eq!(r.sha256_url.as_deref(), Some("https://x/g.sha"));
        assert!(parse_sha256(&"ab".repeat(32)).is_some());
        assert!(parse_sha256("court").is_none());
    }

    #[test]
    fn decides_what_to_do() {
        assert_eq!(
            plan(None, Ok(Latest::Found(rel(80)))),
            Plan::Download(rel(80))
        );
        assert_eq!(
            plan(Some(79), Ok(Latest::Found(rel(80)))),
            Plan::Download(rel(80))
        );
        assert_eq!(plan(Some(80), Ok(Latest::Found(rel(80)))), Plan::Launch);
        // GitHub injoignable ou rien de publié : on joue avec ce qu'on a.
        assert_eq!(plan(Some(80), Err("x".into())), Plan::Launch);
        assert_eq!(plan(Some(80), Ok(Latest::None)), Plan::Launch);
        assert!(matches!(plan(None, Ok(Latest::None)), Plan::Fail(_)));
        assert!(matches!(plan(None, Err("x".into())), Plan::Fail(_)));
    }

    #[test]
    fn long_texts_are_cut() {
        assert_eq!(fit("court", 800, 1), "court");
        assert!(fit(&"x".repeat(200), 160, 1).chars().count() <= 20);
    }
}
