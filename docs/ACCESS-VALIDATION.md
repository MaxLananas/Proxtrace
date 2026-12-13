# État de validation avant élargissement de l’accès PC

## Prérequis : compilation de la version conversationnelle

L’élargissement de l’accès n’est **pas implémenté ni activé** dans cette étape. La demande impose d’abord la compilation et les tests de la version précédente. Ce prérequis reste bloqué pour le workspace complet ; les tests partiels ci-dessous ne le remplacent pas.

### Résultats effectivement obtenus dans le conteneur Linux

* Un compilateur et Cargo ont été obtenus par les archives miroir npm `@rusttonpm/{rustc,cargo,rust-std}-linux-x64`, version `0.92.20250925`. Ce n’est **pas** une installation officielle de la chaîne épinglée 1.85.1. Les outils et sorties sont locaux, sous `target/agent-validation`, sans dépendance de production ajoutée.
* `rustc --version` : `rustc 1.92.0-nightly (caccb4d03 2025-09-24)`.
* `cargo --version` : `cargo 1.92.0-nightly (966f94733 2025-09-16)`.
* `cargo test --workspace --locked --offline` : **échec de résolution, code 101**, aucun test du workspace exécuté. Première dépendance absente : `ed25519-dalek`. Les dépôts de téléchargement Cargo ne font pas partie des hôtes autorisés dans cet environnement. Le verrou et les dépendances n’ont pas été remplacés par des versions arbitraires.
* `rustc --edition 2021 --test spec/tools/std-tests.rs -D warnings -o target/agent-validation/std-tests`, puis exécution avec `--test-threads=1` : **49 tests réussis, 0 échec**. Ce sont les vrais modules de production sans dépendances tierces, pas une simulation du serveur : files du chat, approbations, états de session, variables d’environnement autorisées, calcul des cellules, frame, layout, hints, défilement et décodage des touches. Le module jail est également compilé ; ses tests d’intégration Cargo ne sont pas inclus dans ce résultat.
* Un défaut réel du décodeur a été reproduit : un octet invalide précédant un caractère UTF-8 fragmenté faisait perdre ce caractère. Le test de régression échouait avant correction et réussit après ; le parseur ignore maintenant un octet invalide à la fois et conserve la séquence incomplète.
* Le décodeur de touches a été isolé dans `crates/screen/src/input.rs` pour exécuter ses tests réels sans dépendances Cargo. Les exports historiques `drive::Key`, `drive::parse` et `proxtrace_screen::Key` sont conservés.
* GitHub : l’API du fork ne liste aucun workflow ; `gh workflow run ci.yml --ref main` retourne **404**, sans lancer de job. L’API de permissions Actions retourne **403 Resource not accessible by integration**. Aucun push, commit, changement de permissions GitHub ou exécution CI n’a été effectué.
* Aucun test Windows, navigateur, bureau ou UAC effectué.

## Vérifications reproductibles sous Windows

Installer Rust via rustup (profil MSVC) et Visual Studio C++ Build Tools avec Windows SDK ; PowerShell 7 pour le script. Depuis la racine du dépôt :

```powershell
./spec/tools/test-windows.ps1
```

Le script respecte `rust-toolchain.toml`, compile tout le workspace et tous les tests avec les avertissements interdits, puis exécute les tests du noyau, de l’écran, du transport chat et de l’intégration conversationnelle. Il s’arrête au premier échec et n’installe ni service ni persistance. **Le script est préparé, pas exécuté sous Windows dans cet environnement.**

Sur Linux avec la chaîne officielle et l’accès au registre Cargo :

```sh
cargo build --workspace --all-targets --locked
cargo test --workspace --locked
```

Le harness sans dépendances est aussi exécutable avec `rustc --edition 2021 --test spec/tools/std-tests.rs -D warnings -o std-tests`, puis `./std-tests` (ou `std-tests.exe` sous Windows). Utiliser de préférence `target/validation` pour l’exécutable. Ce harness n’établit **pas** que le binaire Proxtrace complet compile.

## Analyse des limites et des niveaux demandés

| Domaine | Réalité actuelle / travail nécessaire |
| --- | --- |
| Fichiers du dossier partagé | Routes intégrées contrôlées par le jail, le noyau, les permissions et l’audit existants. Mode par défaut conservé. |
| Commandes et PowerShell existants | Programmes externes approuvés et politiques par outil. **Pas une sandbox OS** : les commandes ou le code du projet peuvent agir avec les droits du compte Windows au-delà du dossier. Le contrôle du `cwd` n’isole pas le processus. |
| Fichiers hors dossier avec droits séparés lecture/création/modification/suppression | Non ajouté. Nécessite des opérations dédiées à racines explicitement accordées, des vérifications de chemins par handles et une création atomique exclusive distincte du remplacement. Ne pas élargir simplement le jail de toutes les routes existantes. |
| Exécution étendue contrôlée | Non ajoutée. Nécessite une autorité de session distincte des permissions enregistrées, une approbation montrant programme/arguments/cwd/privilège, un contrôleur de processus annulable hors du verrou du serveur, des sorties bornées et l’audit avant effet. Un interpréteur libre implique tous les effets du compte ; des cases « suppression interdite » ne peuvent pas le restreindre à elles seules. |
| Arrêt d’urgence universel | Non ajouté. La fermeture actuelle arrête le tunnel ; ne pas la présenter comme une garantie d’annulation de toutes les opérations ni des effets d’un programme externe. Les descendants Windows doivent être placés dans un Job Object de façon sûre, sans fenêtre d’exécution avant rattachement, et l’annulation doit rester accessible pendant les attentes et appels serveur. Les actions déjà réalisées ne sont pas annulées. |
| Bureau / applications | Non ajouté. Windows UI Automation est un candidat pour les applications accessibles ; observation écran et saisie visuelle exigent une couche supplémentaire, permissions séparées et tests Windows réels. Les bureaux sécurisés et fenêtres protégées restent hors périmètre. |
| Navigateur | Non ajouté. Une intégration dédiée à un profil de navigateur isolé (par exemple via un protocole d’automatisation standard) serait nécessaire ; ne pas exposer une session ou un port de débogage personnel. Cookies, authentification, CAPTCHA et sites anti-automatisation nécessitent des limites explicites. |
| Administration | Non ajoutée. Élévation visible par UAC uniquement ; un processus élevé ne doit pas devenir un serveur général distant permanent. Les composants de contrôle doivent connaître leur vrai niveau de privilège. Aucun contournement UAC prévu. |

Une permission « exécution arbitraire » n’est pas indépendante des permissions fichiers, navigateur ou lancement d’applications : un programme peut réaliser ces actions lui-même. Aucun profil ne doit être vendu comme un « accès total », et le profil dossier ne doit pas être décrit comme une sandbox Windows lorsqu’un shell ou du code de projet est autorisé.

## Pour débloquer la suite

Il faut d’abord un environnement qui résout les dépendances du `Cargo.lock` et compile la branche : soit un cache Cargo complet fourni à l’environnement, soit une CI GitHub activée et utilisable sur cette branche, soit l’exécution du script Windows ci-dessus avec transmission des résultats. Ne pas fournir de secrets ni de clés privées. Après validation et correction de la base, une tranche cohérente pourra introduire une autorité temporaire d’exécution, l’annulation, sa révocation et les tests de refus avant d’aborder UI Automation ou UAC.
