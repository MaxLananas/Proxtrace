> Suite ultérieure : [NEXT-STAGE.md](NEXT-STAGE.md) ajoute le navigateur multi-tours, les workers UIA isolés et l’export volontaire. Voir [NEXT-STAGE-VALIDATION.md](NEXT-STAGE-VALIDATION.md) pour la validation de cette suite. Les limites de la tranche antérieure ci-dessous restent historiques.

# Validation de l’évolution produit

## Références réellement exécutées

* Avant modification : référence `a96119d`, [CI 49177098341](https://github.com/MaxLananas/Proxtrace/actions/runs/49177098341) réussie, et **50 tests autonomes locaux réussis**.
* Fonctions produit : commit `07c9edb672d329fdd2ad9fc976b980305c10eddc`, [CI 49178587099](https://github.com/MaxLananas/Proxtrace/actions/runs/49178587099), quatre jobs réussis avec Rust 1.85.1.

| Contrôle | Résultat constaté |
|---|---|
| Tous targets Rust Linux, avertissements interdits | Réussite |
| Suite Rust Linux | **648 réussis, 0 échec, 1 ignoré** |
| Tous targets Rust Windows, avertissements interdits, tests sélectionnés | **238 exécutions réussies, 0 échec** |
| Vrai Chromium Playwright sur runner Windows | **2 tests réussis** : validation des plans + parcours navigateur réel comprenant navigation/remplissage/clic/assertions, HTTP404 et assertion incorrecte |
| Syntaxe PowerShell du lanceur local | Réussite, vérifiée dans le job Windows |
| Archive autonome/liens | Réussite |
| Client Python local **et CI Linux**, construction des requêtes et cycle de polling | **7 tests réussis** |
| Sous-ensemble Rust autonome local | **50 réussis** |

Les tests sélectionnés Windows peuvent se recouper ; le total décrit des exécutions, pas des cas uniques. Le navigateur est un vrai processus Chromium utilisant un serveur HTTP de fixture local, pas des réponses Playwright simulées. Le test de navigateur headless n’est pas un test de clic Win32 sur le bureau interactif. Le sandbox Chromium est demandé dans la version produit sur tous les OS.

Les tests Python interceptent seulement le transport pour examiner les requêtes et le polling : ce ne sont pas des assertions de réussite distante. Le transport et ses refus sont couverts séparément par les tests Rust signés.

## Ce que vérifient les nouveaux tests

* Classification observation/entrée : fenêtres/région vs focus/raccourcis ; bornes, raccourcis invalides, garde de focus syntaxique.
* Droit d’observer insuffisant pour focus ou clavier ; génération revérifiée après révocation.
* Endpoint de carnet authentifié, anti-rejeu et refus en pause ; carnet volatil et limité à 128 événements, compteur de pertes, acceptation OS distincte d’une vérification.
* Assistant local : aucun grant avant confirmation ; refus du token élevé ; contrôle de révocation dans le tableau de bord ; affichage du token et récapitulatif.
* Navigateur : navigation réelle, rôle/nom, remplissage et clic, assertion de texte/URL, absence des valeurs de champs dans l’observation, HTTP404 et assertion non satisfaite en échec. Un clic reste `verified:false` et `taskVerified:false` est conservé.
* Client : routes/méthodes, coordonnées négatives, raccourci gardé, région, soumission du plan comme exécution signée, attente du bon identifiant et code d’échec. La mission utilise bien les permissions existantes d’exécution, pas une route contournant les grants.

Les tests antérieurs couvrant appairage, signatures, bail, expiration pendant une vraie commande, annulation et arrêt d’urgence restent exécutés.

## Échec local explicite, non masqué

Une tentative locale d’exécution réelle du navigateur a échoué : `libnss3.so` absente dans le conteneur Linux. Elle n’a pas été comptée comme réussite. La dépendance Chromium temporaire de cet essai reste sous `target` et n’est ni livrée ni utilisée en production. Les résultats positifs du navigateur sont ceux du vrai runner Windows, avec Playwright/Chromium installés dans le job.

Le build Cargo complet n’est pas disponible localement hors ligne à cause des dépendances manquantes ; les constructions et suites complètes citées proviennent des vrais runners, pas d’une compilation locale supposée.

## Validation manuelle encore nécessaire

Aucun bureau Windows interactif disponible ici. Le runner natif a un token élevé : il prouve le refus de cette autorité pour le serveur PC, pas le parcours heureux distant sous token standard.

**Non validés interactivement** : clics/saisie Win32, activation réelle de fenêtres, changements de focus concurrents, captures physiques sur plusieurs DPI/écrans, mode navigateur visible, lancement complet sous utilisateur standard et révocation d’un navigateur lancé par le job sur cette session. La procédure détaillée, avec refus et vérifications attendus, est dans [PRODUCT-LAB.md](PRODUCT-LAB.md).

Windows UI Automation sémantique n’est pas implémenté. Aucun courtier administrateur ni dialogue UAC automatisé n’est livré ; [la conception](ADMIN-BROKER-DESIGN.md) identifie les conditions bloquantes. Rien dans ce rapport ne prétend que l’UAC ou le bureau sécurisé ont été testés ou contournés.

## État de distribution

Code sur la branche de travail, pas de nouvelle release ni de merge dans main. Le paquet optionnel navigateur doit être installé explicitement. Aucun navigateur, cache, profil ou `node_modules` ne doit être incorporé à l’archive. La CI finale valide aussi le conditionnement des seules sources navigateur optionnelles, l’absence de caches/dépendances dans l’archive et les tests du client Python. Les dernières corrections retirent les prises de verrous Host → Kernel du précontrôle/tableau de bord et empêchent de déclarer vérifiée une énumération native de fenêtres en échec. Le rapport final est une mise à jour documentaire après cette référence vérifiée.
