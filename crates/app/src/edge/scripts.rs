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
/// (v488) « En solo aussi, les moteurs des lyres devraient fonctionner à tous les coups ; là,
/// elles étaient fixes » (Viendax, 12 décembre) : le 11 à 11 h 40, passé à une deuxième vidéo
/// dans la même page, plus un niveau n'est arrivé au jeu de toute la suite, sans que rien ne
/// dise pourquoi. Trois choses ici. La piste suivie est la plus récente des pistes vivantes (une
/// vidéo qui remplace l'autre dans la même balise ajoute la sienne ; celle d'avant peut rester
/// « vivante » et muette, et c'est elle qui était prise). L'écoute est reprise à neuf
/// (`captureStream` redemandé) quand la vidéo joue depuis 2 s sans piste de son ou sans que
/// rien ne soit entendu, puis toutes les 2 s tant que ça dure ; après une erreur, 2 s plus
/// tard. Et une ligne au journal du navigateur, une fois par chose (`__minelib_diag__son de la
/// page : …`) : « écoute sa vidéo », « pas de piste de son », « son en attente (état) »,
/// « rien entendu en 2 s de lecture : écoute reprise », « écoute impossible : erreur ». Côté
/// jeu, les lyres n'attendent plus ce son pour bouger (`machines::Ear::mute`).
/// (v443) Les niveaux vont de −80 à −10 dB (de −100 à −30 avant, le réglage de départ d'un
/// analyseur : une basse forte y plafonnait à 255, ses coups n'en sortaient plus et l'oreille
/// des machines n'entendait plus de temps fort, voir `machines::Ear`). Même nombre d'unités par
/// décibel qu'avant : l'oreille, qui compte depuis le plus fort entendu, n'a pas à changer.
/// (v398) L'état dit aussi où est la vidéo dans la page (`vr` : gauche, haut, droite, bas, de 0
/// à 1, sa part visible ; `null` sans vidéo) : les machines de soirée ne prennent leurs couleurs
/// que dans son image, pas dans les miniatures ni le bandeau autour.
/// (v457) « Tout le travail fait à partir du son et de la vidéo fonctionne sur YouTube mais pas
/// sur Vimeo, Dailymotion : ça devrait » (Viendax, 6 décembre, 4 h 57). Leur vidéo est dans le
/// cadre de leur lecteur (`player.vimeo.com` dans la page du lecteur du jeu, un cadre de
/// `dailymotion.com` sur son site), où cette page ne va pas : elle n'entendait rien, et sans
/// `vr` les couleurs se prenaient dans toute la page (sur le site de Dailymotion, les
/// miniatures). Maintenant, sans vidéo à elle, `vr` est le cadre du lecteur (`cadre` : le plus
/// grand) ; et tant que le jeu demande le son, la page le demande chaque demi-seconde aux cadres
/// de ces lecteurs (`{__mlb_son:1}`, chacun à son origine), qui écoutent leur vidéo
/// (`SON_CADRE_JS`) et lui renvoient ses niveaux : elle les relaie au jeu tels quels, s'ils
/// viennent d'un de ces cadres et ont la forme `__minelib_son__g,m,a` ; de même les lignes de ce
/// script pour le journal du navigateur, de leur forme seulement (« son du cadre (hôte) : … »,
/// courtes, sur une ligne).
pub const PAGE_JS: &str = r#"(()=>{if(window.top!==window||window.__minelib)return;window.__minelib=1;
const dit=s=>{try{window.chrome.webview.postMessage(s);}catch(e){}};
const CS=/^https:\/\/(player\.vimeo\.com|([a-z0-9-]+\.)*dailymotion\.com)$/;
const orig=f=>{try{return new URL(f.src,location.href).origin;}catch(e){return '';}};
const cadre=()=>{let g=null,ga=0;for(const f of document.querySelectorAll('iframe')){if(!CS.test(orig(f)))continue;
const b=f.getBoundingClientRect();if(b.width>=160&&b.height>=90&&b.width*b.height>ga){g=f;ga=b.width*b.height;}}return g;};
const veut=()=>!!window.__mlb_son&&Date.now()-window.__mlb_son<=2500;
window.addEventListener('message',e=>{const m=e.data&&e.data.__mlb;
if(typeof m==='string'&&CS.test(e.origin)&&veut()&&(/^__minelib_son__\d{1,3},\d{1,3},\d{1,3}$/.test(m)
||/^__minelib_diag__son du cadre \([a-z0-9.-]{1,60}\) : [^\x00-\x1f]{1,60}$/.test(m)))dit(m);});
setInterval(()=>{if(!veut())return;for(const f of document.querySelectorAll('iframe')){const o=orig(f);
if(CS.test(o)&&f.contentWindow)try{f.contentWindow.postMessage({__mlb_son:1},o);}catch(e){}}},500);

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
let vr=null;const vb=v||cadre();if(vb&&innerWidth>0&&innerHeight>0){const b=vb.getBoundingClientRect(),q=(x,n)=>Math.round(Math.min(1,Math.max(0,x/n))*1000)/1000;
vr=[q(b.left,innerWidth),q(b.top,innerHeight),q(b.right,innerWidth),q(b.bottom,innerHeight)];}
const FS=window.__mlb_fin_short;
let o={u:location.href,t:v?Math.round(v.currentTime*1000)/1000:-1,p:v?v.paused:true,a:!!document.querySelector('.ad-showing')||pubShort(),w:attend(),i:i,e:!!(v&&v.ended)||Date.now()-fin<1600||!!(FS&&FS.u===location.href&&Date.now()-FS.t<1600),d:du>0&&isFinite(du)?Math.round(du*1000)/1000:-1,fs:!!document.fullscreenElement,fy:!!(mp&&mp.classList&&mp.classList.contains('ytp-fullscreen')),vr:vr};
if(window.__mlb_tient&&Date.now()<window.__mlb_tient)o.h=true;
if(!v&&dmS&&Date.now()-dmQ<2000){o.t=Math.round((dmS.videoTime||0)*1000)/1000;o.p=!(dmS.playerIsPlaying||dmS.playerIsBuffering);
o.a=!!dmS.adIsPlaying;o.e=dmFin||!!dmS.playerIsReplayScreen;o.i=dmS.videoId&&/^[A-Za-z0-9]{5,12}$/.test(dmS.videoId)?'dm:'+dmS.videoId:'';
o.d=dmS.videoDuration>0?Math.round(dmS.videoDuration*1000)/1000:-1;o.t=Math.round((o.t+(o.p?0:(Date.now()-dmQ)/1000))*1000)/1000;}
const st=JSON.stringify(o);
if(st!==s){s=st;o.n=Date.now();dit('__minelib_state__'+JSON.stringify(o));}},500);
let AC=null,AN=null,AV=null,AT=null,ST=null,AB=null,AS=0,AZ=0,AP=0,AE=0,AQ=null;const tait=()=>{if(AS){AS=0;dit('__minelib_son__0,0,0');}};
const sdits=new Set();const snote=m=>{if(sdits.has(m))return;sdits.add(m);dit('__minelib_diag__son de la page : '+m);};
setInterval(()=>{if(!window.__mlb_son||Date.now()-window.__mlb_son>2500||window.__mlb_lecteur){tait();return;}
const mp=document.getElementById(SH()?'shorts-player':'movie_player');
const v=(mp&&mp.querySelector('video'))||document.querySelector('video');
if(!v||v.paused||v.ended||v.readyState<3||!v.captureStream){AZ=0;tait();return;}
const n=Date.now();if(n-AE<2000){tait();return;}
try{if(v!==AV||AP){AV=v;AP=0;AZ=0;ST=v.captureStream();AT=null;}
const ps=ST.getAudioTracks().filter(t=>t.readyState==='live');const tr=ps[ps.length-1];
if(!tr){snote('pas de piste de son');if(!AZ)AZ=n;else if(n-AZ>2000)AP=1;tait();return;}
if(tr!==AT){if(!AC)AC=new (window.AudioContext||window.webkitAudioContext)();
if(AQ)try{AQ.disconnect();}catch(e){}
AN=AC.createAnalyser();AN.fftSize=1024;AN.smoothingTimeConstant=0.35;AN.minDecibels=-80;AN.maxDecibels=-10;
AQ=AC.createMediaStreamSource(new MediaStream([tr]));AQ.connect(AN);AB=new Uint8Array(AN.frequencyBinCount);AT=tr;snote('écoute sa vidéo');}
if(AC.state!=='running'){snote('son en attente ('+AC.state+')');const r=AC.resume();if(r&&r.catch)r.catch(()=>{});}
AN.getByteFrequencyData(AB);const hz=AC.sampleRate/AN.fftSize;
const moy=(a,b)=>{const i0=Math.max(1,Math.round(a/hz)),i1=Math.min(AB.length-1,Math.round(b/hz));let x=0;for(let i=i0;i<=i1;i++)x+=AB[i];return Math.round(x/Math.max(1,i1-i0+1));};
const sg=moy(40,150),sm=moy(300,2000),sa=moy(4000,12000);
if(sg+sm+sa>0)AZ=0;else if(!AZ)AZ=n;else if(n-AZ>2000){AP=1;snote('rien entendu en 2 s de lecture : écoute reprise');}
AS=1;dit('__minelib_son__'+sg+','+sm+','+sa);}catch(e){AE=n;AP=1;snote('écoute impossible : '+((e&&e.name)||'erreur'));tait();}},40);})();"#;

/// (v457) Dans le cadre du lecteur de Vimeo (`player.vimeo.com`) ou de Dailymotion (un hôte de
/// `dailymotion.com`), et seulement là : tant que la page du dessus le demande (`{__mlb_son:1}`,
/// de la page du lecteur du jeu, du site de Dailymotion ou de celui de Vimeo ; à redire : il
/// s'arrête 2,5 s après la dernière demande), il écoute la vidéo qui joue dans le cadre, comme
/// `PAGE_JS` sur YouTube (`captureStream`, le même analyseur, les mêmes trois bandes, 25 fois
/// par seconde ; le son qu'on entend n'est pas touché ; s'il y a plusieurs vidéos, comme une pub
/// à côté, celle qui joue), et envoie les niveaux à la page du dessus, à ces trois origines
/// seulement : elle les relaie au jeu (`PAGE_JS`). Un seul « 0,0,0 » quand la vidéo s'arrête ou
/// que plus personne ne demande. Il lit, il ne touche à rien. Une ligne au journal du navigateur
/// (`__minelib_diag__`, relayée aussi), une fois par chose : « écoute sa vidéo », « pas de piste
/// de son », ou « écoute impossible » et pourquoi (rien n'a pu être essayé dans un vrai Edge).
pub const SON_CADRE_JS: &str = r#"(()=>{if(window.top===window||window.__mlb_son_cadre)return;
if(!/^(player\.vimeo\.com|([a-z0-9-]+\.)*dailymotion\.com)$/.test(location.hostname))return;window.__mlb_son_cadre=1;
const HAUT=['https://viendax.github.io','https://www.dailymotion.com','https://vimeo.com'];
const dit=s=>{for(const o of HAUT){try{window.top.postMessage({__mlb:s},o);}catch(e){}}};
let veut=0;window.addEventListener('message',e=>{if(HAUT.includes(e.origin)&&e.data&&e.data.__mlb_son===1)veut=Date.now();});
const dits=new Set();const note=m=>{if(dits.has(m))return;dits.add(m);dit('__minelib_diag__son du cadre ('+location.hostname+') : '+m);};
let AC=null,AN=null,AV=null,AT=null,ST=null,AB=null,AS=0;const tait=()=>{if(AS){AS=0;dit('__minelib_son__0,0,0');}};
setInterval(()=>{if(!veut||Date.now()-veut>2500){tait();return;}
const v=[...document.querySelectorAll('video')].find(x=>!x.paused&&!x.ended&&x.readyState>=3);
if(!v||!v.captureStream){tait();return;}
try{if(v!==AV){ST=v.captureStream();AV=v;AT=null;}
const tr=ST.getAudioTracks().find(t=>t.readyState==='live');if(!tr){note('pas de piste de son');tait();return;}
if(tr!==AT){if(!AC)AC=new (window.AudioContext||window.webkitAudioContext)();
AN=AC.createAnalyser();AN.fftSize=1024;AN.smoothingTimeConstant=0.35;AN.minDecibels=-80;AN.maxDecibels=-10;
AC.createMediaStreamSource(new MediaStream([tr])).connect(AN);AB=new Uint8Array(AN.frequencyBinCount);AT=tr;note('écoute sa vidéo');}
if(AC.state==='suspended')AC.resume();
AN.getByteFrequencyData(AB);const hz=AC.sampleRate/AN.fftSize;
const moy=(a,b)=>{const i0=Math.max(1,Math.round(a/hz)),i1=Math.min(AB.length-1,Math.round(b/hz));let x=0;for(let i=i0;i<=i1;i++)x+=AB[i];return Math.round(x/Math.max(1,i1-i0+1));};
AS=1;dit('__minelib_son__'+moy(40,150)+','+moy(300,2000)+','+moy(4000,12000));}catch(e){note('écoute impossible : '+((e&&e.name)||'erreur'));tait();}},40);})();"#;

/// (v489) L'agent de suivi : sur le site de YouTube (le cadre principal, hors Shorts), il tient
/// la vidéo de la page sur la vidéo partagée que lui dit le jeu (`watch::Consigne`,
/// `window.__mlb_suit({v,p,T,m,s,o,e})` : la vidéo `v` est au temps `T` à l'heure `m`, en
/// pause si `p`, gelée si `g`, libre si `l` ; il répond `false` s'il ne s'en charge pas : la
/// page n'est pas celle de cette vidéo). Demandes de Viendax (12 décembre) :
/// « démarrer un peu plus loin la vidéo pour ceux qui n'appuient pas sur play », « sans jamais
/// déplacer les gens dans la vidéo en cours de lecture », « la vidéo était en pause quand j'ai
/// rejoint, elle s'est lancée », « elle chargeait à l'infini […] clique une fois pour faire
/// pause et une fois pour reprendre ».
/// - **Départ calé** (une fois par époque `e`, si `s`, et à la fin d'une pub de la page) : si
///   la page est en pause ou à plus de 0,25 s de la vidéo partagée, elle saute 0,35 s plus loin
///   qu'elle (1 s si ce n'est pas déjà chargé), reste en pause, et part à la milliseconde où la
///   vidéo partagée y arrive. Saut trop lent (plus de 1,5 s de retard) : il recommence avec
///   deux puis trois fois plus d'avance, puis lit sans attendre.
/// - **En lecture, la vitesse seulement** : au-delà de 40 ms d'écart, `playbackRate` s'écarte
///   de 1 de l'écart en secondes (1 % au moins ; 10 % au plus jusqu'à 1 s d'écart, 15 % jusqu'à
///   5 s, 25 % au-delà), et revient à 1 sous 12 ms. Jamais de saut ; rien si le joueur a mis en
///   pause (c'est son geste), ni 1,2 s après un saut qu'il a fait lui-même.
/// - **En pause** : mise en pause et amenée au temps exact, une fois. Page qu'on vient d'ouvrir
///   (`o`) : il attend que la vidéo démarre (20 s au plus), l'arrête à l'instant où le site la
///   lance (et la place au temps exact 0,35 s après, une fois sûr que ce n'est pas une pub), et
///   encore pendant 2,5 s si le site insiste ; ensuite le joueur en fait ce qu'il veut.
/// - **Bloquée** : elle devrait jouer et son temps n'avance plus depuis 4 s (le rond qui tourne
///   sans fin) : pause, puis lecture 0,35 s après ; de nouveau toutes les 6 s tant qu'elle
///   bloque (6 fois au plus ; à partir de la troisième, en la ramenant sur la vidéo partagée).
/// - Pendant une pub de la page (le lecteur dit alors le numéro de la pub : la vidéo se
///   reconnaît à l'adresse de la page, puis au lecteur une fois la pub finie), un temps gelé,
///   une autre vidéo que `v` : rien. Une pub n'est jamais déplacée, et si elle a été arrêtée
///   par erreur (elle démarrait, la page ne la montrait pas encore), elle est relancée. Une
///   vidéo qui vient d'apparaître (page ouverte, fin de pub) n'est touchée qu'après 150 ms.
/// - Personne d'autre près de l'écran (`l`) : rien à tenir, mais une vidéo bloquée est
///   relancée de même.
/// Tant qu'il tient la vidéo lui-même (départ calé, déblocage), il le dit (`window.__mlb_tient`,
/// l'heure jusqu'à laquelle) : `PAGE_JS` l'ajoute à l'état (`h`), et le jeu n'y voit pas un geste
/// du joueur. Une ligne au journal du navigateur par départ calé et par déblocage.
pub const SUIVI_JS: &str = r#"(()=>{if(window.top!==window||window.__mlb_suit)return;
if(!/(^|\.)youtube\.com$/.test(location.hostname))return;
const dit=s=>{try{window.chrome.webview.postMessage(s);}catch(e){}};
const D=m=>dit('__minelib_diag__suivi : '+m);
const P=()=>document.getElementById('movie_player');
const V=()=>{const p=P();return(p&&p.querySelector&&p.querySelector('video'))||null;};
const PUB=()=>!!document.querySelector('.ad-showing');
const NUM=()=>{try{const p=P();return(p&&p.getVideoData&&p.getVideoData().video_id)||'';}catch(e){return'';}};
const ADR=()=>{try{return location.pathname==='/watch'?new URLSearchParams(location.search).get('v')||'':'';}catch(e){return'';}};
const ETAT=p=>{try{return p&&p.getPlayerState?p.getPlayerState():-9;}catch(e){return-9;}};
let c=null,ep=-1,ph=0,au=0,essais=0,mn=0,vuPub=false,permis=false,ouv=false,force=0,regle=false,trim=false;
let derT=-1,derMs=0,coups=0,coupMs=0,libre=0,moi=0,bon=0,pose=0,place=0;
const pos=()=>c.T+(c.p||c.g?0:(Date.now()-c.m)/1000);
const tient=ms=>{window.__mlb_tient=Math.max(window.__mlb_tient||0,Date.now()+ms);};
const taux=(v,r)=>{if(r!==1)regle=true;else if(!regle)return;
if(Math.abs(v.playbackRate-r)>0.004){try{v.playbackRate=r;}catch(e){}}if(r===1)regle=false;};
const joue=(p,v)=>{pose=0;try{if(p&&p.playVideo)p.playVideo();else v.play().catch(()=>{});}catch(e){}};
const arrete=(p,v)=>{pose=Date.now();try{if(p&&p.pauseVideo)p.pauseVideo();else v.pause();}catch(e){}};
const va=(p,v,t)=>{moi=Date.now()+2000;try{if(p&&p.seekTo)p.seekTo(t,true);else v.currentTime=t;}catch(e){}};
const dans=(v,t)=>{try{const b=v.buffered;for(let i=0;i<b.length;i++)if(t>=b.start(i)&&t<=b.end(i)-0.5)return true;}catch(e){}return false;};
const suite=e0=>{let k=0;const voit=()=>{if(e0!==ep||!c||c.p||c.g||c.l)return;const v=V(),p=P();if(!v||PUB())return;
if(v.paused&&!v.ended&&k<3){k++;tient(1200);joue(p,v);setTimeout(voit,500);}};setTimeout(voit,500);};
const cale=(p,v)=>{essais++;const d=+v.duration||0;
let av=(dans(v,pos()+0.35)?0.35:1)*essais;if(av>3)av=3;
let t=pos()+av;if(t<0)t=0;
if(d>0&&t>d-0.5){taux(v,1);return;}
arrete(p,v);va(p,v,t);au=c.m+(t-c.T)*1000;ph=1;tient(av*1000+2500);
const e0=ep,n0=essais;
const tente=()=>{if(e0!==ep||ph!==1||n0!==essais||!c)return;const v2=V(),p2=P();if(!v2){ph=0;return;}
if(PUB()){ph=0;joue(p2,v2);return;}
const n=Date.now();
if(v2.seeking||v2.readyState<3){
if(n>au+1500){ph=0;if(essais<3){permis=true;return;}joue(p2,v2);tient(1200);D('calage trop lent : lecture sans attendre');suite(e0);return;}
mn=setTimeout(tente,30);return;}
if(n<au-3){mn=setTimeout(tente,Math.min(100,au-n));return;}
ph=0;joue(p2,v2);tient(1200);
D('lecture calée à '+t.toFixed(2)+' s (avance '+Math.round(av*1000)+' ms, partie '+Math.round(n-au)+' ms après l\'heure)');
suite(e0);};
mn=setTimeout(tente,30);};
const bloquee=(p,v,n,ramene)=>{if(v.currentTime!==derT||n<libre){derT=v.currentTime;derMs=n;if(coups&&n-coupMs>20000)coups=0;return false;}
if(n-derMs<=4000||n-coupMs<=6000||coups>=6)return false;
coups++;coupMs=n;derMs=n;tient(2000);
D('vidéo bloquée (état '+ETAT(p)+', prête '+v.readyState+') : pause puis lecture, essai '+coups);
arrete(p,v);const e0=ep,k=coups;setTimeout(()=>{if(e0!==ep||!c||c.p||c.g)return;const v2=V(),p2=P();if(!v2)return;
if(PUB()){joue(p2,v2);return;}
if(ramene&&k>=3)va(p2,v2,pos()+0.5);joue(p2,v2);tient(1500);},350);return true;};
const pas=()=>{if(!c)return;const p=P(),v=V(),n=Date.now();
if(!v||ADR()!==c.v){derMs=n;bon=0;return;}
if(PUB()){vuPub=true;bon=0;derMs=n;taux(v,1);if(ph){ph=0;clearTimeout(mn);}
if(pose&&n-pose<4000&&v.paused)joue(p,v);pose=0;place=0;return;}
if(NUM()!==c.v){derMs=n;bon=0;return;}
if(!bon)bon=n;
if(n-bon<150){derMs=n;return;}
if(vuPub){vuPub=false;permis=true;essais=0;}
if(c.g){taux(v,1);derMs=n;return;}
if(c.l){taux(v,1);if(v.paused||v.ended||ETAT(p)===0){derMs=n;return;}bloquee(p,v,n,false);return;}
if(ouv){if(v.paused&&v.played.length===0&&n<c.r+20000){derMs=n;return;}ouv=false;permis=true;force=n+2500;if(!c.p){bon=n+50;derMs=n;return;}}
if(c.p){taux(v,1);derMs=n;
if(permis){permis=false;if(!v.paused){arrete(p,v);tient(1500);}place=n+(n<force?350:0);}
else if(n<force&&!v.paused){arrete(p,v);tient(1500);}
if(place&&n>=place){place=0;if(!v.ended&&Math.abs(v.currentTime-c.T)>0.05){const d=+v.duration||0;va(p,v,d>0?Math.min(c.T,Math.max(0,d-0.3)):c.T);tient(1500);}}
return;}
if(ph===1){derMs=n;return;}
if(v.ended||ETAT(p)===0){taux(v,1);derMs=n;permis=false;return;}
const off=v.currentTime-pos();
if(permis){permis=false;if(v.paused||Math.abs(off)>0.25){cale(p,v);derMs=n;return;}}
if(v.paused){taux(v,1);derMs=n;return;}
if(bloquee(p,v,n,true))return;
if(n<libre||v.seeking||v.readyState<3)return;
const a=Math.abs(off);
if(a>=(trim?0.012:0.04)){trim=true;const k=Math.min(a<=1?0.1:a<=5?0.15:0.25,Math.max(0.01,a));taux(v,off>0?1-k:1+k);}
else{trim=false;taux(v,1);}};
window.__mlb_suit=x=>{if(!x){if(c){const v=V();if(v)taux(v,1);}c=null;ph=0;clearTimeout(mn);return true;}
if(ADR()!==x.v)return false;
x.r=c&&x.e===ep?c.r:Date.now();c=x;
if(x.e!==ep){ep=x.e;ph=0;essais=0;clearTimeout(mn);permis=!!x.s;ouv=!!x.o;force=0;place=0;}pas();return true;};
document.addEventListener('seeking',e=>{if(e.target&&e.target.tagName==='VIDEO'&&Date.now()>moi)libre=Date.now()+1200;},true);
['play','playing'].forEach(k=>document.addEventListener(k,e=>{if(e.target&&e.target.tagName==='VIDEO')pas();},true));
setInterval(pas,100);})();"#;

/// (v444) « Sur la télé, un Short est censé se mettre en pause quand il est fini, même quand il
/// n'y a plus de vidéo dans la playlist après » (Viendax, 5 décembre). YouTube fait tourner un
/// Short en boucle ; la page disait seulement qu'il était fini quand il repartait du début
/// (`PAGE_JS`, v296), et la playlist passait à la suivante s'il y en avait une : sans suivante,
/// il tournait sans fin. Ici, sur un Short de YouTube (le cadre principal seulement), la vidéo se
/// met en pause juste avant sa fin (à 0,3 s, au temps de la vidéo : un minuteur pris quand il
/// reste moins de 2 s, et chaque `timeupdate`) ; si la fin a quand même été manquée (la vidéo
/// repart du début), en pause là. Elle le dit (`window.__mlb_fin_short`, l'adresse et l'heure) :
/// `PAGE_JS` dit « finie » 1,6 s, et la playlist passe à la suivante s'il y en a une, comme
/// avant. Relancée par le joueur (un clic, Entrée), elle repart du début au lieu de sa fin.
/// Rien sur une autre page ni dans un cadre.
pub const FIN_SHORT_JS: &str = r#"(()=>{if(window.top!==window||window.__mlb_fin_short_pose)return;window.__mlb_fin_short_pose=1;
if(!/(^|\.)youtube\.com$/.test(location.hostname))return;
const SH=()=>location.pathname.startsWith('/shorts/');let finie=null;
const fin=v=>{v.pause();finie=v;window.__mlb_fin_short={u:location.href,t:Date.now()};};
const plan=v=>{clearTimeout(v.__mlbT);v.__mlbT=0;
if(!SH()||v.paused||!(v.duration>3)||!isFinite(v.duration))return;
const reste=(v.duration-v.currentTime)/(v.playbackRate||1);
if(reste<=0.3){fin(v);return;}
if(reste<2)v.__mlbT=setTimeout(()=>plan(v),Math.max(20,(reste-0.25)*1000));};
const suit=v=>{if(!v||v.__mlbFin)return;v.__mlbFin=1;let der=-1;
v.addEventListener('timeupdate',()=>{const c=v.currentTime;
if(SH()&&!v.paused&&v.duration>3&&der>v.duration-1.5&&c<1.5)fin(v);
der=c;plan(v);});
['seeked','ratechange','durationchange'].forEach(n=>v.addEventListener(n,()=>plan(v)));
v.addEventListener('play',()=>{if(finie===v){finie=null;if(SH()&&v.duration>3&&v.currentTime>=v.duration-1)v.currentTime=0;}plan(v);});};
setInterval(()=>{if(!SH())return;const mp=document.getElementById('shorts-player');
suit((mp&&mp.querySelector&&mp.querySelector('video'))||document.querySelector('#shorts-player video'));},250);})();"#;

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

#[cfg(test)]
mod tests {
    use super::*;

    /// Lance `page` (du JavaScript) dans Node, s'il est là ; rend ce qu'il écrit.
    fn node(page: &str, nom: &str) -> Option<String> {
        let out = std::process::Command::new("node").arg("--version").output().ok()?;
        if !out.status.success() {
            return None;
        }
        let dir = std::env::temp_dir().join(format!("mlb_{nom}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("page.js");
        std::fs::write(&file, page).unwrap();
        let out = std::process::Command::new("node").arg(&file).output().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        Some(String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    /// (v489) L'agent de suivi dans une fausse page de YouTube (Node, s'il est là ; l'horloge
    /// avancée à la main par pas de 5 ms, une vidéo qui met 60 ms à sauter) :
    /// - reprise après une pause, le geste arrivé 0,6 s après : un saut, en pause tenue, puis
    ///   partie sur la vidéo partagée à moins de 20 ms, vitesse 1 ;
    /// - saut lent (1,9 s, hors de ce qui est chargé) : partie en retard, rattrapée à 10 % au
    ///   plus, sans autre saut ;
    /// - un blocage de 300 ms en lecture : la vitesse seule, ni saut ni pause ;
    /// - page ouverte sur une vidéo partagée en pause : arrêtée à l'instant où le site la
    ///   lance, au temps exact, encore si le site insiste ; plus tard, le joueur la lance : rien ;
    /// - bloquée 4 s : pause puis lecture, dit au journal, tenue ;
    /// - la pause du joueur n'est pas défaite ; pendant une pub rien, puis un départ calé ;
    /// - temps gelé, autre vidéo : rien ; plus de consigne : la vitesse revient à 1.
    #[test]
    fn l_agent_de_suivi_cale_les_departs_et_ne_saute_jamais_en_lecture() {
        let page = include_str!("suivi_banc.js").replace("__SCRIPT__", &serde_json::to_string(SUIVI_JS).unwrap());
        let Some(sortie) = node(&page, "suivi") else {
            eprintln!("Node absent : essai sauté");
            return;
        };
        let v: serde_json::Value = serde_json::from_str(&sortie).unwrap();
        let n = |a: &str, b: &str| v[a][b].as_f64().unwrap_or(f64::NAN);
        let b = |a: &str, b: &str| v[a][b].as_bool().unwrap_or(false);
        // Reprise.
        assert!(b("reprise", "tenuAuDebut") && b("reprise", "enPauseAvant") && !b("reprise", "tenuALaFin"), "{v}");
        assert!(n("reprise", "ecartAuDepartMs").abs() <= 20.0 && n("reprise", "ecartApres3sMs").abs() <= 20.0, "{v}");
        assert!(n("reprise", "sauts") == 1.0 && n("reprise", "taux") == 1.0 && b("reprise", "joue") && n("reprise", "diag") == 1.0, "{v}");
        // Saut lent.
        assert!(n("lent", "ecartAuDepartMs") < -500.0 && n("lent", "sauts") == 1.0 && n("lent", "sautsApres") == 1.0, "{v}");
        assert!(n("lent", "tauxMax") > 1.05 && n("lent", "tauxMax") <= 1.1001 && n("lent", "rattrapeEnMs") > 0.0, "{v}");
        assert!(n("lent", "ecartFinalMs").abs() <= 40.0 && n("lent", "tauxFinal") == 1.0, "{v}");
        // Blocage court.
        assert!(n("blocageCourt", "calme") == 1.0 && n("blocageCourt", "sauts") == 0.0 && n("blocageCourt", "pauses") == 0.0, "{v}");
        assert!(n("blocageCourt", "tauxMax") > 1.0 && n("blocageCourt", "tauxMax") <= 1.1001 && n("blocageCourt", "ecartFinalMs").abs() <= 40.0, "{v}");
        // Ouverte en pause.
        let o = &v["ouvertEnPause"];
        assert!(o["avant"]["paused"] == true && o["avant"]["sauts"] == 0, "elle attend que la vidéo démarre : {v}");
        assert!(o["toutDeSuite"] == true && o["pose"]["paused"] == true && o["pose"]["t"] == 50 && o["pose"]["tenu"] == true, "{v}");
        assert!(o["relanceeParLeSite"] == true && o["joueurJoue"] == true && o["sauts"] == 1, "{v}");
        // Bloquée.
        assert!(n("bloquee", "avant4s") == 0.0 && v["bloquee"]["coup"] == "pause,joue" && b("bloquee", "tenu"), "{v}");
        assert!(b("bloquee", "rejoue") && n("bloquee", "diag") == 1.0 && n("bloquee", "sauts") == 0.0, "{v}");
        // Le reste.
        assert!(b("pauseDuJoueur", "paused") && v["pauseDuJoueur"]["appels"] == "pause" && n("pauseDuJoueur", "taux") == 1.0, "{v}");
        assert!(n("pub", "pendant") == 0.0 && n("pub", "sauts") == 1.0 && n("pub", "ecartMs").abs() <= 20.0 && b("pub", "joue"), "{v}");
        assert!(n("rien", "gel") == 0.0 && n("rien", "autre") == 0.0 && n("rien", "regle") < 1.0, "{v}");
        assert!(n("rien", "rendu") == 1.0 && n("rien", "apres") == 1.0 && n("rien", "sauts") == 0.0, "{v}");
        assert!(b("pause", "paused") && n("pause", "t") == 80.0 && n("pause", "sauts") == 1.0, "{v}");
        // Seul devant l'écran : rien à tenir, mais une vidéo bloquée est relancée quand même.
        assert!(n("seul", "libreTaux") == 1.0 && v["seul"]["coup"] == "pause,joue" && b("seul", "rejoue") && n("seul", "sauts") == 0.0, "{v}");
        // Une pub qui démarre à l'ouverture, arrêtée par erreur avant que la page la montre :
        // relancée, jamais déplacée ; à sa fin, la vidéo est en pause au temps voulu.
        let a = &v["pubAuDepart"];
        assert!(a["arretee"] == true && a["pubRelancee"] == true && a["pendant"] == "joue,pause,joue", "{v}");
        assert!(a["paused"] == true && a["t"] == 50, "{v}");
        // La page dit quand l'agent tient la vidéo.
        assert!(PAGE_JS.contains("if(window.__mlb_tient&&Date.now()<window.__mlb_tient)o.h=true;"));
    }

    /// (v457) « Tout le travail fait à partir du son et de la vidéo fonctionne sur YouTube mais
    /// pas sur Vimeo, Dailymotion » : dans un faux cadre du lecteur de Vimeo (Node, s'il est là),
    /// `SON_CADRE_JS` ne dit rien tant qu'on ne lui demande pas, ni quand c'est une autre page
    /// qui demande ; demandé par la page du lecteur du jeu (ou le site de Vimeo), il écoute la
    /// vidéo qui joue (pas celle d'à côté, arrêtée) et envoie ses trois bandes à la page du
    /// dessus, à ses trois origines seulement ; en pause, puis quand plus personne ne demande,
    /// un seul « 0,0,0 » ; pour le journal, une ligne par chose (il écoute ; une vidéo dont le
    /// son ne se capture pas). Hors d'un cadre, ou dans le cadre d'un autre site, rien.
    #[test]
    fn le_cadre_d_un_lecteur_ecoute_sa_video_quand_on_le_lui_demande() {
        let page = |hote: &str, cadre: bool| {
            format!(
                r#"
const sent=[],diags=[];let now=1000;const intervals=[];const listeners={{}};
global.window=global;window.top={top};
global.location={{hostname:'{hote}'}};
Date.now=()=>now;
global.setInterval=f=>{{intervals.push(f);}};
window.addEventListener=(k,f)=>{{(listeners[k]=listeners[k]||[]).push(f);}};
const track={{readyState:'live'}};
const video={{paused:false,ended:false,readyState:4,captureStream:()=>({{getAudioTracks:()=>[track]}})}};
const arretee={{paused:true,ended:false,readyState:4,captureStream:()=>{{throw new Error('pas celle-là');}}}};
let liste=[arretee,video];global.document={{querySelectorAll:s=>s==='video'?liste:[]}};
global.MediaStream=function(t){{this.t=t;}};
global.AudioContext=function(){{this.state='running';this.sampleRate=48000;
this.createAnalyser=()=>({{frequencyBinCount:512,getByteFrequencyData:a=>{{for(let i=0;i<a.length;i++)a[i]=i<4?200:(i<43?100:50);}}}});
this.createMediaStreamSource=()=>({{connect:()=>{{}}}});}};
{script}
const tick=()=>{{now+=40;intervals.forEach(f=>f());}};
const ask=o=>(listeners.message||[]).forEach(f=>f({{origin:o,data:{{__mlb_son:1}}}}));
tick();const avant=sent.length;
ask('https://evil.example');tick();const autre=sent.length;
ask('https://viendax.github.io');tick();const demande=sent.slice();
video.paused=true;tick();tick();const pause=sent.slice(demande.length);
video.paused=false;const p0=sent.length;ask('https://vimeo.com');tick();const relance=sent.slice(p0);const n=sent.length;
now+=2600;tick();tick();const fin=sent.slice(n);
ask('https://viendax.github.io');liste=[arretee,{{paused:false,ended:false,readyState:4,captureStream:()=>{{throw {{name:'SecurityError'}};}}}}];tick();tick();
console.log(JSON.stringify({{avant,autre,demande,pause,relance,fin,diags,apres:sent.length-n-fin.length,timers:intervals.length}}));
"#,
                top = if cadre {
                    "{postMessage:(m,o)=>(m.__mlb.startsWith('__minelib_son__')?sent:diags).push([m.__mlb,o])}"
                } else {
                    "window"
                },
                script = SON_CADRE_JS,
            )
        };
        let Some(sortie) = node(&page("player.vimeo.com", true), "son_cadre") else {
            eprintln!("Node absent : essai sauté");
            return;
        };
        let v: serde_json::Value = serde_json::from_str(&sortie).unwrap();
        assert_eq!(
            (v["avant"].as_u64(), v["autre"].as_u64()),
            (Some(0), Some(0)),
            "rien sans demande : {v}"
        );
        // Graves (40 à 150 Hz) : 200 ; médiums (300 à 2 000 Hz) : 37 cases à 100 et une à 50 ;
        // aigus : 50. À la page du lecteur du jeu et aux sites de Dailymotion et de Vimeo, rien
        // d'autre.
        let a_tous = |m: &str| {
            let origines = [
                "https://viendax.github.io",
                "https://www.dailymotion.com",
                "https://vimeo.com",
            ];
            serde_json::json!(origines.map(|o| serde_json::json!([m, o])))
        };
        let attendu = a_tous("__minelib_son__200,99,50");
        assert_eq!(v["demande"], attendu, "{v}");
        assert_eq!(
            v["relance"], attendu,
            "redemandé par le site de Vimeo : {v}"
        );
        let un_zero = a_tous("__minelib_son__0,0,0");
        assert_eq!(v["pause"], un_zero, "en pause, un seul 0,0,0 : {v}");
        assert_eq!(v["fin"], un_zero, "plus de demande, un seul 0,0,0 : {v}");
        // Pour le journal du navigateur, une fois chaque chose : il écoute ; puis une vidéo dont
        // le son ne se capture pas, et rien d'autre.
        let journal = |m: &str| {
            a_tous(&format!(
                "__minelib_diag__son du cadre (player.vimeo.com) : {m}"
            ))
        };
        let (a, b) = (
            journal("écoute sa vidéo"),
            journal("écoute impossible : SecurityError"),
        );
        let attendus: Vec<_> = a
            .as_array()
            .unwrap()
            .iter()
            .chain(b.as_array().unwrap())
            .cloned()
            .collect();
        assert_eq!(v["diags"], serde_json::json!(attendus), "{v}");
        assert_eq!(v["apres"].as_u64(), Some(0), "{v}");
        assert_eq!(v["timers"].as_u64(), Some(1));
        for (hote, cadre) in [
            ("player.vimeo.com", false),
            ("www.youtube-nocookie.com", true),
            ("evil.example", true),
        ] {
            let v: serde_json::Value =
                serde_json::from_str(&node(&page(hote, cadre), "son_cadre_non").unwrap()).unwrap();
            assert_eq!(v["timers"].as_u64(), Some(0), "{hote}, cadre {cadre} : {v}");
        }
        // Un autre hôte de Dailymotion (le cadre de son lecteur) : il écoute.
        let v: serde_json::Value = serde_json::from_str(
            &node(&page("geo.dailymotion.com", true), "son_cadre_dm").unwrap(),
        )
        .unwrap();
        assert_eq!(v["demande"], attendu, "{v}");
    }

    /// (v457) Le même, côté page : sur le site de Dailymotion (la vidéo dans le cadre de son
    /// lecteur), `PAGE_JS` dit que la vidéo est dans ce cadre (`vr` : le plus grand des cadres de
    /// lecteur, pas une publicité, ni le petit lecteur d'à côté, ni le cadre caché) ; tant que le
    /// jeu demande le son, il le demande chaque demi-seconde aux cadres des lecteurs seulement,
    /// chacun à son origine, et relaie leurs niveaux et leurs lignes pour le journal, seulement
    /// d'un cadre de lecteur et de la bonne forme ; sans demande du jeu, ni l'un ni l'autre.
    #[test]
    fn la_page_relaie_le_son_du_cadre_de_son_lecteur() {
        let page = format!(
            r#"
global.window=global;window.top=window;
const posted=[];window.chrome={{webview:{{postMessage:s=>posted.push(s)}}}};
global.location={{hostname:'www.dailymotion.com',pathname:'/video/xc1h8aq',href:'https://www.dailymotion.com/video/xc1h8aq?mlb=site',origin:'https://www.dailymotion.com',replace:()=>{{}}}};
global.history={{length:1,back(){{}}}};
global.sessionStorage={{getItem:()=>null,setItem:()=>{{}}}};
global.innerWidth=1280;global.innerHeight=720;
const listeners={{}};window.addEventListener=(k,f)=>{{(listeners[k]=listeners[k]||[]).push(f);}};
const intervals=[];global.setInterval=(f,ms)=>{{intervals.push([f,ms]);}};global.setTimeout=()=>0;
let now=5000;Date.now=()=>now;
const pinged=[];
const frame=(src,w,h)=>({{src,getBoundingClientRect:()=>({{left:100,top:72,right:100+w,bottom:72+h,width:w,height:h}}),contentWindow:{{postMessage:(m,o)=>pinged.push([src,o,m.__mlb_son])}}}});
const frames=[frame('https://geo.dailymotion.com/player/cache.html',0,0),frame('https://www.dailymotion.com/embed/video/xpetit',320,180),frame('https://geo.dailymotion.com/player/xtv3w.html?video=xc1h8aq',960,540),frame('https://ads.example/x',1000,600)];
global.document={{addEventListener(){{}},activeElement:null,querySelector:()=>null,querySelectorAll:s=>s==='iframe'?frames:[],getElementById:()=>null,fullscreenElement:null}};
{script}
const run=ms=>intervals.filter(x=>x[1]===ms).forEach(x=>x[0]());
const msg=o=>(listeners.message||[]).forEach(f=>f(o));
const sons=()=>posted.filter(s=>s.startsWith('__minelib_son__'));
run(500);
const etat=JSON.parse(posted.find(s=>s.startsWith('__minelib_state__')).slice(17));
msg({{origin:'https://geo.dailymotion.com',data:{{__mlb:'__minelib_son__200,99,50'}}}});
const avant=[sons().length,pinged.length];
window.__mlb_son=now;run(500);const pings=pinged.slice();
msg({{origin:'https://geo.dailymotion.com',data:{{__mlb:'__minelib_son__200,99,50'}}}});
msg({{origin:'https://evil.example',data:{{__mlb:'__minelib_son__1,2,3'}}}});
msg({{origin:'https://geo.dailymotion.com',data:{{__mlb:'__minelib_son__1,2,3;x'}}}});
msg({{origin:'https://geo.dailymotion.com',data:'__minelib_son__1,2,3'}});
msg({{origin:'https://player.vimeo.com',data:{{__mlb:'__minelib_son__0,0,0'}}}});
msg({{origin:'https://geo.dailymotion.com',data:{{__mlb:'__minelib_diag__son du cadre (geo.dailymotion.com) : écoute sa vidéo'}}}});
msg({{origin:'https://geo.dailymotion.com',data:{{__mlb:'__minelib_diag__son du cadre (geo.dailymotion.com) : a\nb'}}}});
msg({{origin:'https://geo.dailymotion.com',data:{{__mlb:'__minelib_diag__plein écran : x'}}}});
msg({{origin:'https://evil.example',data:{{__mlb:'__minelib_diag__son du cadre (evil.example) : x'}}}});
const relaye=sons(),journal=posted.filter(s=>s.startsWith('__minelib_diag__'));
now+=2600;msg({{origin:'https://geo.dailymotion.com',data:{{__mlb:'__minelib_son__9,9,9'}}}});run(500);
console.log(JSON.stringify({{vr:etat.vr,avant,pings,relaye,journal,apres:[sons().length,pinged.length]}}));
"#,
            script = PAGE_JS,
        );
        let Some(sortie) = node(&page, "relais_son") else {
            eprintln!("Node absent : essai sauté");
            return;
        };
        let v: serde_json::Value = serde_json::from_str(&sortie).unwrap();
        assert_eq!(
            v["vr"],
            serde_json::json!([0.078, 0.1, 0.828, 0.85]),
            "le cadre du lecteur : {v}"
        );
        assert_eq!(
            v["avant"],
            serde_json::json!([0, 0]),
            "sans demande du jeu, rien : {v}"
        );
        let geo = "https://geo.dailymotion.com/player/xtv3w.html?video=xc1h8aq";
        assert_eq!(
            v["pings"],
            serde_json::json!([
                [
                    "https://geo.dailymotion.com/player/cache.html",
                    "https://geo.dailymotion.com",
                    1
                ],
                [
                    "https://www.dailymotion.com/embed/video/xpetit",
                    "https://www.dailymotion.com",
                    1
                ],
                [geo, "https://geo.dailymotion.com", 1]
            ]),
            "les cadres de Dailymotion, à leur origine : {v}"
        );
        assert_eq!(
            v["relaye"],
            serde_json::json!(["__minelib_son__200,99,50", "__minelib_son__0,0,0"]),
            "seulement d'un cadre de lecteur, de la bonne forme : {v}"
        );
        let ligne = "__minelib_diag__son du cadre (geo.dailymotion.com) : écoute sa vidéo";
        assert_eq!(
            v["journal"],
            serde_json::json!([ligne]),
            "pour le journal, de sa forme seulement : {v}"
        );
        assert_eq!(
            v["apres"],
            serde_json::json!([2, 3]),
            "plus de demande du jeu, plus rien : {v}"
        );
    }

    /// (v488) « En solo aussi, les moteurs des lyres devraient fonctionner à tous les coups » :
    /// dans une fausse page de YouTube (Node, s'il est là), `PAGE_JS` écoute la vidéo qui joue ;
    /// une autre vidéo dans la même balise (sa piste s'ajoute, celle d'avant reste « vivante »
    /// et muette) : c'est la nouvelle qui est suivie, sans un seul niveau nul ; une écoute qui ne
    /// rend plus que des zéros alors que la vidéo joue : reprise à neuf au bout de 2 s
    /// (`captureStream` redemandé), et le son revient ; sans piste de son : un seul « 0,0,0 »,
    /// et reprise toutes les 2 s ; une erreur : pas d'autre essai avant 2 s. Au journal du
    /// navigateur, une ligne par chose.
    #[test]
    fn la_page_de_youtube_reprend_son_ecoute_quand_elle_n_entend_plus_rien() {
        let page = format!(
            r#"
global.window=global;window.top=window;
const posted=[];window.chrome={{webview:{{postMessage:s=>posted.push(s)}}}};
global.location={{hostname:'www.youtube.com',pathname:'/watch',href:'https://www.youtube.com/watch?v=qqlHmu2ZNIs',origin:'https://www.youtube.com',replace:()=>{{}}}};
global.history={{length:1,back(){{}}}};
global.sessionStorage={{getItem:()=>null,setItem:()=>{{}}}};
global.innerWidth=1280;global.innerHeight=720;
window.addEventListener=()=>{{}};
const intervals=[];global.setInterval=(f,ms)=>{{intervals.push([f,ms]);}};global.setTimeout=()=>0;
let now=5000;Date.now=()=>now;
let captures=0,flux=null,erreur=null;
const piste=()=>({{readyState:'live',muette:false}});
const video={{paused:false,ended:false,readyState:4,currentTime:1,duration:200,getBoundingClientRect:()=>({{left:0,top:0,right:1280,bottom:720,width:1280,height:720}}),
captureStream:()=>{{captures++;if(erreur)throw erreur;const f=flux;return {{getAudioTracks:()=>f}};}}}};
const lecteur={{querySelector:s=>s==='video'?video:null,classList:{{contains:()=>false}}}};
global.document={{addEventListener(){{}},activeElement:null,querySelector:s=>s==='video'?video:null,querySelectorAll:()=>[],
getElementById:i=>i==='movie_player'?lecteur:null,fullscreenElement:null,elementFromPoint:()=>null}};
global.MediaStream=function(t){{this.t=t;}};
global.AudioContext=function(){{this.state='running';this.sampleRate=48000;this.resume=()=>Promise.resolve();
this.createAnalyser=()=>({{frequencyBinCount:512,source:null,getByteFrequencyData(a){{const m=!this.source||this.source.muette;for(let i=0;i<a.length;i++)a[i]=m?0:(i<4?200:(i<43?100:50));}}}});
this.createMediaStreamSource=ms=>({{connect(an){{an.source=ms.t[0];}},disconnect(){{}}}});}};
{script}
const sons=()=>posted.filter(s=>s.startsWith('__minelib_son__'));
const tick=()=>{{now+=40;window.__mlb_son=now;intervals.filter(x=>x[1]===40).forEach(x=>x[0]());}};
const pendant=ms=>{{const n0=sons().length;for(let t=0;t<ms;t+=40)tick();return sons().slice(n0);}};
// 1. Elle écoute.
const p1=piste();flux=[p1];const ecoute=pendant(400);
// 2. Une autre vidéo dans la même balise : sa piste s'ajoute, l'ancienne reste « vivante », muette.
const p2=piste();p1.muette=true;flux.push(p2);const suivante=pendant(400);const c2=captures;
// 3. L'écoute ne rend plus que des zéros, la vidéo joue toujours : reprise au bout de 2 s.
p2.muette=true;const p3=piste();const avant=pendant(2000);const c3=captures;flux=[p3];const apres=pendant(400);const c4=captures;
// 4. Plus de piste de son : un seul 0,0,0 ; reprise toutes les 2 s.
p3.readyState='ended';flux=[];const sans=pendant(4400);const c5=captures;
// 5. Une erreur : pas d'autre essai avant 2 s.
erreur={{name:'SecurityError'}};const c6=captures;const refus=pendant(3000);const c7=captures;
console.log(JSON.stringify({{ecoute,suivante,c2,avant:[avant.length,avant.filter(x=>x!=='__minelib_son__0,0,0').length],c3,apres,c4,
sans,c5,refus,essais:c7-c6,journal:posted.filter(s=>s.startsWith('__minelib_diag__'))}}));
"#,
            script = PAGE_JS,
        );
        let Some(sortie) = node(&page, "son_page") else {
            eprintln!("Node absent : essai sauté");
            return;
        };
        let v: serde_json::Value = serde_json::from_str(&sortie).unwrap();
        let fort = "__minelib_son__200,99,50";
        let tous = |k: &str, n: usize| {
            let a = v[k].as_array().unwrap();
            assert_eq!(a.len(), n, "{k} : {v}");
            assert!(a.iter().all(|x| x == fort), "{k} : {v}");
        };
        // 25 niveaux par seconde ; la piste de la vidéo suivante, sans un seul zéro ; une seule
        // écoute demandée jusque-là.
        tous("ecoute", 10);
        tous("suivante", 10);
        assert_eq!(v["c2"].as_u64(), Some(1), "{v}");
        // Deux secondes de zéros (ils sont dits : la vidéo joue), puis l'écoute reprise à neuf.
        assert_eq!(v["avant"], serde_json::json!([50, 0]), "{v}");
        assert_eq!(v["c3"].as_u64(), Some(1), "{v}");
        let apres = v["apres"].as_array().unwrap();
        assert_eq!(apres.len(), 10, "{v}");
        assert!(apres[2..].iter().all(|x| x == fort), "le son revient : {v}");
        assert_eq!(v["c4"].as_u64(), Some(2), "{v}");
        // Sans piste : un seul « 0,0,0 », et deux reprises en 4,4 s.
        assert_eq!(
            v["sans"],
            serde_json::json!(["__minelib_son__0,0,0"]),
            "{v}"
        );
        assert_eq!(v["c5"].as_u64(), Some(4), "{v}");
        // Une erreur : un essai, puis plus rien pendant 2 s.
        assert_eq!(v["refus"], serde_json::json!([]), "{v}");
        assert_eq!(v["essais"].as_u64(), Some(1), "{v}");
        let ligne = |m: &str| format!("__minelib_diag__son de la page : {m}");
        assert_eq!(
            v["journal"],
            serde_json::json!([
                ligne("écoute sa vidéo"),
                ligne("rien entendu en 2 s de lecture : écoute reprise"),
                ligne("pas de piste de son"),
                ligne("écoute impossible : SecurityError"),
            ]),
            "{v}"
        );
    }

    /// (v444) « Un Short est censé se mettre en pause quand il est fini, même quand il n'y a plus
    /// de vidéo dans la playlist après » : dans une fausse page de Short (Node, s'il est là), la
    /// vidéo de 10 s se met en pause juste avant sa fin (pas de boucle), et le dit (pour
    /// `PAGE_JS`) ; relancée, elle repart du début. Une fin manquée (la vidéo repart du début) :
    /// en pause là. Sur une autre page que les Shorts, rien.
    #[test]
    fn un_short_se_met_en_pause_a_sa_fin() {
        let page = format!(
            r#"
const L=[];let now=1000;let timeouts=[];let n=0;const intervals=[];
global.window=global;window.top=window;
global.location={{hostname:'www.youtube.com',pathname:'/shorts/abcdefghijk',href:'https://www.youtube.com/shorts/abcdefghijk'}};
Date.now=()=>now;
global.setInterval=(f)=>{{intervals.push(f);}};
global.setTimeout=(f,ms)=>{{const id=++n;timeouts.push({{id,f,at:now+ms}});return id;}};
global.clearTimeout=(id)=>{{timeouts=timeouts.filter(t=>t.id!==id);}};
function Video(d){{this.duration=d;this.currentTime=0;this.paused=false;this.playbackRate=1;this.h={{}};}}
Video.prototype.addEventListener=function(k,f){{(this.h[k]=this.h[k]||[]).push(f);}};
Video.prototype.fire=function(k){{(this.h[k]||[]).forEach(f=>f());}};
Video.prototype.pause=function(){{this.paused=true;L.push('pause '+this.currentTime.toFixed(2));}};
let cur=new Video(10);
global.document={{getElementById:()=>({{querySelector:()=>cur}}),querySelector:()=>cur}};
{script}
const joue=(v,de,a,pas)=>{{for(let t=de;t<=a+1e-9&&!v.paused;t+=0.05){{now+=50;v.currentTime=Math.min(t,v.duration);
const due=timeouts.filter(x=>x.at<=now);timeouts=timeouts.filter(x=>x.at>now);due.forEach(x=>x.f());
if(Math.round((t-de)*100)%Math.round(pas*100)===0)v.fire('timeupdate');}}}};
intervals.forEach(f=>f());
joue(cur,0,10,0.25);
const fin=cur.currentTime,dit=window.__mlb_fin_short;
cur.paused=false;cur.fire('play');const rejoue=cur.currentTime;
// Une fin manquée : la vidéo repart du début.
const w=new Video(8);cur=w;intervals.forEach(f=>f());
w.currentTime=7.9;w.fire('timeupdate');w.currentTime=0.2;w.fire('timeupdate');
const manquee=w.paused;
// Ailleurs que sur un Short : rien.
const x=new Video(10);cur=x;intervals.forEach(f=>f());location.pathname='/watch';
joue(x,0,10,0.25);
console.log(JSON.stringify({{L,fin,dit:!!dit&&dit.u===location.href.replace('/watch','/shorts/abcdefghijk'),rejoue,manquee,ailleurs:x.paused,timers:intervals.length}}));
"#,
            script = FIN_SHORT_JS,
        );
        let Some(sortie) = node(&page, "fin_short") else {
            eprintln!("Node absent : essai sauté");
            return;
        };
        let v: serde_json::Value = serde_json::from_str(&sortie).unwrap();
        let fin = v["fin"].as_f64().unwrap();
        assert!((9.6..10.0).contains(&fin), "en pause juste avant la fin : {v}");
        assert!(v["dit"].as_bool().unwrap(), "la page le sait : {v}");
        assert_eq!(v["rejoue"].as_f64(), Some(0.0), "relancée, du début : {v}");
        assert!(v["manquee"].as_bool().unwrap(), "fin manquée : en pause au début : {v}");
        assert!(!v["ailleurs"].as_bool().unwrap(), "pas sur une vidéo ordinaire : {v}");
        assert_eq!(v["timers"].as_u64(), Some(1), "une seule boucle par page");
    }
}
