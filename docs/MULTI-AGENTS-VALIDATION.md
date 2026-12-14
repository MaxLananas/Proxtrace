# Validation multi-agents

## Baseline et méthode

Référence avant cette tranche : `d026d8f`, [CI 49181825316](https://github.com/MaxLananas/Proxtrace/actions/runs/49181825316), quatre jobs réussis. Inspection du pairing mono-identité, authentification, chat par polling, Host à job unique avant choix de l’architecture. Aucun changement aux permissions du serveur historique pour « faire passer » plusieurs agents.

Première tranche exécutable : `7b0b90a`, [CI 49261441329](https://github.com/MaxLananas/Proxtrace/actions/runs/49261441329), **quatre jobs réussis** : Linux, Windows, Chromium Windows historique, archive autonome. Les tests Python multi-agents ont été ajoutés aux deux OS ; les tests Rust historiques, la vraie fixture UIA et le navigateur historiques restent exécutés. Leur succès ne signifie pas que `/pxm1/` expose ces contrôleurs. La deuxième tranche `0528c1d` a également passé les quatre jobs dans la [CI 49262196657](https://github.com/MaxLananas/Proxtrace/actions/runs/49262196657).

## Validation finale du code

**`a159d20` : [CI 49262824603](https://github.com/MaxLananas/Proxtrace/actions/runs/49262824603), quatre jobs réussis.** Les 22 tests Python (13 multi-agents et neuf historiques) sont exécutés dans les jobs Linux et Windows, en plus des tests Rust, de la fixture UIA historique, du navigateur historique et du contrôle d’archive. Le lanceur Rust compile sans avertissement. La mise à jour documentaire qui consigne ce résultat ne change pas le code testé.

## Tests locaux réellement exécutés

Commande : `.venv/bin/python -m unittest discover -s clients -p 'test_*.py' -v`.

Dernier résultat local : **22 tests réussis**, dont neuf préexistants de construction/attente du client et treize scénarios multi-agents. Les scénarios utilisent SQLite sur disque, sockets HTTP et signatures Ed25519 réelles, pas des réponses de serveur simulées. Le temps est injectable uniquement pour rendre les expirations déterministes, sans attendre des minutes. Les tests ne constituent donc pas une mesure de latence réelle.

| Scénario multi-agents | Ce qui est effectivement vérifié |
|---|---|
| Deux puis sept identités | Deux appairages distincts, extension à sept, sept clés et codes indépendants, exécution HTTP concurrente de sept tâches affectées, sept fichiers créés et relus, reçus/hash et readback enregistrés, sept résultats reçus, acceptation finale locale |
| Deux processus du client de référence | Deux interpréteurs/processus séparés, clés séparées, hello/claim/result sur deux tâches indépendantes ; pas simplement des objets agents affichés |
| Client sans stdin | Vrais processus keygen/begin/prove/resume, preuve par fichier, session multi séparée, aucune permission à l’admission, écrasement de clé refusé |
| Silence et réattribution | Expiration >30 s, pas de retry implicite, réattribution explicite à une autre identité, nouveau token de tentative, ancienne réponse refusée |
| Révocation ciblée et doublons | Ancienne identité refusée, seconde toujours utilisable ; résultat identique dédupliqué, résultat divergent refusé |
| Ressources communes | Second claim bloqué pour fichier, workspace, bureau et session browser identiques ; annulation libère. **Bureau/browser : réservations seulement, aucun effet OS exposé.** |
| Permissions et fichiers | Mauvaise identité/tentative/ressource refusée, lecture réelle avec conservation des CRLF/hash des octets, create-only, traversée refusée, contenu préexistant conservé, collision d’opération refusée, permission read seule insuffisante pour create |
| Messages et fencing | Même message_id même reçu, contenu divergent refusé, un seul message enregistré ; ancienne tentative ne peut pas écrire après réattribution |
| Dépendances et coordination | Enfant bloqué avant résultat parent, résultats transmis, cycle refusé ; coordinateur avec permission propose sans appliquer, autre agent refusé ; mailboxes séparées, curseur relisible, résultat failed conservé, acceptation refusée si échec |
| Console guidée et validation atomique | Wizard clavier deux tâches, dépendances effectives, plans malformés refusés sans mission partielle |
| Exclusion croisée | Réservation workspace contre fichier individuel, identité de ressource insensible à la casse |
| Création incertaine | Intent persistant sans reçu : aucun effet/rejeu automatique, erreur explicite à l’agent |
| Auth et reprises | Corps altéré/session incorrecte/nonce rejoué refusés ; expiration d’un grant n’arrête pas le second ; mauvaises preuves bornées ; réouverture de la même SQLite interrompt le travail, renouvelle session et efface les grants ; resume ne redonne aucune permission ; stop annule et libère |

## Problèmes corrigés pendant la tranche

* La clé du client pouvait être écrasée par keygen : création exclusive désormais.
* Aucun stdin interactif garanti dans un outil d’agent : ajout de begin/prove séparés, avec fichiers JSON UTF-8 pour les shells Windows.
* Une répétition de message avec un nouveau nonce aurait dupliqué les données : reçu applicatif persistant et transactionnel, distinct de l’anti-rejeu cryptographique.
* Un manifeste ne doit pas confondre « tous les résultats reçus » et « tous réussis » : deux indicateurs séparés ; la vérification humaine exige tous réussis.
* Les sorties ne doivent pas remplacer silencieusement les fichiers d’autres acteurs : créations exclusives, pas de merge/overwrite, intent persistant et état incertain après interruption.

## Non testé / non revendiqué

Aucun modèle IA réel, aucune conversation Arena réelle, aucun parcours complet utilisateur standard Windows + tunnel à sept conversations n’a été piloté ici. Les « agents » automatiques sont des workers programmés qui calculent et déposent des résultats ; ils testent le transport et la coordination, pas une intelligence collective.

Les tests Windows CI valident les opérations dossiers, le client et le scheduler, mais pas la politique de pare-feu, les ACL du répertoire personnel, l’accès réseau d’Arena, le comportement d’un tour d’agent terminé, ni le lanceur en bureau Windows standard. La reprise utilise une fermeture/réouverture réelle de SQLite, pas une coupure électrique pendant fsync. Pas de test de charge hostile, de course avec un programme local changeant les reparse points, ni de quota disque rempli.

Pas de commande arbitraire multi-agent, pas de worktree automatique, pas de navigateur/bureau pilotable dans ce mode, pas d’UAC et pas de fusion silencieuse. Les verrous de noms ne valent pas contrôle matériel. Le stop du scheduler n’arrête pas un ancien serveur `/px1/` lancé séparément.

La procédure reproductible deux puis sept conversations et les limites de livraison sont dans [MULTI-AGENTS.md](MULTI-AGENTS.md). Une CI ultérieure doit être citée avec son commit, sans attribuer ses résultats aux modifications postérieures.
