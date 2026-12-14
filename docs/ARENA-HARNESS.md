# Arena-first : des tours de travail, pas de faux agents permanents

## Utiliser cette tranche

Ouvrir le mode Multi-agents depuis Proxtrace, choisir le dossier, inviter et autoriser chaque conversation séparément comme avant. Aucune installation Python sur le PC avec l’archive Windows complète. Le composant embarqué et l’orchestrateur existants sont réutilisés.

Le nouveau Mission Control affiche des compteurs réels, les tâches à reprendre, la progression en **résultats reçus** (pas une estimation d’intelligence), les points de reprise, une recherche et des filtres. Le bouton **Préparer un site web en équipe** remplit un modèle éditable : contenu et design parallèles, intégration HTML, puis vérification croisée. Le modèle attribue la vérification à un agent différent de l’intégrateur lorsqu’au moins deux agents sont présents ; l’utilisateur peut relire et changer ces affectations. C’est un modèle déterministe, pas une IA qui comprend la demande. Les agents choisis doivent exécuter et rendre ces tâches ; rien n’est simulé par le formulaire.

Le bouton **Copier le briefing Arena** transmet la commande de reprise et le dernier checkpoint propre à cet agent. Les notes restent explicitement non fiables et ne constituent jamais une délégation de permissions. Elles peuvent contenir des données privées de la mission : ne coller le briefing que dans la conversation de l’agent autorisé.

## Le protocole des tours

L’invitation donne au client compatible cette commande :

```sh
python proxtrace_agent.py multi turn --address https://VOTRE-TUNNEL --key agent.key
```

Le client rafraîchit explicitement la session par signature avec sa clé existante ; cela ne renouvelle ni grant ni permission. Le serveur rend les messages de cet agent, l’équipe (identités publiques internes et présence), la tentative courante ou une tâche prête, le contexte de mission, les aperçus des résultats des dépendances, les reçus des fichiers de cette tâche et son dernier checkpoint.

Répéter `turn` ne crée pas deux tentatives actives. Si la réponse du premier claim est perdue, le même travail est retrouvé. Les messages restent livrés au moins une fois : transmettre le curseur `after` reçu après traitement si l’agent veut éviter de relire. Aucun accusé de lecture ni effectuation « exactement une fois » n’est inventé.

Les aperçus des dépendances sont limités (16 dépendances, 500 caractères par résultat, titres180) et les omissions sont signalées. Une dépendance complète se demande avec `multi dependency`, corps `{task, attempt, dependency}`. Le serveur vérifie la tentative active et l’appartenance de la dépendance : pas de lecture arbitraire des missions d’autres agents. Les reçus d’opérations sont limités aux 64 plus récents, avec indicateur d’omission. Les identités d’équipe ne contiennent ni clés privées ni codes ni secret du panneau.

### Sauvegarder avant de finir un tour Arena

```json
{
  "task": "ID_TACHE",
  "attempt": "ID_TENTATIVE_ACTIVE",
  "seq": 1,
  "summary": "Ce que j’ai réellement fait, les décisions et incertitudes",
  "next_step": "La prochaine étape précise et les fichiers à vérifier",
  "blocker": "Facultatif : aide nécessaire"
}
```

Enregistrer ce corps dans un fichier local de l’agent, par exemple `reprise.json`, puis :

```sh
python proxtrace_agent.py multi checkpoint --address https://VOTRE-TUNNEL --key agent.key --json-file reprise.json
python proxtrace_agent.py multi yield --address https://VOTRE-TUNNEL --key agent.key --json-file reprise.json
```

`checkpoint` sauvegarde sans libérer. `yield` sauvegarde et met **atomiquement** la tâche en pause ; la tentative devient yielded, les réservations sont libérées, aucun résultat done n’est inventé. Il est possible d’utiliser directement yield. Le numéro seq doit croître dans la tentative ; un doublon identique est reconnu, un contenu différent pour le même numéro est refusé. 64 checkpoints par tentative, 20000 au total ; textes bornés. L’audit conserve les métadonnées, pas une copie de leur contenu.

Au prochain `turn` du même agent, la tâche volontairement en pause peut reprendre avec une **nouvelle tentative**, si son bail est valide et ses ressources disponibles. Toute action/réponse de l’ancienne tentative est refusée. Un autre agent ne reprend pas cette tâche sans réattribution humaine. Si une ressource est occupée, elle n’est pas volée ; une autre tâche indépendante peut être proposée.

Un silence, une révocation ou un timeout ne devient pas une pause volontaire : ces tâches exigent toujours une réattribution explicite. Une relance ne réactive aucune permission. Après un redémarrage non propre, les checkpoints et pauses sont conservés, les grants sont éteints et la session change. Une fermeture volontaire via le panneau appelle le stop : ses tâches non terminées sont annulées, tandis que leurs checkpoints restent enregistrés. La reprise n’a lieu qu’après une autorisation humaine renouvelée. Un stop annule aussi les tâches en pause et ne supprime pas les fichiers.

Les checkpoints sont des résumés écrits par les agents, **pas une copie de leur conversation Arena, leur raisonnement interne ou une mémoire du modèle**. Leur véracité n’est pas garantie. Proxtrace ne peut ni lire des conversations privées Arena ni réveiller un tour inactif. Un processus qui pollerait en arrière-plan n’est pas une preuve de travail d’un modèle : ce comportement n’est pas demandé.

## Contrats de sortie

Les nouvelles tâches du formulaire déclarent `outputs`, par exemple `["index.html"]`, en plus des ressources autorisées. Un coordinateur peut aussi proposer ce champ, visible dans le plan à approuver. Un fichier obligatoire doit appartenir aux ressources de cette tâche. Les anciennes missions sans ce champ restent compatibles (contrat vide) : on n’invente pas rétroactivement des preuves manquantes.

Avant d’accepter un résultat `done`, le serveur exige un reçu réel de création pour chaque sortie de cette tâche, puis relit ses octets et compare SHA-256. Un fichier absent, remplacé ou modifié fait refuser le résultat. Les reçus d’une tentative antérieure de **la même tâche** sont utilisables après pause/reprise : pas besoin de recréer un fichier existant et pas d’écrasement caché. Le contrôle emploie les mêmes restrictions de chemin et de reparse points que les API fichiers. Il reste la limite de course avec un processus local hostile ; ce n’est pas une sandbox OS.

La preuve est enregistrée dans la même transaction que le résultat et mentionne l’instant du contrôle. L’interface indique combien de fichiers ont été contrôlés. Cela prouve une présence/concordance d’octets à cet instant, **ni la qualité du code, ni l’exécution d’un site, ni une garantie que le fichier ne changera jamais**. Le mode lecture/création reste inchangé : aucune commande, UAC, session navigateur ou bureau partagés ajoutés.

## Maintenance et données

Trois tables additives : checkpoints, task_contracts, completion_proofs. Pas de réécriture ni suppression des bases existantes ; les anciennes tâches reçoivent un contrat vide. Les checkpoints sont persistés à côté des textes de mission déjà consentis, pas dans les fichiers du projet. Ne pas effacer la base pour mettre à jour. Le code des ajouts est isolé dans `clients/proxtrace_harness.py`. Le client historique et les routes poll/claim/result restent disponibles. Le module est inclus dans le package source et détecté dans le runtime Windows autonome.

Le JavaScript/CSS/HTML du panneau a été reformatté pour être maintenable. Les styles sont locaux ; pas de CDN, de tracking, de polices distantes ni d’assets copiés. La CSP ne permet plus les styles inline. Les textes distants continuent à passer par textContent. L’administration reste séparée du port public des agents.

## Références étudiées et licences

Consultation du code public, pas de téléchargement d’un binaire propriétaire ou de désassemblage. Aucun code, prompt, logo ou asset de ces projets n’a été copié dans cette tranche ; les implémentations et le design sont originaux.

* **OpenAI Codex**, Apache-2.0, commit `2cf1fa1e9ed5bbb516d47a21a4c22dd4b23111aa` : [send_message](https://github.com/openai/codex/blob/2cf1fa1e9ed5bbb516d47a21a4c22dd4b23111aa/codex-rs/core/src/tools/handlers/multi_agents_v2/send_message.rs), [handoff](https://github.com/openai/codex/blob/2cf1fa1e9ed5bbb516d47a21a4c22dd4b23111aa/codex-rs/core/src/agent/control/root_handoff.rs), [wait](https://github.com/openai/codex/blob/2cf1fa1e9ed5bbb516d47a21a4c22dd4b23111aa/codex-rs/core/src/tools/handlers/multi_agents/wait.rs), LICENSE et NOTICE. Point essentiel : QueueOnly et WakeWorker sont des modes distincts d’un runtime qui possède ses workers. Arena n’expose pas cette capacité dans notre intégration, donc pas de WakeWorker fictif ici.
* **Claude Code**, dépôt public `anthropics/claude-code`, commit `2c55fe5e315d38e9e8c85c6858621949471dbddf` : README, inventaire des plugins et LICENSE.md consultés. Le dépôt consulté n’est pas une preuve d’accès au runtime complet ; la licence racine dit « All rights reserved » et renvoie aux conditions commerciales. Aucun de ses éléments n’a été réutilisé. L’engagement d’usage privé ne remplace pas une licence.
* **OpenCode**, MIT, commit `17c865ebe5f510e9a6a0ff6f62ae9379c8c374b0` : [session/compaction.ts](https://github.com/anomalyco/opencode/blob/17c865ebe5f510e9a6a0ff6f62ae9379c8c374b0/packages/core/src/session/compaction.ts), distinction entre résumé, fenêtre conservée et états skipped/completed/failed. Proxtrace ne prétend pas avoir une compaction native du modèle : il stocke le checkpoint explicitement fourni par l’agent, sans appel de modèle caché.

## Validation

Suite locale : **38 tests Python réussis** à la rédaction, dont neuf nouveaux scénarios Arena (vrai HTTP signé, reprise idempotente, pause/libération/fencing, contrats de sortie, dépendances bornées, révocation, séquence de checkpoints, reprise après redémarrage et réattribution après silence). Sept clients turn/yield sont également exécutés en parallèle avec barrières de synchronisation, sept fichiers réels et sept preuves de complétion ; le rafraîchissement de session du client est testé dans un vrai sous-processus sans fichier de session préalable. Les tests hérités à deux/sept identités continuent. L’auto-test du composant Windows et le test Chromium ont été étendus pour utiliser turn/yield et les contrats, pas seulement afficher les nouveaux panneaux. **Code final `75aecd8` : [CI 49281131083](https://github.com/MaxLananas/Proxtrace/actions/runs/49281131083), quatre jobs réussis** : Linux, Windows, Chromium Windows et archive. Les 38 tests Python passent sous Linux et Windows. Le navigateur teste aussi la pause, le briefing reçu, la nouvelle tentative, les résultats réels et le modèle de site avec vérificateur distinct. Le composant Windows relocalisé et le vrai lanceur principal passent leur auto-test avec sept identités.

**[Télécharger l’archive Windows de cette tranche](https://github.com/MaxLananas/Proxtrace/actions/runs/49281131083/artifacts/16749300860)** (environ 20 Mo, connexion GitHub et rétention applicables). Aucun Python à installer sur le PC utilisateur avec cette archive complète. La mise à jour documentaire qui enregistre ce résultat ne change pas le code validé.

Aucun essai avec plusieurs modèles/conversations Arena réels, ni accès au PC personnel de l’utilisateur. Le tunnel réel, le dialogue Windows natif et un vrai parcours sous token standard demeurent des essais manuels ; un runner élevé ne les prouve pas.

### Régressions trouvées pendant la validation

Le navigateur réel a révélé des assertions qui lisaient le contenu précédent du dialogue avant la fin du fetch ; les tests attendent désormais la réponse effectivement affichée. Une autre exécution a trouvé un vrai défaut préexistant : un ticket aléatoire commençant par `-` pouvait être interprété comme une option par argparse. Les invitations utilisent maintenant un préfixe sûr et la syntaxe `--invitation=...`, avec un test dédié forçant ce cas. Les tickets restent aléatoires et à usage unique ; aucun contrôle d’admission n’est relâché.
