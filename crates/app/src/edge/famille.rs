//! (v502) Ce que les deux navigateurs des écrans (Edge sous Windows, `win.rs` ; le WebView
//! d'Android, `android.rs`) partagent pour le DNS familial de Cloudflare : les grands sites sûrs
//! (pas besoin de lui demander) et la question elle-même. Avant, dans `win.rs`.

use std::time::Duration;

/// Les grands sites sûrs : pas besoin de demander au DNS familial (des dizaines d'hôtes par
/// vidéo, chez YouTube).
pub const SURS: &[&str] = &[
    "youtube.com",
    "youtu.be",
    "youtube-nocookie.com",
    "ytimg.com",
    "ggpht.com",
    "googlevideo.com",
    "google.com",
    "google.fr",
    "gstatic.com",
    "googleapis.com",
    "googleusercontent.com",
    "googlesyndication.com",
    "googletagservices.com",
    "googleadservices.com",
    "doubleclick.net",
    "2mdn.net",
    "twitch.tv",
    "ttvnw.net",
    "jtvnw.net",
    "twitchcdn.net",
    "twitchsvc.net",
    "live-video.net",
    "vimeo.com",
    "vimeocdn.com",
    "dailymotion.com",
    "dmcdn.net",
    "dm-event.net",
    "microsoft.com",
    "msftconnecttest.com",
];

pub fn sur(hote: &str) -> bool {
    SURS.iter()
        .any(|d| hote == *d || hote.strip_suffix(d).is_some_and(|r| r.ends_with('.')))
}

/// Le DNS familial de Cloudflare refuse-t-il cet hôte (adultes, logiciels malveillants) ?
/// `None` : pas de réponse (on laisse passer).
pub fn famille_refuse(hote: &str) -> Option<bool> {
    let url = format!("https://family.cloudflare-dns.com/dns-query?name={hote}&type=A");
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(4)))
        .build()
        .new_agent();
    let mut r = agent
        .get(&url)
        .header("accept", "application/dns-json")
        .call()
        .ok()?;
    let texte = r
        .body_mut()
        .with_config()
        .limit(64 * 1024)
        .read_to_string()
        .ok()?;
    let v: serde_json::Value = serde_json::from_str(&texte).ok()?;
    let reponses = v.get("Answer").and_then(|a| a.as_array());
    Some(reponses.is_some_and(|a| {
        a.iter().any(|x| {
            x.get("type").and_then(|t| t.as_u64()) == Some(1)
                && x.get("data").and_then(|d| d.as_str()) == Some("0.0.0.0")
        })
    }))
}
