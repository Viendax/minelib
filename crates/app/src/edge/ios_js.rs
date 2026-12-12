//! (v515) Le navigateur des écrans sur iPhone et iPad (`ios.rs`) : ce que ses pages reçoivent en
//! JavaScript à la place des évènements du système.
//!
//! Sous Windows (Edge) et sur Android (le WebView), le jeu donne à la page de vrais évènements de
//! souris et de clavier. Le WKWebView d'Apple ne le permet pas : le pont de l'iPhone
//! ([`PONT_JS`], posé au début de chaque page) les fabrique dans la page (pointeur, souris,
//! molette, touches, texte), et il garde dans la page le plein écran qu'elle demande (sur
//! iPhone, il ouvrirait le lecteur d'Apple par-dessus le jeu). Il donne aussi aux scripts du jeu
//! `window.chrome.webview.postMessage`, comme dans Edge, par les messages de WebKit.
//!
//! Sans iPhone : ses textes sont essayés sur PC.

use super::proto;

/// Le nom du canal des messages de la page au jeu (`window.webkit.messageHandlers.minelib`).
pub const CANAL: &str = "minelib";

/// Une chaîne JavaScript (guillemets compris) qui vaut `s`.
pub fn chaine(s: &str) -> String {
    serde_json::to_string(s)
        .unwrap_or_else(|_| "\"\"".into())
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

/// Le pont de l'iPhone, posé au tout début de chaque page principale (avant ses scripts).
pub const PONT_JS: &str = r#"(()=>{if(window.top!==window)return;
const h=window.webkit&&window.webkit.messageHandlers&&window.webkit.messageHandlers.minelib;
window.chrome=window.chrome||{};
if(!window.chrome.webview||!window.chrome.webview.__mlb){window.chrome.webview={__mlb:1,postMessage:m=>{try{h.postMessage(typeof m==='string'?m:JSON.stringify(m));}catch(e){}}};}
if(window.__mlb_ios)return;
const ST='__mlb_plein';
let tenu=false,cible=null,bas=null,survol=null;
const el=(x,y)=>document.elementFromPoint(x,y)||document.body||document.documentElement;
const base=(x,y,b)=>({bubbles:true,cancelable:true,composed:true,clientX:x,clientY:y,screenX:x,screenY:y,button:0,buttons:b,view:window,detail:1});
const ptr=(t,e,x,y,b)=>{try{return e.dispatchEvent(new PointerEvent(t,Object.assign(base(x,y,b),{pointerId:1,pointerType:'mouse',isPrimary:true,pressure:b?0.5:0})));}catch(_){return true;}};
const mse=(t,e,x,y,b)=>{try{return e.dispatchEvent(new MouseEvent(t,base(x,y,b)));}catch(_){return true;}};
const champ=e=>e&&e.closest?e.closest('input,textarea,select,[contenteditable=""],[contenteditable="true"]'):null;
const plein=v=>{
const s0=document.getElementById(ST),pris=document.querySelector('[data-mlb-plein]');
if(s0||pris){if(s0)s0.remove();if(pris)pris.removeAttribute('data-mlb-plein');try{window.dispatchEvent(new Event('resize'));}catch(_){}return;}
if(!v){const vs=[...document.querySelectorAll('video')].filter(x=>x.offsetWidth>0&&x.offsetHeight>0);vs.sort((a,b)=>b.offsetWidth*b.offsetHeight-a.offsetWidth*a.offsetHeight);v=vs[0];}
if(!v)return;
const c=(v.closest&&v.closest('#movie_player,.html5-video-player'))||v;
c.setAttribute('data-mlb-plein','1');
const s=document.createElement('style');s.id=ST;
s.textContent='[data-mlb-plein]{position:fixed!important;left:0!important;top:0!important;right:0!important;bottom:0!important;width:100vw!important;height:100vh!important;max-width:none!important;max-height:none!important;margin:0!important;z-index:2147483647!important;background:#000!important;transform:none!important}[data-mlb-plein] video,video[data-mlb-plein]{width:100%!important;height:100%!important;left:0!important;top:0!important;object-fit:contain!important}';
(document.head||document.documentElement).appendChild(s);
try{window.dispatchEvent(new Event('resize'));}catch(_){}
};
try{
const fp=function(){plein(this.tagName==='VIDEO'?this:(this.querySelector?this.querySelector('video'):null));return Promise.resolve();};
Element.prototype.requestFullscreen=fp;Element.prototype.webkitRequestFullscreen=fp;Element.prototype.webkitRequestFullScreen=fp;
HTMLVideoElement.prototype.webkitEnterFullscreen=function(){plein(this);};HTMLVideoElement.prototype.webkitEnterFullScreen=function(){plein(this);};
const sortie=function(){if(document.getElementById(ST))plein();return Promise.resolve();};
document.exitFullscreen=sortie;document.webkitExitFullscreen=sortie;document.webkitCancelFullScreen=sortie;
}catch(_){}
const curseur=(f,k,sh)=>{
if(typeof f.selectionStart!=='number'||f.selectionStart===null)return;
const n=f.value.length,a=f.selectionStart,b=f.selectionEnd;
if(sh){if(k==='ArrowLeft')f.setSelectionRange(Math.max(0,a-1),b,'backward');else if(k==='ArrowRight')f.setSelectionRange(a,Math.min(n,b+1),'forward');else if(k==='Home')f.setSelectionRange(0,b,'backward');else if(k==='End')f.setSelectionRange(a,n,'forward');return;}
let q=a;if(k==='ArrowLeft')q=a===b?Math.max(0,a-1):a;else if(k==='ArrowRight')q=a===b?Math.min(n,b+1):b;else if(k==='Home')q=0;else if(k==='End')q=n;
f.setSelectionRange(q,q);
};
window.__mlb_ios={
souris(g,x,y){
const e=el(x,y);
if(g===0){const t=tenu&&cible&&cible.isConnected?cible:e;
if(!tenu&&e!==survol){if(survol&&survol.isConnected){ptr('pointerout',survol,x,y,0);mse('mouseout',survol,x,y,0);}ptr('pointerover',e,x,y,0);mse('mouseover',e,x,y,0);survol=e;}
ptr('pointermove',t,x,y,tenu?1:0);mse('mousemove',t,x,y,tenu?1:0);return;}
if(g===1){tenu=true;cible=e;bas=[x,y];ptr('pointerdown',e,x,y,1);mse('mousedown',e,x,y,1);
const f=champ(e);if(f){try{f.focus({preventScroll:true});}catch(_){}}else{const a=document.activeElement;if(a&&champ(a)){try{a.blur();}catch(_){}}}return;}
if(g===2){if(!tenu)return;tenu=false;const c=cible&&cible.isConnected?cible:e;
ptr('pointerup',c,x,y,0);mse('mouseup',c,x,y,0);
if(bas&&Math.abs(bas[0]-x)<16&&Math.abs(bas[1]-y)<16)mse('click',c,x,y,0);
cible=null;bas=null;}
},
molette(x,y,dy){
const px=-dy*100/120;let e=el(x,y),ok=true;
try{ok=e.dispatchEvent(new WheelEvent('wheel',{bubbles:true,cancelable:true,composed:true,clientX:x,clientY:y,deltaX:0,deltaY:px,deltaMode:0}));}catch(_){}
if(!ok)return;
while(e&&e!==document.body&&e!==document.documentElement){const s=getComputedStyle(e);
if(/(auto|scroll|overlay)/.test(s.overflowY)&&e.scrollHeight>e.clientHeight+1){const a=e.scrollTop;e.scrollTop+=px;if(e.scrollTop!==a)return;}
e=e.parentElement;}
window.scrollBy(0,px);
},
touche(k,c,vk,t,cmd,m){
const e=document.activeElement||document.body;
const o={key:k,code:c,bubbles:true,cancelable:true,composed:true,altKey:!!(m&1),ctrlKey:!!(m&2),metaKey:!!(m&4),shiftKey:!!(m&8)};
const ev=ty=>{const x=new KeyboardEvent(ty,o);try{Object.defineProperty(x,'keyCode',{get:()=>vk});Object.defineProperty(x,'which',{get:()=>vk});}catch(_){}return x;};
const libre=e.dispatchEvent(ev('keydown'));
if(libre){const f=champ(e);try{
if(cmd==='selectAll'||cmd==='copy'||cmd==='cut'||cmd==='paste'||cmd==='undo'||cmd==='redo')document.execCommand(cmd);
else if(k==='Backspace'&&f)document.execCommand('delete');
else if(k==='Delete'&&f)document.execCommand('forwardDelete');
else if(k==='Enter'&&f){if(f.tagName==='TEXTAREA'||f.isContentEditable)document.execCommand('insertLineBreak');else if(f.form){if(f.form.requestSubmit)f.form.requestSubmit();else f.form.submit();}}
else if(f&&(k==='ArrowLeft'||k==='ArrowRight'||k==='Home'||k==='End'))curseur(f,k,!!(m&8));
else if(k==='Escape'&&document.getElementById(ST))plein();
}catch(_){}}
e.dispatchEvent(ev('keyup'));
},
plein:()=>plein()
};
})();"#;

/// La souris dans la page : `genre` 0 déplacement, 1 appui, 2 relâche (le bouton gauche), en
/// pixels de la page.
pub fn souris(genre: u8, x: i32, y: i32) -> String {
    format!("window.__mlb_ios&&window.__mlb_ios.souris({genre},{x},{y})")
}

/// La molette : `dy` en crans de 120 (comme sous Windows ; vers le bas, négatif).
pub fn molette(x: i32, y: i32, dy: i32) -> String {
    format!("window.__mlb_ios&&window.__mlb_ios.molette({x},{y},{dy})")
}

/// Le texte tapé, dans le champ de la page qui a le focus (comme `Input.insertText` sur PC et
/// sur Android).
pub fn texte(t: &str) -> String {
    format!(
        "(()=>{{try{{document.execCommand('insertText',false,{});}}catch(e){{}}}})()",
        chaine(t)
    )
}

/// Une touche nommée par le jeu (`proto::key_event` : les mêmes que sous Windows), appuyée puis
/// relâchée ; `None` pour une touche que la page ne reçoit pas.
pub fn touche(nom: &str) -> Option<String> {
    let t = proto::key_event(nom)?;
    let ou_rien = |s: Option<&str>| s.map_or_else(|| "null".to_string(), chaine);
    Some(format!(
        "window.__mlb_ios&&window.__mlb_ios.touche({},{},{},{},{},{})",
        chaine(t.key),
        chaine(t.code),
        t.vk,
        ou_rien(t.text),
        ou_rien(t.command),
        t.modifiers
    ))
}

/// Le « double clic » du jeu sur le lecteur (sur PC, le plein écran de YouTube) : la vidéo la
/// plus grande de la page la remplit, ou la rend (dans la page : voir le module).
pub const DOUBLE_JS: &str = "window.__mlb_ios&&window.__mlb_ios.plein()";

/// (v515) Sur iPhone, une page ne règle pas le volume de ses vidéos (seuls les boutons du
/// téléphone le font) : à 0, elles se taisent ; au-dessus, elles reprennent le son.
pub fn muet(volume: f32) -> String {
    let muet = volume <= 0.001;
    format!(
        "(()=>{{const m={muet};document.querySelectorAll('video,audio').forEach(v=>{{v.muted=m;}});\
         const p=document.getElementById('movie_player');\
         if(p&&p.mute&&p.unMute){{if(m)p.mute();else p.unMute();}}}})()"
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_iphone_bridge_writes_valid_calls() {
        assert_eq!(chaine("a\"b\\c\u{2028}"), "\"a\\\"b\\\\c\\u2028\"");
        assert_eq!(
            souris(1, 640, 360),
            "window.__mlb_ios&&window.__mlb_ios.souris(1,640,360)"
        );
        assert_eq!(
            molette(5, 6, -120),
            "window.__mlb_ios&&window.__mlb_ios.molette(5,6,-120)"
        );
        assert!(texte("é \"x\"").contains("insertText',false,\"é \\\"x\\\"\")"));
        let entree = touche("enter").unwrap();
        assert_eq!(
            entree,
            "window.__mlb_ios&&window.__mlb_ios.touche(\"Enter\",\"Enter\",13,\"\\r\",null,0)"
        );
        assert!(touche("ctrl+a").unwrap().contains("\"selectAll\",2)"));
        assert!(touche("char:k")
            .unwrap()
            .contains("(\"k\",\"KeyK\",75,null,null,0)"));
        assert!(touche("ctrl+escape").is_none());
        // Le pont : celui d'Edge pour les scripts du jeu, et rien deux fois dans une page.
        assert!(PONT_JS.contains("window.webkit.messageHandlers.minelib"));
        assert!(PONT_JS.contains(&format!("messageHandlers.{CANAL}")));
        assert!(PONT_JS.contains("window.chrome.webview={__mlb:1,postMessage:"));
        assert!(PONT_JS.contains("if(window.__mlb_ios)return;"));
        assert!(PONT_JS.contains("HTMLVideoElement.prototype.webkitEnterFullscreen"));
        assert!(muet(0.0).contains("const m=true"));
        assert!(muet(0.4).contains("const m=false"));
    }
}
