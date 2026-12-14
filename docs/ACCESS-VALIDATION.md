> Évolution produit ultérieure : [PRODUCT-LAB.md](PRODUCT-LAB.md) décrit maintenant assistant, tableau de bord, carnet de preuves, bureau enrichi et navigateur Playwright optionnel. [PRODUCT-VALIDATION.md](PRODUCT-VALIDATION.md) contient la validation actuelle. Les limites « pas de DOM navigateur » ci-dessous concernent le binaire Rust seul et la tranche historique.

# Accès PC : livraison, validation et essais encore nécessaires

## 1. Fonctionnalités implémentées

* Dossier partagé par défaut, sans autorité PC automatique.
* Baux temporaires, non sauvegardés : `supervised` (règles `ask/auto/deny` indépendantes pour exécution, observation et entrée) et `full` (actions permises automatiques, **pas d’approbation par action**).
* Sélection locale, avertissement explicite puis confirmation ; agent admis et audit disponibles obligatoires. Durée 1 seconde à 4 heures, horloge monotone, expiration, révocation, fermeture de session et arrêt d’urgence.
* Exécution arbitraire au niveau du compte, pas une liste fermée de programmes : chemins absolus, arguments, délai, Job Object Windows, résultat asynchrone, annulation, sorties bornées et code de sortie. Les fichiers accessibles hors dossier sont manipulables **par ces commandes**, pas par de nouvelles routes fichiers sans jail.
* Bureau Windows : capture GDI réelle bornée, déplacement/clic gauche et saisie Unicode/touches via `SendInput`. Appels authentifiés et règles `observe/input` distinctes. L’effet dans l’application n’est jamais déclaré vérifié simplement parce que Windows a accepté l’appel.
* Bannière permanente profil/règle d’exécution/durée/token réel, y compris dans les panneaux et approbations ; résumé des changements d’état de commande dans la conversation.
* Client Python : découverte existante, `host status/exec/cancel`, `desktop capture/move/click/text/key`, sauvegarde locale exclusive de la capture. Signatures et protection anti-rejeu conservées.
* Journal d’intention avant effet ; résultat d’audit final signalé. Pas de contenu de capture, frappe, arguments ou flux de commande copié dans l’audit.

**Le nom `full` décrit l’autorité automatique du compte, pas un contrôle universel de Windows.** Pas de courtier administrateur/UAC livré ; pas d’automatisation navigateur DOM ; pas de succès bureau interactif prétendu sur la seule base de la compilation.

## 2. Mode d’emploi exact

Voir [HOST-EXECUTION.md](HOST-EXECUTION.md) pour le contrat et l’exemple client bout en bout.

1. Lancer Proxtrace sans administrateur et admettre le client appairé.
2. Dans Proxtrace : `/access full 900`.
3. Lire le danger puis `/access confirm-profile`.
4. L’agent utilise les appels signés du client. Aucune confirmation par commande/capture/saisie en `full`.
5. Consulter `/access`, la bannière et `host status`. Les autres permissions historiques restent indépendantes.
6. **Ctrl-R** ou `/access revoke` retire le bail et demande l’annulation ; **Ctrl-X** arrête toute la session. Le bail expire aussi tout seul. Ni l’arrêt ni l’audit ne constituent un retour arrière.

Alternative : `/access supervised 900 exec=auto,observe=ask,input=deny`, puis confirmation. Les capacités omises sont refusées. Une commande autorisée peut cependant utiliser elle-même fichiers/réseau/automatisation : ce n’est pas une isolation entre capacités.

## 3. Vérifications réellement exécutées

### Référence avant élargissement

Le code existant a été retesté avant modification : [CI 49175235934](https://github.com/MaxLananas/Proxtrace/actions/runs/49175235934), référence `b2ec43d`, trois jobs réussis. Le sous-ensemble autonome local a aussi été rejoué : **50 réussis, 0 échec**.

### Profils, bureau et client

Validation finale des fonctions nouvelles : commit `bb12d1f51a5f73c869fc9600f63043209bdb7f56`, [CI 49176417163](https://github.com/MaxLananas/Proxtrace/actions/runs/49176417163), Rust 1.85.1. Les trois jobs sont réussis :

| Vérification | Résultat |
|---|---|
| Construction tous targets Linux sans avertissements | Réussite |
| Suite Linux | **643 réussis, 0 échec, 1 ignoré** |
| Construction Windows sans avertissements et tests sélectionnés | **233 exécutions de tests réussies, 0 échec** |
| Archive autonome | Réussite |
| Tests locaux du bail (`rustc --test crates/core/src/access.rs -D warnings`) | **2 réussis** |
| Client Python (`py_compile` et tests de construction des requêtes) | **4 tests réussis** |

Les sélections Windows se recoupent ; le total est un nombre d’exécutions, pas de tests uniques. Les tests Python interceptent seulement le transport pour examiner méthode/route/corps ; **ils ne simulent pas une validation bureau**.

La validation couvre notamment : refus par défaut, consentement explicite, règles indépendantes et erreurs de syntaxe, expiration à l’échéance, invalidation des tickets après révocation/réactivation, arrêt d’urgence, séparation token élevé/profil demandé, limites des requêtes bureau, sélection automatique sans passage par l’approbateur, absence de droit bureau lorsqu’on a seulement le droit d’exécuter. Les tests de processus existants vérifient effectivement les flux, codes de sortie, annulation, timeout, descendants et limites de sortie.

Deux erreurs intermédiaires ont été corrigées et la suite entièrement rejouée : bloc `unsafe` inutile sous Windows (avertissements interdits) et remplacement involontaire de l’en-tête de connexion par la bannière. La bannière occupe maintenant une ligne séparée, préservant l’adresse.

La suite Linux vérifie désormais la sortie réelle `host-ok`, le code `7` et l’audit final d’une commande signée en mode automatique, avec un approbateur configuré pour refuser (le mode automatique ne l’appelle pas). Un autre test exécute une vraie commande longue sous un bail d’une seconde et vérifie son interruption par expiration **sans appeler la boucle UI**. La bannière compacte fait aussi partie du commit final compilé. Sous Windows élevé, les portions conditionnelles nécessitant un token standard ne s’exécutent pas ; leurs succès de test ne prouvent donc pas un parcours distant non élevé.

## 4. Limites et essais Windows restant à effectuer

**L’environnement de développement est Linux. Le runner Windows CI a un token réellement élevé**, annoncé par le script. Les tests de processus natifs Windows exécutent réellement des programmes ; les endpoints PC refusent correctement ce token. Cela ne valide pas leur chemin heureux sous un utilisateur Windows standard.

La capture et la saisie natives sont compilées sur Windows, mais **pas validées manuellement sur un bureau interactif**. Aucun écran/image/résultat fictif n’est utilisé pour masquer cette absence.

Essais encore requis sur Windows standard :

1. Appairage réel par tunnel, sélection full, résultat et sortie d’une commande, plusieurs jobs successifs et refus d’un second job simultané.
2. Capture réelle (plusieurs écrans/DPI/origines négatives), transformation des coordonnées, clic dans une application de test, saisie Unicode et touches, nouvelle capture pour vérifier les effets.
3. Lecture/création/écriture/suppression d’un fichier temporaire hors dossier par une commande explicitement voulue ; ne pas tester sur de vraies données sensibles.
4. Ouverture d’un programme et d’un navigateur, limites des instances existantes et délégations ; interaction visuelle sur un site de test, sans promettre DOM/CAPTCHA/MFA.
5. Expiration pendant une commande, Ctrl-R/Ctrl-X pendant une attente ou saisie, fermeture du terminal et vérification des descendants suivis.
6. Bureau verrouillé, fenêtres élevées/UIPI, fenêtres protégées et erreurs : aucun contournement ni succès applicatif garanti.

Une seule commande contrôlée active, sortie limitée à 16 Kio par flux et seul dernier job conservé. La capture est un BMP borné à 1280 × 720. La saisie cible la fenêtre active et peut arriver dans une autre application si le focus change. Une opération bureau synchrone engagée peut finir avant l’arrêt. Les effets déjà produits et des délégations externes peuvent survivre à la révocation. Le client doit examiner résultats et images, pas supposer une réussite.

Le build Cargo complet n’a pas été possible localement hors ligne (dépendance `ed25519-dalek` absente) ; les constructions et suites complètes citées sont celles des vrais runners CI, pas des exécutions locales imaginées.

## 5. Impossible ou nécessitant une confirmation UAC

* `full` n’élève pas le token et ne transforme pas un membre du groupe Administrateurs en processus élevé.
* Les endpoints refusent les processus Proxtrace élevés ; `elevated=true` est refusé. **Aucune route administrateur livrée.**
* Modifier les ressources nécessitant administrateur, piloter une application élevée et effectuer une installation protégée demandent normalement un composant élevé distinct et une confirmation Windows/UAC visible. Ce composant reste à réaliser ; pas de contournement UAC.
* Le bureau sécurisé UAC, les protections de capture, les sessions non interactives, les restrictions OS/applications et les authentifications humaines ne sont pas des accès garantis par ce logiciel.
* Arena/Claude ne disposent pas automatiquement de ces appels : une intégration cliente signée est nécessaire. Aucun modèle n’est intégré au terminal.
