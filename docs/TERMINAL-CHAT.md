> Évolution produit ultérieure : [PRODUCT-LAB.md](PRODUCT-LAB.md) décrit maintenant assistant, tableau de bord, carnet de preuves, bureau enrichi et navigateur Playwright optionnel. [PRODUCT-VALIDATION.md](PRODUCT-VALIDATION.md) contient la validation actuelle. Les limites « pas de DOM navigateur » ci-dessous concernent le binaire Rust seul et la tranche historique.

> Mise à jour accès PC : profils temporisés `full` automatique / `supervised` réglable et appels bureau Windows désormais implémentés. Les descriptions antérieures « toujours demander » concernent le mode historique, pas `full`. Contrat actuel : [HOST-EXECUTION.md](HOST-EXECUTION.md). UAC non implémenté.

> **Validation et exécution étendue** : le workspace est désormais compilé et testé en CI Linux et Windows. Voir [les résultats exacts](ACCESS-VALIDATION.md) et [l’accès PC optionnel](HOST-EXECUTION.md). Les anciens blocages locaux décrits lors de l’implémentation initiale ont été contournés par cette CI.

# Interface conversationnelle native

L’ouverture interactive (`proxtrace --workspace CHEMIN`) présente désormais une conversation en terminal, pas une page Web. L’interface de lancement et le mode texte `serve` sont conservés. Aucun fournisseur de modèle, compte ou abonnement n’est ajouté.

```text
 Proxtrace  admitted · mon-agent
 C:\projets\exemple · tunnel connected
 ─────────────────────────────────────────────────────────────────────
 Proxtrace — conversation sécurisée et actions distantes
 Vous · Peux-tu vérifier les tests ?
 Système · Message #1 en attente de lecture via chat-v1 ; aucune réponse simulée.
 Agent · Je vais lire les fichiers de test.
 Action · 14:32 · read.done · tests/exemple.rs

 APPROBATION · fs.write wants to write tests/exemple.rs · y oui / n non / t motif
 ─────────────────────────────────────────────────────────────────────
 ❯ /status_
 ─────────────────────────────────────────────────────────────────────
 /help · Tab compléter · ↑↓ historique · ←→ défiler
 Échap panneaux · Ctrl-C quitter · chat-v1 requis côté agent
```

Aperçu illustratif, pas une capture d’exécution Windows. Les états et libellés du moteur historique restent en anglais ; les nouvelles commandes sont présentées en français.

## Compiler et lancer sous Windows

Installer Rust via rustup avec la chaîne MSVC et les outils de compilation C++ de Visual Studio (Windows SDK inclus). Le dépôt fixe Rust 1.85.1 dans `rust-toolchain.toml`.

```powershell
cargo build --workspace --release --locked
cargo test --workspace --locked
.\target\release\proxtrace.exe --workspace "C:\projets\exemple"
# ou, pour développer :
cargo run -p proxtrace-app -- --workspace "C:\projets\exemple"
```

Certaines suites existantes lancent des scripts Unix : la CI exécute les tests sur Linux et compile tous les tests sous Windows. Pour la distribution complète, conserver les programmes `px-*` et les instructions d’installation/outils existantes du README. Le tunnel et les outils suivent toujours les mécanismes existants d’installation, de confiance par hash et de permissions. Utiliser de préférence Windows Terminal, avec une police Unicode.

## Commandes

| Commande | Effet |
| --- | --- |
| `/help` | Commandes, raccourcis et explication du transport |
| `/status` | État réel du noyau, agent, tunnel, interrogation passée du chat |
| `/folder` | Chemin du dossier partagé |
| `/pair` | Ouvre le panneau Session : l’agent doit appeler `pair/begin` ; le code ne passe jamais dans le chat |
| `/permissions` | Ouvre le panneau Policy existant, modifiable au clavier |
| `/journal` | Ouvre le panneau Session et son historique d’audit |
| `/panels` | Accès aux panneaux historiques Session/Policy/Tools/Settings |
| `/clear` | Efface seulement la conversation affichée, pas l’audit, ni les messages en attente, ni l’historique de saisie |
| `/access` | Permissions PC temporaires et avertissements ; sous-commandes décrites dans le guide d’exécution |
| `/stop` | Révocation et fermeture d’urgence de la session, comme Ctrl-X |
| `/quit` | Ferme la session et arrête le tunnel via le chemin de fermeture existant |

Entrée envoie, ↑/↓ parcourent les 128 dernières saisies et restaurent le brouillon ; Tab complète un préfixe de commande non ambigu. ←/→ parcourent la conversation par cinq lignes ; Échap bascule entre conversation et panneaux. Ctrl-C ferme proprement. Ctrl-X révoque et ferme la session en urgence ; Ctrl-R révoque seulement la nouvelle permission d’exécution PC, même pendant une approbation. La saisie est une ligne éditable en fin de texte (retour arrière Unicode), limitée à 4096 octets UTF-8. Pas de sélection, curseur horizontal ou édition multiligne.

Dans les panneaux, les raccourcis existants restent actifs : Tab/change d’onglet, flèches/navigation, Entrée/action sur la ligne, `q`/fermeture ; le pied de panneau décrit les actions contextuelles. Pendant une approbation, **la saisie du chat est suspendue** : `y` accepte, `n` refuse, `t` ouvre le motif du refus. Le brouillon n’est pas envoyé ni effacé. La saisie du motif utilise le panneau historique. Les temporisations et refus par défaut restent ceux du moteur.

La conversation garde au plus 1000 lignes logiques, repliées selon la largeur en cellules. La saisie longue montre sa fin. Sous 48 colonnes ou 12 lignes, un message demande d’agrandir ; les commandes clavier fonctionnent encore. Les panneaux historiques gardent leur propre minimum 64 × 14. Les accents reçus à cheval entre deux lectures terminal sont conservés. Les séquences de contrôle provenant des messages et actions ne sont pas exécutées dans la conversation.

## Vrai transport distant, pas faux assistant

Le protocole px1 original ne comportait **aucun** canal conversationnel. Cette extension additive fournit deux routes POST, derrière la même signature Ed25519, session, fenêtre temporelle et cache de nonces. `/px1/self` annonce `chat-v1` dans sa liste `extensions`. Les anciens clients continuent de fonctionner sans modification, mais ne reçoivent aucun chat sans intégration.

* `POST /px1/chat/poll`, corps `{"after":0}` : renvoie `result.messages`, liste de `{"id":1,"text":"…"}`. Aucun long poll. Le client conserve le dernier identifiant traité puis le transmet dans `after` à la requête suivante. Ce curseur confirme la lecture et libère la file. Répéter un curseur non expiré renvoie les mêmes messages non confirmés, mais **chaque requête doit porter un nouveau nonce et une nouvelle signature**. Un curseur supérieur au dernier identifiant ou inférieur au curseur déjà confirmé est refusé.
* `POST /px1/chat/send`, corps `{"text":"Réponse de l’agent"}` : affiche un vrai message de l’agent dans le terminal au prochain tick. `result.received: true` confirme la mise en file locale, pas une lecture humaine. Les réponses ne sont pas dédupliquées en cas de nouvelle tentative après perte de la réponse HTTP.

Exemples avec le client Python existant, après son appairage normal (remplacer URL par l’adresse du tunnel) :

```powershell
python clients/proxtrace_agent.py call --address URL --key agent.key --method GET --path /px1/self
python clients/proxtrace_agent.py call --address URL --key agent.key --path /px1/chat/poll --json '{"after":0}'
python clients/proxtrace_agent.py call --address URL --key agent.key --path /px1/chat/send --json '{"text":"Bonjour, message distant réel."}'
```

Le client `call` signe chaque requête avec un nonce neuf ; `--method GET` est nécessaire pour `/px1/self`. Selon la version de PowerShell, adapter l’échappement JSON des arguments de programme natif.

L’intégrateur doit interroger régulièrement la file (par exemple toutes les 1–2 secondes), gérer les curseurs et les erreurs, puis remettre chaque message au véritable agent et publier ses réponses. Aucun branchement automatique vers Arena, Claude Code ou un autre service n’existe. Une interrogation passée n’est pas une preuve de présence : `/status` le précise. Le terminal dit « en attente » même si le client n’est pas compatible ; il ne fabrique jamais de réponse. Les messages sont refusés avant admission et pendant une pause, révocation ou fermeture.

Les files sont bornées à 128 messages dans chaque sens, à 4096 octets par message. Un corps incorrect, une file pleine ou un curseur invalide retourne `400 px1.request.bad_request` (code générique existant). Aucun contrôle terminal n’est autorisé sauf nouvelle ligne et tabulation. Le texte affiché est neutralisé en plus. Sans curseur confirmé, une file pleine refuse les nouveaux messages plutôt que perdre silencieusement ceux en attente.

## Sécurité, audit et limites

* Le transport n’exécute rien et ne change aucune permission. Toute opération demandée par l’agent doit encore passer par les routes d’outils et le noyau existants : jail, audit avant effet, budget, permissions et approbations.
* `fs.write` garde sa sémantique de remplacement complet et sa permission `ask` par défaut. **Une action `write.done` n’affirme pas qu’un nouveau fichier a été créé** : elle peut avoir remplacé un fichier. Il n’y a pas ici de classification création/écrasement basée sur un test d’existence sujet aux courses.
* Les transcriptions sont volatiles, distinctes du journal d’audit des opérations. Elles ne sont pas écrites sur disque et disparaissent à la fermeture ; `/clear` ne retire pas les messages déjà en file. Ne saisir aucun secret. Le programme ne peut pas reconnaître arbitrairement tous les secrets qu’une personne ou un agent tape. Les clés privées ne sont pas chargées dans le chat et le code d’appairage reste exclusivement dans le panneau dédié.
* L’affichage des actions vient des événements d’audit réels, à chaque tick. Ce n’est pas un flux de raisonnement, de tokens, ni un indicateur exhaustif de l’activité interne du modèle. Les doublons identiques dans le tail peuvent être regroupés ; le panneau journal et le fichier d’audit font foi.
* Pas de WebSocket, push vers l’agent, streaming de tokens, persistance de chat, garantie exactly-once ou intégration LLM livrée. En mode `serve`, aucun opérateur conversationnel n’est disponible ; les deux routes restent présentes mais ne relient pas un modèle.
* Implémentation originale : le dépôt public [Claude Code](https://github.com/anthropics/claude-code) expose README, exemples, plugins, changelog et `demo.gif`, pas le code source complet de son interface. Son [LICENSE.md](https://github.com/anthropics/claude-code/blob/main/LICENSE.md) indique « All rights reserved » et des conditions commerciales. Aucun code, logo ou média de ce dépôt n’a été intégré. L’inspiration se limite à l’ergonomie (conversation, invite distincte, commandes slash, validations visibles). L’interface reste une grille plein écran Proxtrace, avec panneaux historiques ; ce n’est pas une reproduction exacte. Les pages externes `code.claude.com` ne sont pas consultables avec les restrictions réseau de cet environnement.

## Vérifications de cette modification

Tests ajoutés : historique/brouillon/complétion, Unicode, neutralisation des contrôles, repli des lignes, commandes et `/clear` sans perte du journal, fermeture et petite taille ; boîte bornée/cursors/retry ; trajet terminal→file→requête signée→réponse distante→file locale, rejeu, altération, pause et contrôle terminal.

Dans l’environnement local, Cargo reste bloqué par l’absence de cache de dépendances ; un sous-ensemble sans dépendances tierces compile et réussit avec `rustc`. La compilation complète, les tests Linux, les tests Windows sélectionnés et le packaging ont depuis été exécutés par GitHub Actions avec la chaîne épinglée. Voir [le rapport à jour](ACCESS-VALIDATION.md), qui distingue ces résultats automatisés des essais interactifs Windows, du bureau et d’UAC non effectués.
