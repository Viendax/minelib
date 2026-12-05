//! (v261) Les scripts des pages, pour Edge (WebView2). Les mêmes que ceux de l'ancien
//! navigateur Chromium (`crates/browser/src/main.rs`), avec deux différences :
//!
//! - ils parlent au navigateur par `window.chrome.webview.postMessage` (Edge ne donne pas
//!   les messages de la console) ;
//! - Edge les pose au tout début de chaque document **et de chaque cadre** : ceux de la page
//!   ne font rien dans un cadre, et celui des pubs ne fait rien ailleurs que dans le cadre du
//!   lecteur officiel, d'où il parle à la page du lecteur (qui relaie au jeu).

/// Signale le focus d'un champ de texte, l'état de la page (vidéo, temps, pause, pub),
/// renvoie les vidéos de YouTube au lecteur (en ligne), garde les Shorts jusqu'au regard,
/// et dit les vidéos cliquées (file d'attente). Voir le navigateur Chromium pour l'histoire.
/// (v284) Dans la recherche à côté, une vidéo cliquée va dans la file **sur tout site** :
/// Vimeo se cherche par Google (sa recherche est fermée en Europe), liens `google…/url?q=`
/// compris. (v296) Un Short qui repart du début dit qu'il est fini (`e`, 1,6 s) : la
/// playlist passe à la suivante. (v302) Sur le site de Dailymotion, la vidéo est dans le
/// cadre de son lecteur : l'état (temps, lecture, pub, fin, vidéo) se lit par l'API
/// officielle que le site donne à la page (`window.dailymotion.getPlayer()`, `getState`,
/// évènements `video_end`/`video_start`) ; vérifié dans Chromium sur le site (fin : écran de
/// fin 6 s, puis le site passe tout seul à une autre vidéo). (v353) Le temps à la
/// milliseconde, la durée de la vidéo (`d`) et l'heure où l'état a été pris (`n`,
/// `Date.now()`) : le jeu sait exactement de quand il date (l'heure ne compte pas pour savoir
/// s'il a changé). (v354) En ligne, une vidéo de YouTube reste sur son site (plus de lecteur
/// embarqué) : un clic sur une autre vidéo est un ordre (playlist), un lien vers la même (un
/// moment dans les commentaires) passe ; l'état dit si la page est en plein écran (`fs`).
/// (v355) En ligne, la lecture automatique de YouTube à la fin d'une vidéo (le compte à
/// rebours « À suivre ») est annulée, comme d'un clic sur son bouton « Annuler » : la vidéo
/// suivante vient de la playlist de l'écran, jamais des recommandations de chacun (le réglage
/// de lecture automatique du compte n'est pas touché).
/// (v377) Le son de la vidéo, pour les machines de soirée : tant que le jeu le demande (il
/// pose `window.__mlb_son = Date.now()` chaque seconde, pour les écrans près d'une machine),
/// la page écoute la vidéo qui joue (`captureStream`, un analyseur ; le son qu'on entend n'est
/// pas touché) et dit 25 fois par seconde le niveau de trois bandes, de 0 à 255 : les graves
/// (40 à 150 Hz), les médiums (300 à 2 000 Hz), les aigus (4 à 12 kHz) : `__minelib_son__`.
/// Rien quand la vidéo est en pause, finie ou absente (un seul « 0,0,0 » pour le dire). La
/// piste suivie est refaite quand la vidéo change (une autre vidéo dans le même lecteur). Pas
/// sur la page du lecteur (la vidéo y est dans un cadre).
/// (v443) Les niveaux vont de −80 à −10 dB (de −100 à −30 avant, le réglage de départ d'un
/// analyseur : une basse forte y plafonnait à 255, ses coups n'en sortaient plus et l'oreille
/// des machines n'entendait plus de temps fort, voir `machines::Ear`). Même nombre d'unités par
/// décibel qu'avant : l'oreille, qui compte depuis le plus fort entendu, n'a pas à changer.
/// (v398) L'état dit aussi où est la vidéo dans la page (`vr` : gauche, haut, droite, bas, de 0
/// à 1, sa part visible ; `null` sans vidéo) : les machines de soirée ne prennent leurs couleurs
/// que dans son image, pas dans les miniatures ni le bandeau autour.
pub const PAGE_JS: &str = r#"(()=>{if(window.top!==window||window.__minelib)return;window.__minelib=1;
const dit=s=>{try{window.chrome.webview.postMessage(s);}catch(e){}};

const ed=e=>!!e&&(e.isContentEditable||e.tagName==='TEXTAREA'||(e.tagName==='INPUT'&&!/^(button|checkbox|color|file|hidden|image|radio|range|reset|submit)$/i.test(e.type||'')));
const deep=()=>{let a=document.activeElement;while(a&&a.shadowRoot&&a.shadowRoot.activeElement)a=a.shadowRoot.activeElement;return a;};
let f=null;const focus=()=>{const v=ed(deep())?1:0;if(v!==f){f=v;dit('__minelib_focus__'+v);}};
document.addEventListener('focusin',focus,true);
document.addEventListener('focusout',()=>setTimeout(focus,0),true);
document.addEventListener('mousedown',()=>setTimeout(()=>{f=null;focus();},0),true);
const L='https://viendax.github.io/minelib/lecteur';
const SS=k=>{try{return sessionStorage.getItem(k);}catch(e){return null;}};
const yt=/(^|\.)youtube\.com$/.test(location.hostname);
const SH=()=>location.pathname.startsWith('/shorts/');
const gate=yt&&!window.__mlb_site;let ok=false;const SV=()=>document.querySelector('#shorts-player video');
const attend=()=>gate&&SH()&&!ok;
const PUBS='ytd-ad-slot-renderer,ytd-in-feed-ad-layout-renderer,ad-badge-view-model,ytd-ad-inline-playback-meta-block,[class*="ad-badge"]';
const pubShort=()=>{if(!SH())return false;const c=document.elementFromPoint(innerWidth/2,innerHeight/2);
const r=c&&c.closest&&c.closest('ytd-reel-video-renderer');return !!r&&(!!r.querySelector(PUBS)||/Sponsoris|Sponsored/.test(r.innerText||''));};
if(gate){window.__mlb_short=()=>{if(ok)return;ok=true;const v=SV();if(v&&v.paused)v.play().catch(()=>{});};
document.addEventListener('play',e=>{if(attend()&&e.target&&e.target.pause)e.target.pause();},true);
setInterval(()=>{const v=SV();if(attend()&&v&&!v.paused)v.pause();},250);}
const num=u=>{try{let x=new URL(u,location.href);
if(/(^|\.)google\.[a-z.]+$/.test(x.hostname)&&x.pathname==='/url'){const c=x.searchParams.get('q')||x.searchParams.get('url');if(!c)return '';x=new URL(c);}
const h=x.hostname.toLowerCase().replace(/^www\./,'');let i='';
if(h==='youtu.be')i=x.pathname.split('/')[1]||'';
else if(/(^|\.)youtube\.com$/.test(h)){if(x.pathname==='/watch')i=x.searchParams.get('v')||'';
else{const m=x.pathname.match(/^\/(live|shorts)\/([^\/?#]+)/);if(m)i=m[2];}}
if(i)return /^[A-Za-z0-9_-]{11}$/.test(i)?i:'';
const p=x.pathname.split('/').filter(Boolean);
if(h==='vimeo.com'||h==='player.vimeo.com'){let n='';
if(h==='player.vimeo.com'){if(p[0]==='video')n=p[1]||'';}
else if(/^\d+$/.test(p[0]||'')&&p.length<=2)n=p[0];
else if(p[0]==='channels'&&p.length===3)n=p[2];
else if(p[0]==='groups'&&p[2]==='videos'&&p.length===4)n=p[3];
return /^\d{1,12}$/.test(n)?'vm:'+n:'';}
if(h==='dailymotion.com'||h==='geo.dailymotion.com'||h==='dai.ly'){let d='';
if(h==='dai.ly')d=p[0]||'';else if(p[0]==='video')d=p[1]||'';
return /^[A-Za-z0-9]{5,12}$/.test(d)?'dm:'+d:'';}
return '';}catch(e){return '';}};
const ordre=o=>dit('__minelib_ordre__'+JSON.stringify(o));
const vm=/(^|\.)vimeo\.com$/.test(location.hostname);
const dm=/(^|\.)dailymotion\.com$/.test(location.hostname);
const autre=u=>{const i=num(u);if(!i||!/^(vm|dm):/.test(i))return '';
try{if(new URL(u,location.href).searchParams.get('mlb')==='site'){sessionStorage.setItem('mlb_site_'+i,'1');return '';}}catch(e){}
if(SS('mlb_site_'+i))return '';return L+'?v='+i;};
if(window.__mlb_cote){let dit='';
document.addEventListener('click',e=>{const a=e.composedPath().find(x=>x&&x.tagName==='A'&&x.href);const i=a&&num(a.href);
if(i){e.preventDefault();e.stopImmediatePropagation();ordre({clic:i});}},true);
setInterval(()=>{const i=num(location.href);if(!i){dit='';return;}if(i===dit)return;dit=i;ordre({clic:i});
if(history.length>1)history.back();else location.replace(location.origin+'/');},250);}
else if((yt||vm||dm)&&!window.__mlb_site){
const ytv=u=>{try{const x=new URL(u,location.href);const h=x.hostname.toLowerCase();let i='';
if(h==='youtu.be')i=x.pathname.split('/')[1]||'';
else if(/(^|\.)youtube\.com$/.test(h)){if(x.pathname==='/watch')i=x.searchParams.get('v')||'';
else{const m=x.pathname.match(/^\/live\/([^\/?#]+)/);if(m)i=m[1];}}
return /^[A-Za-z0-9_-]{11}$/.test(i)?i:'';}catch(e){return '';}};
const clic=u=>{if(yt)return ytv(u);const l=autre(u);try{return l?new URL(l).searchParams.get('v')||'':'';}catch(e){return '';}};
document.addEventListener('click',e=>{const a=e.composedPath().find(x=>x&&x.tagName==='A'&&x.href);
const i=a?clic(a.href):'';if(i&&!(yt&&ytv(location.href)===i)){e.preventDefault();e.stopImmediatePropagation();
dit('__minelib_ordre__'+JSON.stringify({clic:i}));}},true);
if(yt)setInterval(()=>{for(const b of document.querySelectorAll('[class*="upnext-cancel"]')){
if((b.tagName==='BUTTON'||b.getAttribute('role')==='button')&&b.getClientRects().length){b.click();break;}}},300);
if(!yt){const go=u=>{const l=autre(u);if(l){location.replace(l);return true;}return false;};
setInterval(()=>go(location.href),250);go(location.href);}}
let s='',fin=0,der=-1,derU='',dmS=null,dmQ=0,dmFin=false,dmOn=false;window.addEventListener('pageshow',()=>{s='';});
const dmh=/(^|\.)dailymotion\.com$/.test(location.hostname);
setInterval(()=>{focus();if(window.__mlb_lecteur)return;const mp=document.getElementById(SH()?'shorts-player':'movie_player');
const v=(mp&&mp.querySelector('video'))||document.querySelector('video');
if(location.href!==derU){derU=location.href;der=-1;fin=0;dmFin=false;}
if(dmh&&window.dailymotion&&window.dailymotion.getPlayer){const D=window.dailymotion;D.getPlayer().then(x=>{
if(!dmOn&&x.on&&D.events){dmOn=true;try{x.on(D.events.VIDEO_END,()=>{dmFin=true;});x.on(D.events.VIDEO_START,()=>{dmFin=false;});}catch(e){}}
return x.getState();}).then(st=>{dmS=st;dmQ=Date.now();}).catch(()=>{});}
if(SH()&&v&&!v.paused&&v.duration>3){const c=v.currentTime;if(der>v.duration-1.5&&c<1.5)fin=Date.now();der=c;}
let i='';try{if(mp&&mp.getVideoData)i=mp.getVideoData().video_id||'';}catch(e){}
let du=-1;try{du=mp&&mp.getDuration?+mp.getDuration():(v?+v.duration:-1);}catch(e){}
let vr=null;if(v&&innerWidth>0&&innerHeight>0){const b=v.getBoundingClientRect(),q=(x,n)=>Math.round(Math.min(1,Math.max(0,x/n))*1000)/1000;
vr=[q(b.left,innerWidth),q(b.top,innerHeight),q(b.right,innerWidth),q(b.bottom,innerHeight)];}
let o={u:location.href,t:v?Math.round(v.currentTime*1000)/1000:-1,p:v?v.paused:true,a:!!document.querySelector('.ad-showing')||pubShort(),w:attend(),i:i,e:!!(v&&v.ended)||Date.now()-fin<1600,d:du>0&&isFinite(du)?Math.round(du*1000)/1000:-1,fs:!!document.fullscreenElement,fy:!!(mp&&mp.classList&&mp.classList.contains('ytp-fullscreen')),vr:vr};
if(!v&&dmS&&Date.now()-dmQ<2000){o.t=Math.round((dmS.videoTime||0)*1000)/1000;o.p=!(dmS.playerIsPlaying||dmS.playerIsBuffering);
o.a=!!dmS.adIsPlaying;o.e=dmFin||!!dmS.playerIsReplayScreen;o.i=dmS.videoId&&/^[A-Za-z0-9]{5,12}$/.test(dmS.videoId)?'dm:'+dmS.videoId:'';
o.d=dmS.videoDuration>0?Math.round(dmS.videoDuration*1000)/1000:-1;o.t=Math.round((o.t+(o.p?0:(Date.now()-dmQ)/1000))*1000)/1000;}
const st=JSON.stringify(o);
if(st!==s){s=st;o.n=Date.now();dit('__minelib_state__'+JSON.stringify(o));}},500);
let AC=null,AN=null,AV=null,AT=null,ST=null,AB=null,AS=0;const tait=()=>{if(AS){AS=0;dit('__minelib_son__0,0,0');}};
setInterval(()=>{if(!window.__mlb_son||Date.now()-window.__mlb_son>2500||window.__mlb_lecteur){tait();return;}
const mp=document.getElementById(SH()?'shorts-player':'movie_player');
const v=(mp&&mp.querySelector('video'))||document.querySelector('video');
if(!v||v.paused||v.ended||v.readyState<3||!v.captureStream){tait();return;}
try{if(v!==AV){AV=v;ST=v.captureStream();AT=null;}
const tr=ST.getAudioTracks().find(t=>t.readyState==='live');if(!tr){tait();return;}
if(tr!==AT){if(!AC)AC=new (window.AudioContext||window.webkitAudioContext)();
AN=AC.createAnalyser();AN.fftSize=1024;AN.smoothingTimeConstant=0.35;AN.minDecibels=-80;AN.maxDecibels=-10;
AC.createMediaStreamSource(new MediaStream([tr])).connect(AN);AB=new Uint8Array(AN.frequencyBinCount);AT=tr;}
if(AC.state==='suspended')AC.resume();
AN.getByteFrequencyData(AB);const hz=AC.sampleRate/AN.fftSize;
const moy=(a,b)=>{const i0=Math.max(1,Math.round(a/hz)),i1=Math.min(AB.length-1,Math.round(b/hz));let x=0;for(let i=i0;i<=i1;i++)x+=AB[i];return Math.round(x/Math.max(1,i1-i0+1));};
AS=1;dit('__minelib_son__'+moy(40,150)+','+moy(300,2000)+','+moy(4000,12000));}catch(e){tait();}},40);})();"#;

/// Dit si la page peut défiler sous la souris (la molette ne va à l'écran que si elle y
/// sert).
pub const SCROLL_JS: &str = r#"(()=>{if(window.top!==window||window.__minelib_scroll)return;window.__minelib_scroll=1;
const dit=s=>{try{window.chrome.webview.postMessage(s);}catch(e){}};
let mx=-1,my=-1,w=-1;
const sf=()=>{let f=0;const d=document.scrollingElement||document.documentElement;
if(d){if(d.scrollTop>0)f|=1;if(d.scrollTop+window.innerHeight<d.scrollHeight-1)f|=2;}
let e=mx<0?null:document.elementFromPoint(mx,my);
while(e&&e.shadowRoot){const i=e.shadowRoot.elementFromPoint(mx,my);if(!i||i===e)break;e=i;}
for(;e&&e!==d;e=e.parentElement||(e.getRootNode&&e.getRootNode().host)||null){
if(e.tagName==='IFRAME'){f|=3;break;}
const o=getComputedStyle(e).overflowY;
if((o==='auto'||o==='scroll'||o==='overlay')&&e.scrollHeight>e.clientHeight+1){
if(e.scrollTop>0)f|=1;if(e.scrollTop+e.clientHeight<e.scrollHeight-1)f|=2;}}
return f;};
const sr=()=>{const v=window.__mlb_lecteur?0:sf();if(v!==w){w=v;dit('__minelib_scroll__'+v);}};
document.addEventListener('mousemove',ev=>{mx=ev.clientX;my=ev.clientY;sr();},true);
document.addEventListener('scroll',()=>setTimeout(sr,0),true);
setInterval(sr,500);sr();})();"#;

/// Dans le cadre du lecteur officiel (`youtube-nocookie.com/embed`) : dit seulement si une
/// publicité y joue, et ce que voit le lecteur (gels, sauts). Il lit, il ne touche à rien.
pub const PUB_JS: &str = r#"(()=>{if(window.__minelib_pub||location.hostname!=='www.youtube-nocookie.com'||!location.pathname.startsWith('/embed/')||window.top===window)return;window.__minelib_pub=1;
const dit=s=>{try{window.parent.postMessage({__mlb:s},'https://viendax.github.io');}catch(e){}};
let x=-1;
setInterval(()=>{const a=document.querySelector('.ad-showing')?1:0;
if(a!==x){x=a;dit('__minelib_pub__'+a);}},400);
let v=null,mt=-1,rt=0,gel=0,perdues=-1;const D=m=>dit('__minelib_diag__'+m);
const suit=e=>{if(!e||e===v)return;v=e;['waiting','stalled','seeking','emptied','pause','play'].forEach(n=>e.addEventListener(n,()=>D(n+' a '+e.currentTime.toFixed(2))));};
setInterval(()=>{suit(document.querySelector('video'));if(!v)return;const now=performance.now();
if(v.paused||v.ended||v.readyState<3){mt=-1;gel=0;return;}
const t=v.currentTime;if(mt>=0){const dr=now-rt,dm=(t-mt)*1000/(v.playbackRate||1);
if(dm<dr*0.5&&dr>0){gel+=dr;}else{if(gel>=120)D('gel '+Math.round(gel)+' ms a '+t.toFixed(2));gel=0;}
if(dm>dr+250)D('saut '+Math.round(dm-dr)+' ms a '+t.toFixed(2));}
mt=t;rt=now;
const q=v.getVideoPlaybackQuality&&v.getVideoPlaybackQuality();if(q){const p=q.droppedVideoFrames;
if(perdues>=0&&p-perdues>=6)D('images perdues '+(p-perdues));perdues=p;}},100);})();"#;

/// (v397) Où double-cliquer pour le plein écran de la vidéo : le milieu du lecteur de YouTube
/// (`#movie_player`, sinon la première vidéo de la page), en pixels de la page, s'il est à
/// l'écran (sinon `null`). Retient aussi si la vidéo jouait (`__mlb_jouait`) : chacun des deux
/// clics du double clic met en pause ou relance, et le secours du jeu la relance si elle est
/// restée en pause.
pub const LECTEUR_JS: &str = "(()=>{const v=document.querySelector('video');\
window.__mlb_jouait=!!(v&&!v.paused&&!v.ended);\
const p=document.querySelector('#movie_player')||v;if(!p)return null;\
const r=p.getBoundingClientRect();const x=Math.round(r.left+r.width/2),y=Math.round(r.top+r.height/2);\
if(r.width<80||r.height<60||x<1||y<1||x>=innerWidth||y>=innerHeight)return null;return [x,y];})()";

/// (v397) Le résultat de `LECTEUR_JS` (rendu en JSON par le navigateur) : le point où
/// double-cliquer.
pub fn centre_du_lecteur(json: &str) -> Option<(i32, i32)> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let a = v.as_array()?;
    let (x, y) = (a.first()?.as_i64()?, a.get(1)?.as_i64()?);
    let ok = (1..=8192).contains(&x) && (1..=8192).contains(&y);
    ok.then_some((x as i32, y as i32))
}

/// Le champ de texte actif perd le focus.
pub const BLUR_JS: &str = "(()=>{let a=document.activeElement;\
while(a&&a.shadowRoot&&a.shadowRoot.activeElement)a=a.shadowRoot.activeElement;\
if(a&&a.blur)a.blur();})()";

/// (v284) La recherche de Vimeo : Vimeo a fermé la recherche de son site dans l'Union
/// européenne et au Royaume-Uni (ses vidéos s'ouvrent et s'intègrent toujours). Cette page,
/// servie par le navigateur à [`RECHERCHE_VIMEO`], cherche par Google (SafeSearch), limité
/// aux vidéos de Vimeo.
pub const RECHERCHE_VIMEO_HTML: &str = r#"<!doctype html><html lang="fr"><head><meta charset="utf-8">
<title>Rechercher sur Vimeo</title><style>
html,body{margin:0;height:100%;background:#0f0f0f;color:#f1f1f1;font:16px system-ui,'Segoe UI',Roboto,sans-serif}
main{padding:32px 20px}h1{font-size:24px;margin:0 0 8px}
p{color:#aaa;font-size:13px;line-height:1.4;margin:0 0 20px}
form{display:flex;gap:8px}
input{flex:1;min-width:0;padding:12px 16px;border-radius:22px;border:1px solid #3f3f3f;background:#121212;color:#f1f1f1;font:inherit}
button{padding:0 18px;border-radius:22px;border:0;background:#f1f1f1;color:#0f0f0f;font:inherit;font-weight:600;cursor:pointer}
</style></head><body><main><h1>Vimeo</h1>
<p>Vimeo ne permet plus de chercher sur son site en Europe. La recherche passe par Google, limitée aux vidéos de Vimeo ; une vidéo cliquée va dans la file.</p>
<form id="f"><input id="q" placeholder="Rechercher une vidéo" autocomplete="off"><button>Chercher</button></form></main>
<script>document.getElementById('f').addEventListener('submit',e=>{e.preventDefault();
const q=document.getElementById('q').value.trim();if(!q)return;
location.href='https://www.google.com/search?tbm=vid&safe=active&q='+encodeURIComponent('site:vimeo.com '+q);});</script>
</body></html>"#;

/// (v284) L'adresse de la recherche de Vimeo, servie par le navigateur (jamais demandée au
/// réseau).
pub const RECHERCHE_VIMEO: &str = "https://viendax.github.io/minelib/recherche-vimeo";

/// (v289) Le volet des écrans (file d'attente, recherche, Google, retour, suivant), servi
/// par le navigateur à [`VOLET`] ; le jeu le colle à gauche de toutes les pages.
pub const VOLET_HTML: &str = include_str!("../../../browser/src/panneau.html");

/// (v289) L'adresse du volet (jamais demandée au réseau).
pub const VOLET: &str = "https://viendax.github.io/minelib/panneau";

/// (v289) L'adresse est-elle `base`, avec ou sans paramètres ?
pub fn est(url: &str, base: &str) -> bool {
    url.strip_prefix(base)
        .is_some_and(|r| r.is_empty() || r.starts_with('?') || r.starts_with('#'))
}

/// La page du lecteur des écrans, servie par le navigateur à `filtre::LECTEUR`.
pub const LECTEUR_HTML: &str = include_str!("../../../browser/src/lecteur.html");
