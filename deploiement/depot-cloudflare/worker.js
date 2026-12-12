// Minelib (v508) : la façade Cloudflare d'un dépôt Minelib. Voir LISEZMOI.md.
//
// Les relais s'y connectent en WebSocket (wss://<nom>.<sous-domaine>.workers.dev) ; elle passe
// la connexion au dépôt, qui est derrière Cloudflare lui aussi. Elle ne transmet rien de qui
// se connecte (ni son adresse, ni son pays, ni son logiciel) : seulement ce qu'il faut pour
// ouvrir le WebSocket. Le dépôt ne voit donc que Cloudflare, et les relais aussi.
//
// Réglage (Settings → Variables and Secrets, type « Secret ») :
//   ORIGINE  l'adresse du dépôt derrière Cloudflare (https://…), celle de son serveur web qui
//            passe les WebSocket à la façade du dépôt (`facade = …` dans son depot.txt).
//            Secrète : elle n'est écrite nulle part ailleurs.

export default {
  async fetch(request, env) {
    if ((request.headers.get("Upgrade") || "").toLowerCase() !== "websocket") {
      return new Response("Dépôt Minelib : WebSocket seulement.\n", {
        status: 426,
        headers: { "content-type": "text/plain; charset=utf-8" },
      });
    }
    if (!env.ORIGINE) {
      return new Response("Dépôt Minelib : pas réglé.\n", { status: 503 });
    }
    const h = new Headers();
    h.set("Upgrade", "websocket");
    for (const n of ["Sec-WebSocket-Key", "Sec-WebSocket-Version"]) {
      const v = request.headers.get(n);
      if (v) h.set(n, v);
    }
    try {
      return await fetch(env.ORIGINE, { method: "GET", headers: h });
    } catch (e) {
      return new Response("Dépôt Minelib : injoignable.\n", { status: 502 });
    }
  },
};
