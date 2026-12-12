// Banc d'essai de l'agent de suivi : une fausse page de YouTube, une horloge à la main.
const SRC = __SCRIPT__;
function monde(o = {}) {
  let now = 1_000_000, n = 0, timeouts = [], intervals = [];
  const L = [], msgs = [], h = {};
  const v = { tagName: 'VIDEO', currentTime: o.t || 0, paused: o.paused !== false, ended: false, duration: o.d || 600,
    playbackRate: 1, readyState: 4, seeking: false, joue1: !!o.dejaJoue, bloque: false,
    played: { get length() { return v.joue1 ? 1 : 0; } },
    buffered: { length: 1, start: () => (o.tampon ? o.tampon[0] : 0), end: () => (o.tampon ? o.tampon[1] : (o.d || 600)) } };
  let saut = null, pub = false, num = o.v || 'dQw4w9WgXcQ', seekMs = o.seekMs || 60;
  const fire = k => (h[k] || []).forEach(f => f({ target: v }));
  const p = { querySelector: () => v, getVideoData: () => ({ video_id: num }), getDuration: () => v.duration,
    getPlayerState: () => (v.ended ? 0 : v.paused ? 2 : v.bloque || v.readyState < 3 ? 3 : 1),
    playVideo() { L.push(['joue', now]); if (v.paused) { v.paused = false; fire('play'); if (v.readyState >= 3 && !v.seeking) fire('playing'); } if (o.debloque) v.bloque = false; },
    pauseVideo() { L.push(['pause', now]); if (!v.paused) { v.paused = true; fire('pause'); } },
    seekTo(t) { L.push(['saut', +t.toFixed(3), now]); v.seeking = true; v.readyState = 1; saut = { at: now + seekMs, t }; fire('seeking'); } };
  global.window = global; window.top = window; delete window.__mlb_suit; window.__mlb_tient = 0;
  global.location = { hostname: 'www.youtube.com', pathname: '/watch', search: '?v=' + num, href: 'https://www.youtube.com/watch?v=' + num };
  global.document = { getElementById: i => (i === 'movie_player' ? p : null), querySelector: s => (s === '.ad-showing' ? (pub ? {} : null) : v),
    addEventListener: (k, f) => { (h[k] = h[k] || []).push(f); } };
  window.chrome = { webview: { postMessage: s => msgs.push(s) } };
  const vraiNow = Date.now; Date.now = () => now;
  global.setInterval = (f, ms) => { intervals.push({ f, ms, next: now + ms }); };
  global.setTimeout = (f, ms) => { const id = ++n; timeouts.push({ id, f, at: now + (ms || 0) }); return id; };
  global.clearTimeout = id => { timeouts = timeouts.filter(t => t.id !== id); };
  new Function(SRC)();
  const avance = ms => { for (let i = 0; i < ms; i += 5) { now += 5;
      if (saut && now >= saut.at) { v.currentTime = saut.t; v.seeking = false; v.readyState = 4; saut = null; fire('seeked'); if (!v.paused) fire('playing'); }
      if (!v.paused && !v.seeking && v.readyState >= 3 && !v.bloque && !v.ended) { v.currentTime += 0.005 * v.playbackRate; v.joue1 = true;
        if (v.currentTime >= v.duration) { v.currentTime = v.duration; v.ended = true; v.paused = true; } }
      for (;;) { const due = timeouts.filter(x => x.at <= now); if (!due.length) break; timeouts = timeouts.filter(x => x.at > now); due.forEach(x => x.f()); }
      intervals.forEach(x => { if (now >= x.next) { x.next += x.ms; x.f(); } }); } };
  const pret = () => { window.__mlb_suit({ v: num, p: v.paused, T: v.currentTime, m: now, s: 0, o: 0, e: 0 }); avance(300); };
  return { v, p, L, msgs, fire, avance, pret, now: () => now, setPub: b => { pub = b; }, setNum: s => { num = s; }, setSeekMs: m => { seekMs = m; },
    tenu: () => window.__mlb_tient > now, sauts: () => L.filter(x => x[0] === 'saut').length, fin: () => { Date.now = vraiNow; } };
}
const R = {};
const ID = 'dQw4w9WgXcQ';
// 1. Reprise : tous en pause à 100,0 ; la commande arrive alors que la vidéo partagée est déjà à 100,6.
{ const m = monde({ t: 100, paused: true, dejaJoue: true }); m.pret(); const m0 = m.now(), T0 = 100.6; const ref = () => T0 + (m.now() - m0) / 1000;
  window.__mlb_suit({ v: ID, p: false, T: T0, m: m0, s: 1, o: 0, e: 1 }); const tenuAuDebut = m.tenu();
  m.avance(300); const enPauseAvant = m.v.paused; m.avance(400); const e1 = m.v.currentTime - ref();
  m.avance(3000); R.reprise = { tenuAuDebut, enPauseAvant, ecartAuDepartMs: Math.round(e1 * 1000), ecartApres3sMs: Math.round((m.v.currentTime - ref()) * 1000),
    sauts: m.sauts(), taux: m.v.playbackRate, joue: !m.v.paused, tenuALaFin: m.tenu(), diag: m.msgs.filter(s => s.includes('calée')).length }; m.fin(); }
// 2. Saut lent (900 ms hors du tampon) : part en retard, rattrape à la vitesse, sans autre saut.
{ const m = monde({ t: 100, paused: true, dejaJoue: true, seekMs: 1900, tampon: [90, 100.2] }); m.pret(); const m0 = m.now(), T0 = 100.6; const ref = () => T0 + (m.now() - m0) / 1000;
  window.__mlb_suit({ v: ID, p: false, T: T0, m: m0, s: 1, o: 0, e: 1 }); m.avance(2100); const e1 = m.v.currentTime - ref(); const sautsTot = m.sauts();
  let max = 1, t95 = -1; for (let i = 0; i < 240; i++) { m.avance(50); max = Math.max(max, m.v.playbackRate); if (t95 < 0 && Math.abs(m.v.currentTime - ref()) < 0.03) t95 = (i + 1) * 50; }
  R.lent = { ecartAuDepartMs: Math.round(e1 * 1000), sauts: sautsTot, sautsApres: m.sauts(), tauxMax: +max.toFixed(3), rattrapeEnMs: t95,
    ecartFinalMs: Math.round((m.v.currentTime - ref()) * 1000), tauxFinal: m.v.playbackRate }; m.fin(); }
// 3. En lecture, calée ; la page bloque 300 ms : la vitesse seule la ramène.
{ const m = monde({ t: 50, paused: false, dejaJoue: true }); m.pret(); const m0 = m.now(), T0 = m.v.currentTime; const ref = () => T0 + (m.now() - m0) / 1000;
  window.__mlb_suit({ v: ID, p: false, T: T0, m: m0, s: 0, o: 0, e: 1 }); m.avance(1000); const calme = m.v.playbackRate;
  m.v.readyState = 2; m.avance(300); m.v.readyState = 4; const apresBlocage = Math.round((m.v.currentTime - ref()) * 1000);
  let max = 1; for (let i = 0; i < 100; i++) { m.avance(50); max = Math.max(max, m.v.playbackRate); }
  R.blocageCourt = { calme, apresBlocageMs: apresBlocage, tauxMax: +max.toFixed(3), ecartFinalMs: Math.round((m.v.currentTime - ref()) * 1000), tauxFinal: m.v.playbackRate, sauts: m.sauts(), pauses: m.L.filter(x => x[0] === 'pause').length }; m.fin(); }
// 4. Page qu'on vient d'ouvrir alors que la vidéo partagée est en pause à 50,0 : elle démarre toute seule, puis reste en pause à 50,0.
{ const m = monde({ t: 48, paused: true }); const c = { v: ID, p: true, T: 50, m: m.now(), s: 1, o: 1, e: 7 };
  window.__mlb_suit(c); m.avance(300); window.__mlb_suit({ ...c }); const avant = { paused: m.v.paused, sauts: m.sauts() };
  m.p.playVideo(); const toutDeSuite = m.v.paused; m.avance(500); const pose = { paused: m.v.paused, t: m.v.currentTime, tenu: m.tenu() };
  m.p.playVideo(); m.avance(300); const relanceeParLeSite = m.v.paused;      // le site insiste : remise en pause
  m.avance(3000); m.p.playVideo(); m.avance(500);                                // plus tard, le joueur appuie sur lecture : on n'y touche plus
  R.ouvertEnPause = { avant, toutDeSuite, pose, relanceeParLeSite, joueurJoue: !m.v.paused, sauts: m.sauts() }; m.fin(); }
// 5. Bloquée : elle devrait jouer, le temps n'avance plus.
{ const m = monde({ t: 30, paused: false, dejaJoue: true, debloque: true }); m.pret(); const m0 = m.now();
  window.__mlb_suit({ v: ID, p: false, T: m.v.currentTime, m: m0, s: 0, o: 0, e: 1 }); m.avance(1000); m.v.bloque = true; m.avance(3900); const avant4s = m.L.length;
  m.avance(700); const coup = m.L.map(x => x[0]).join(','); const tenu = m.tenu(); m.avance(1500);
  R.bloquee = { avant4s, coup, tenu, rejoue: !m.v.paused && !m.v.bloque, diag: m.msgs.filter(s => s.includes('bloquée')).length, sauts: m.sauts() }; m.fin(); }
// 6. Le joueur met en pause : l'agent n'y touche pas.
{ const m = monde({ t: 30, paused: false, dejaJoue: true }); m.pret(); const m0 = m.now();
  window.__mlb_suit({ v: ID, p: false, T: m.v.currentTime, m: m0, s: 0, o: 0, e: 1 }); m.avance(1000); m.p.pauseVideo(); m.avance(6000);
  R.pauseDuJoueur = { paused: m.v.paused, appels: m.L.map(x => x[0]).join(','), taux: m.v.playbackRate }; m.fin(); }
// 7. Notre pub : rien pendant ; à sa fin, calée d'un coup sur la vidéo partagée (les autres ont continué).
{ const m = monde({ t: 5, paused: false, dejaJoue: true }); const m0 = m.now(), T0 = 40; const ref = () => T0 + (m.now() - m0) / 1000;
  m.setPub(true); m.setNum('PUBPUBPUBPU'); window.__mlb_suit({ v: ID, p: false, T: T0, m: m0, s: 1, o: 0, e: 1 }); m.avance(8000); const pendant = m.L.length;
  m.setPub(false); m.setNum(ID); m.v.currentTime = 12; m.avance(2500);
  R.pub = { pendant, sauts: m.sauts(), ecartMs: Math.round((m.v.currentTime - ref()) * 1000), joue: !m.v.paused }; m.fin(); }
// 8. Temps gelé, autre vidéo, plus de consigne : rien, et la vitesse revient à 1.
{ const m = monde({ t: 30, paused: false, dejaJoue: true }); m.pret(); const m0 = m.now();
  window.__mlb_suit({ v: ID, g: 1, T: 10, m: m0, s: 1, o: 0, e: 1 }); m.avance(3000); const gel = m.L.length;
  const pris = window.__mlb_suit({ v: 'AAAAAAAAAAA', p: false, T: 10, m: m0, s: 1, o: 0, e: 2 }); m.avance(3000); const autre = m.L.length + (pris ? 100 : 0);
  window.__mlb_suit({ v: ID, p: false, T: 29.5, m: m.now() - 4000, s: 0, o: 0, e: 3 }); m.avance(300); const regle = m.v.playbackRate;
  window.__mlb_suit(null); const rendu = m.v.playbackRate; m.avance(2000);
  R.rien = { gel, autre, regle, rendu, apres: m.v.playbackRate, sauts: m.sauts() }; m.fin(); }
// 9. Vidéo partagée en pause à 80, page en lecture ailleurs : en pause à 80 pile (un saut en pause).
{ const m = monde({ t: 75, paused: false, dejaJoue: true }); m.pret();
  window.__mlb_suit({ v: ID, p: true, T: 80, m: m.now(), s: 1, o: 0, e: 1 }); m.avance(500);
  R.pause = { paused: m.v.paused, t: m.v.currentTime, sauts: m.sauts() }; m.fin(); }
// 10. Seul devant l'écran (rien à tenir), la vidéo bloque : pause puis lecture, sans saut ni vitesse.
{ const m = monde({ t: 30, paused: false, dejaJoue: true, debloque: true }); m.pret();
  window.__mlb_suit({ v: ID, l: 1, T: 0, m: m.now(), s: 0, o: 0, e: 1 }); m.avance(1000); m.v.currentTime += 3; m.avance(2000); const libreTaux = m.v.playbackRate;
  m.v.bloque = true; m.avance(4600); const coup = m.L.map(x => x[0]).join(','); m.avance(1500);
  R.seul = { libreTaux, coup, rejoue: !m.v.paused && !m.v.bloque, sauts: m.sauts() }; m.fin(); }
// 11. Page ouverte sur une vidéo partagée en pause, mais c'est une pub qui démarre (et la page ne le montre que 200 ms après) :
//     la pub arrêtée par erreur est relancée ; à sa fin, la vidéo est mise en pause au temps voulu.
{ const m = monde({ t: 0, paused: true }); const c = { v: ID, p: true, T: 50, m: m.now(), s: 1, o: 1, e: 7 };
  window.__mlb_suit(c); m.avance(400); m.p.playVideo(); const arretee = m.v.paused; m.avance(200); m.setPub(true); m.setNum('PUBPUBPUBPU'); m.avance(300);
  const pubRelancee = !m.v.paused; m.avance(5000); const pendant = m.L.map(x => x[0]).join(',');
  m.setPub(false); m.setNum(ID); m.v.currentTime = 0; m.avance(600);
  R.pubAuDepart = { arretee, pubRelancee, pendant, paused: m.v.paused, t: m.v.currentTime }; m.fin(); }
console.log(JSON.stringify(R));
