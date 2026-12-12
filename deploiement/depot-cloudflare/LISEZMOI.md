# La façade Cloudflare d'un dépôt Minelib (0 €, sans carte bancaire)

(v508) Un dépôt (`deploiement/depot-linux`) se joint par iroh, sans port ouvert. Celui-ci
ajoute un deuxième chemin : du WebSocket chez Cloudflare, pour un dépôt qui est déjà derrière
Cloudflare (une machine dont le site passe par Cloudflare, nuage orange). Les relais
l'écrivent `wss://depot.<sous-domaine>.workers.dev` dans `depots.txt` ; s'ils ne joignent pas
le dépôt par iroh (ou mal), ils passent par là.

- Ce que voit chacun : le relais ne voit que Cloudflare ; le dépôt aussi (le Worker ne lui
  transmet ni l'adresse du relais, ni son pays, ni son logiciel) ; l'adresse du dépôt
  derrière Cloudflare n'est écrite que dans les secrets du Worker.
- Gratuit, sans carte : 100 000 demandes par jour ; un relais en fait une par connexion.

## Mettre en place

1. **Le dépôt** : dans son `depot.txt`, une façade (`facade = 127.0.0.1:27660`, ou
   l'adresse où son serveur web la joint), puis relancer le dépôt. Son serveur web, derrière
   Cloudflare, passe une adresse à cette façade, par exemple avec Caddy :
   `depot.exemple.fr { reverse_proxy 127.0.0.1:27660 }`.
2. **Worker** : sur dash.cloudflare.com (un compte sans carte suffit ; le même que celui du
   TURN, `deploiement/cloudflare-turn`, pour que son sous-domaine ne dise rien d'autre que ce
   qu'on veut), Workers & Pages → Create → Worker, nom `depot` → Deploy, puis Edit code :
   remplacer tout le code par celui de `worker.js` → Deploy.
3. **Secret du Worker** : Settings → Variables and Secrets → Add, type « Secret » :
   `ORIGINE` = l'adresse du dépôt derrière Cloudflare (`https://depot.exemple.fr`).
4. **Essai** : `https://depot.<sous-domaine>.workers.dev` dans un navigateur répond « Dépôt
   Minelib : WebSocket seulement. » Un relais lancé avec `MINELIB_ESSAI_DEPOT` (le test
   `on_the_real_network_a_relay_reaches_a_depot_through_iroh_servers` de
   `crates/relay/src/depot_serveur.rs`) y pose, relit et efface deux objets.
5. **Dans le dépôt du jeu** : `depots.txt`, une ligne `wss://depot.<sous-domaine>.workers.dev
   <nom> [pays]`, avec le **même nom** que la ligne `iroh:` de cette machine (les relais ne
   prennent jamais deux fois la même machine pour un même monde).
