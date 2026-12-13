# Accès PC : périmètre livré et résultats de validation

## Ce qui a été réalisé

La version conversationnelle a désormais été compilée sur les runners **Linux et Windows**, avec la chaîne officielle **Rust 1.85.1** épinglée par le dépôt. Les erreurs de tests terminal découvertes par la CI ont été corrigées avant la validation finale.

La tranche d’accès étendu livrée est **host-exec-v1** : une permission d’exécution hors dossier, temporaire, désactivée par défaut, explicitement confirmée et suivie d’une approbation pour chaque programme. Elle ne modifie pas le jail des routes fichiers. Voir [le contrat, les commandes et les risques](HOST-EXECUTION.md).

Cette tranche comprend :

* `/access`, `/access request-execution`, `/access confirm-execution`, `/access revoke` ; aucune permission étendue mémorisée sur disque.
* Programme, arguments, dossier, privilège initial et délai visibles dans une approbation prioritaire et défilable.
* Exécution asynchrone, code de sortie, derniers 16 Kio de chaque flux, résultat final et indicateur de capture incomplète.
* Délai de 100 à 300 000 ms, annulation distante, Ctrl-R pour révoquer et interrompre, Ctrl-X ou `/stop` pour révoquer et fermer toute la session.
* Invalidation des anciennes approbations par génération de permission ; refus des sessions non admises, en pause ou révoquées.
* Création suspendue puis rattachement à un Job Object Windows avant reprise ; limites de ressources fixes et kill-on-close.
* Refus d’hériter d’un processus Proxtrace élevé ; aucun courtier administrateur, aucune persistance, aucun démarrage automatique ajouté.
* Budget et intention d’audit avant effet ; résultats, arguments et sorties non copiés inutilement dans le journal. Un échec d’audit final est signalé par `audit_completion: false`.

## Vérifications effectivement réalisées

Référence CI documentée : commit `d0293e5a7b2974a522b45cd041218419b76cc668`, [exécution 49174589295](https://github.com/MaxLananas/Proxtrace/actions/runs/49174589295).

| Vérification | Résultat |
| --- | --- |
| Linux, `RUSTFLAGS="-D warnings" cargo build --workspace --all-targets --locked` | Réussi |
| Linux, `cargo test --workspace --locked` | **634 réussis, 0 échec, 1 ignoré**, totaux des 33 résumés de suites, doctests inclus |
| Windows, compilation de tout le workspace et de tous les tests, avertissements interdits | Réussi |
| Windows, `spec/tools/test-windows.ps1` | **225 exécutions de tests réussies, 0 échec** ; il s’agit d’exécutions, pas de 225 tests distincts, car le harness sans dépendances recouvre des tests Cargo |
| Packaging, staging avec exécutables factices, vérification des liens et de l’archive | Réussi |
| Harness local `rustc --edition 2021 --test spec/tools/std-tests.rs -D warnings` | **50 réussis, 0 échec** sous Linux |
| Syntaxe Python du client et du rapporteur CI ; échappement des annotations CI | Réussi |
| `git diff --check` | Réussi |

Les 4 tests natifs du contrôleur exécutés sous Windows couvrent sortie et code réel, expiration du délai, annulation d’une commande en cours avec fermeture des pipes des descendants, et sortie bornée. Les tests serveur vérifient le refus par défaut, les générations de permission, l’approbation obligatoire et le trajet signé. Les tests de conversation couvrent le consentement en deux étapes, la révocation et la priorité de l’arrêt d’urgence sur une saisie.

**Limite importante du runner Windows : son jeton est élevé**, ce que la CI publie explicitement. Le test de route distante y vérifie donc le refus d’exécuter avec ce jeton, tandis que les tests de bas niveau exécutent bien de vrais programmes Windows. Le trajet signé lançant effectivement une commande est testé sous Linux non privilégié. Le même trajet avec le binaire Windows et un jeton utilisateur non élevé reste à valider manuellement ; ne pas le présenter comme un essai Windows déjà effectué.

Le test ignoré est le test existant du tunnel public réel, qui exige Internet et un véritable helper Cloudflare. Les tests utilisent des données et programmes synthétiques, pas un agent de production ni un PC personnel.

## Défauts reproduits et corrigés

1. **Entrée UTF-8 invalide puis accent fragmenté** : le décodeur perdait le caractère suivant. Test de régression reproduisant l’échec avant correction, puis réussite ; un octet invalide n’absorbe plus le caractère valide suivant.
2. **Arrêt prioritaire** : Ctrl-X, Ctrl-R et Ctrl-C ne sont plus absorbés par une séquence terminal incomplète. Un test couvre explicitement ce cas ; l’arrêt reste traité avant le brouillon ou l’approbation.
3. **Tests PTY bloqués** : ils envoyaient `q` dans la nouvelle zone de chat et ne drainaient pas la sortie pendant la frappe. Ils ouvrent désormais les panneaux explicitement, lisent les sorties en parallèle et imposent un délai. La CI Linux ne reste plus indéfiniment bloquée sur une interaction obsolète.
4. **Interprétation du chemin par cmd.exe** : des séparateurs mixtes dans le chemin de lancement produisaient des erreurs de commande plutôt que les sorties attendues. Normalisation des chemins Windows, avec refus si elle changerait la cible ; les tests Windows de sortie et délai réussissent après correction.
5. **Identité de groupe Linux** : la terminaison conserve le PID racine non réutilisable jusqu’au signal au groupe (`waitid` avec `WNOWAIT`), pour éviter de signaler un groupe dont l’identifiant aurait été recyclé. Les tests d’annulation et de délai réussissent.

## Ce qui n’a pas été testé ou livré

* **Pas testé manuellement** : un terminal Windows interactif réel, l’agent d’un service de production, le parcours signé Windows avec jeton non élevé, les chemins réseau/longs ou les comportements de tous les programmes tiers.
* **Pas livré** : racines multiples avec droits fichiers séparés lecture/création/modification/suppression hors dossier ; gestion d’applications persistantes avec liste d’autorisation ; UI Automation, souris/clavier ou observation du bureau ; intégration navigateur/DOM ; courtier d’élévation UAC contrôlé.
* **Pas prétendu** : annulation de tous les effets d’un programme, interdiction technique des effets réseau/fichiers depuis un shell autorisé, restauration universelle, compatibilité avec tous les sites ou toutes les applications.

La fermeture d’un processus ou de son job ne répare pas une suppression ou un envoi réseau déjà réalisé. Les effets délégués à un processus préexistant, un service, une tâche planifiée, un navigateur ou une élévation UAC normale peuvent échapper à l’arbre contrôlé. Les opérations qui restent bloquées dans un appel système peuvent aussi nécessiter une fermeture forcée. Voir le guide d’exécution pour ces limites.

## Compiler et tester sous Windows

Pré requis : Rust via rustup avec MSVC, outils C++ Visual Studio, Windows SDK ; PowerShell 7 pour le script. Depuis la racine :

```powershell
./spec/tools/test-windows.ps1
cargo build --workspace --release --locked
.\target\release\proxtrace.exe --workspace "C:\projets\exemple"
```

La CI documentée compile le profil développement et tous les targets/tests ; la commande release ci-dessus est l’instruction de distribution, pas une affirmation que le profil release a été exécuté par cette CI. La suite complète contient des fixtures shell Unix : elle est exécutée sur Linux, tandis que le script Windows compile tous les tests puis exécute la sélection compatible Windows. Il s’arrête au premier échec.

Vérification manuelle complémentaire, **sur un compte non élevé**, avec un dossier de test et sans secrets :

1. Appairer le client Python de référence selon la procédure habituelle. `/access confirm-execution` seul doit refuser.
2. Demander puis confirmer l’accès. Vérifier la bannière de permission temporaire et la commande exacte lors de l’approbation.
3. Refuser une commande bénigne : aucun lancement ; puis accepter l’exemple `echo Bonjour` du guide et vérifier code/sortie via `/px1/host/status`.
4. Lancer une attente de 30 secondes avec un délai de 500 ms : attendre `timed_out: true`. Répéter avec un délai plus long, puis Ctrl-R : attendre `cancelled: true` et le refus du lancement suivant sans nouveau consentement.
5. Pendant une approbation puis pendant une opération, tester Ctrl-X : fermeture, tunnel arrêté, session révoquée. Les anciens messages signés et les anciennes approbations ne doivent donner accès à aucune nouvelle opération.
6. Vérifier qu’une route fichier existante visant hors du dossier reste refusée, même avec l’exécution étendue autorisée. Ce sont deux autorités distinctes.

Pour l’agent : intégrer les requêtes signées `host-exec-v1`, gérer attente/refus d’approbation, polling d’état, identifiant de job et annulation. Une connexion Arena ou Claude Code seule n’ajoute pas cette intégration.

## Historique du blocage local

Le conteneur ne possédait initialement ni Cargo ni rustc. Des outils miroir npm ont permis les tests locaux sans dépendances, avec `rustc 1.92.0-nightly (caccb4d03 2025-09-24)`. Cargo local reste incapable de résoudre les dépendances absentes en mode hors ligne (`ed25519-dalek`, code 101). Il n’a pas été affirmé que le workspace y avait compilé. Avec l’autorisation de publication, seule la branche `arena/b552d913-proxtrace` a été publiée ; les Actions du fork ont alors été enregistrées et ont permis les validations officielles ci-dessus. Aucun secret ou clé privée n’a été demandé.
