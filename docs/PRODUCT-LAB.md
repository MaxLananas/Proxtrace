> Suite ultérieure : [NEXT-STAGE.md](NEXT-STAGE.md) ajoute le navigateur multi-tours, les workers UIA isolés et l’export volontaire. Voir [NEXT-STAGE-VALIDATION.md](NEXT-STAGE-VALIDATION.md) pour la validation de cette suite. Les limites de la tranche antérieure ci-dessous restent historiques.

# Proxtrace : poste de contrôle d’un agent Windows

Évolution de branche, pas encore une release publiée. Le produit reste un terminal natif léger ; Node/Playwright est une **intégration optionnelle**, pas une dépendance du binaire Rust.

## 1. Choix produit et périmètre livré

Trois changements structurants plutôt qu’une accumulation de commandes :

1. **Un poste de contrôle humain** : `/setup` guide le choix dossier/supervisé/automatique, `/dashboard` présente en direct agent, connexion, token, bail, règles, job et événements. Les approbations restent prioritaires. Ctrl-X et Ctrl-R fonctionnent aussi dans le tableau de bord.
2. **Observer avant d’agir** : fenêtres visibles avec identifiant éphémère, titre, PID, rectangle physique, DPI et premier plan ; focus avec vérification réelle ; région de capture ; interactions enrichies et garde `expected_window` contre les changements de focus.
3. **Un carnet de preuves, pas un discours de réussite** : `/recap` distingue état relu et effet non vérifié. Une commande finie avec code 0 n’est jamais une preuve générale de tâche accomplie. Le navigateur apporte des assertions de résultat explicites.

L’automatique reste automatique : le choix explicite `full` ne produit pas une confirmation à chaque action. L’authentification, l’admission, l’expiration et la révocation restent exigées.

## 2. Essai Windows : compilation et démarrage

Prérequis : Windows 10 1703+ ou Windows 11, terminal interactif, Rust **1.85.1** tel qu’épinglé dans `rust-toolchain.toml`, outils MSVC « Desktop development with C++ » et PowerShell 7 (`pwsh`) pour la suite de validation. Exécuter **sans administrateur**. Les versions plus anciennes ne sont pas garanties par le contexte DPI utilisé.

Depuis ce checkout :

```powershell
rustup show
cargo build --workspace --all-targets --locked
cargo test -p proxtrace-core -p proxtrace-screen --locked
pwsh -NoProfile -File .\spec\tools\test-windows.ps1
New-Item -ItemType Directory -Force "$env:USERPROFILE\ProxtraceWork"
powershell -NoProfile -File .\spec\tools\try-windows.ps1 -Build -Run -Workspace "$env:USERPROFILE\ProxtraceWork"
```

`try-windows.ps1` contrôle le token, refuse un terminal élevé, ne crée aucun service ni démarrage automatique et **n’active aucun droit PC**. Il demande un dossier existant. Sa syntaxe est contrôlée en CI ; le démarrage sous utilisateur Windows standard reste dans la procédure manuelle ci-dessous.

Dans Proxtrace :

```text
/setup
```

Choisir `1` (dossier), `2` (supervisé) ou `3` (automatique), puis une durée telle que `900`. L’assistant présente le danger et prépare le choix ; il **ne l’active pas**. Appairer/admettre normalement l’agent, puis `/access confirm-profile`. `/setup cancel` annule l’assistant. `/setup` invalide les anciennes sélections non confirmées.

* `/dashboard` : tableau de bord rafraîchi, Échap/Entrée pour revenir.
* `/recap` : récapitulatif en conversation.
* `/access` : droits lisibles, sans déverser les sorties de commande dans l’aide.
* **Ctrl-R** : retirer l’accès PC et demander l’interruption.
* **Ctrl-X** ou `/stop` : arrêter la session entière, y compris depuis l’assistant.

Les effets passés ne sont pas annulés. Les permissions des outils historiques restent distinctes de celles du bail PC.

## 3. Bureau Windows moins aveugle

Même signature et même route `POST /px1/host/desktop`. Les fonctionnalités nouvelles complètent [HOST-EXECUTION.md](HOST-EXECUTION.md).

| Corps JSON | Autorité | Résultat vérifié / limite |
|---|---|---|
| `{"action":"windows"}` | observe | État relu : fenêtres visibles titrées, 128 maximum ; liste potentiellement tronquée signalée |
| `{"action":"focus","window":123}` | input | Vérifie `GetForegroundWindow` après activation ; erreur si Windows refuse |
| `{"action":"region","x":0,"y":0,"width":800,"height":600}` | observe | Capture des pixels de cette région du bureau virtuel, pas d’une fenêtre occultée |
| `{"action":"right_click","x":100,"y":100}` | input | Clic droit accepté par Windows, effet applicatif non vérifié |
| `{"action":"double_click","x":100,"y":100}` | input | Double clic ; comportement propre à l’application |
| `{"action":"scroll","delta":-360}` | input | Trois crans verticaux vers le bas, 120 unités/crans |
| `{"action":"shortcut","keys":"ctrl+l","expected_window":123}` | input | Saisie refusée si le premier plan a changé avant l’appel |

Raccourcis : un à trois modificateurs distincts `ctrl`, `alt`, `shift`, puis lettre/chiffre, `enter`, `tab`, `escape`, `delete` ou `f4`. Pas de maintien de touche. Cela **ne permet pas** la séquence d’attention sécurisée Windows.

Les API bureau utilisent temporairement le contexte DPI par moniteur V2 du thread, restauré ensuite. Rectangles et coordonnées sont en **pixels physiques**, y compris les origines négatives. Une capture reste réduite à 1280 × 720 maximum ; convertir ses coordonnées à l’aide de `left/top/screen_width/screen_height`, qui décrivent la région réellement capturée. `dpi` est celui de la fenêtre, pas un inventaire exhaustif des moniteurs.

Les titres sont des données privées : réponse à l’agent admis uniquement, pas de titres dans le carnet de preuves ou l’audit. HWND et PID sont éphémères : réobserver après fermeture/remplacement d’une fenêtre. `expected_window` est un **contrôle avant l’action**, pas une transaction atomique empêchant un changement de focus concurrent. Ne pas saisir en même temps que l’agent ; ne pas supposer qu’un point choisi se trouve dans la bonne fenêtre.

Client :

```powershell
python clients/proxtrace_agent.py desktop windows --address $addr --key agent.key
python clients/proxtrace_agent.py desktop focus --window 123 --address $addr --key agent.key
python clients/proxtrace_agent.py desktop shortcut --keys ctrl+l --expected-window 123 --address $addr --key agent.key
python clients/proxtrace_agent.py desktop region --x 0 --y 0 --width 800 --height 600 --output region.bmp --address $addr --key agent.key
```

Remplacer l’identifiant et les coordonnées après observation. Les captures locales sont créées exclusivement, jamais écrasées silencieusement.

**Pas de Windows UI Automation COM livré** : noms/rôles/actions des contrôles de toutes les applications ne sont pas encore disponibles. L’observation native est celle des fenêtres. Ajouter UIA correctement nécessitera un worker COM isolé, délais, filtres de mots de passe, gestion des providers bloqués et tests réels sur différentes applications.

## 4. Navigateur : mission dédiée, contrôlée et vérifiable

### Pourquoi cette architecture

L’accessibilité Windows est intéressante pour unifier applications et navigateur, mais les providers/arbres diffèrent et peuvent bloquer. Elle ne donne pas directement statut HTTP, navigation ou assertions DOM fiables. Ici, **Playwright** utilise ses propres locators par rôle/nom, auto-attentes et assertions, dans **un nouveau contexte Chromium temporaire par mission**.

Pas d’extension, pas de port CDP personnel, pas d’attachement au Chrome/Edge de l’utilisateur, pas de lecture de ses cookies ou profil. Le navigateur est un descendant du job contrôlé Node ; annulation, délai et bail s’appliquent quand on utilise le client signé. L’intégration directe autonome ne bénéficie pas du bail Proxtrace.

Dépendances optionnelles : Node.js 22 LTS, paquet Playwright épinglé par `package-lock.json`, Chromium installé par Playwright. Aucun changement du navigateur par défaut. Le sandbox Chromium reste demandé sur tous les OS ; un environnement qui le refuse produit une erreur, pas un lancement automatiquement moins protégé.

```powershell
cd integrations\browser
npm ci --ignore-scripts --no-audit --no-fund
npx playwright install chromium
cd ..\..
# Ou : powershell -File spec/tools/try-windows.ps1 -InstallBrowser
```

Créer localement `mission.json` :

```json
{
  "visible": true,
  "steps": [
    {"action":"goto","url":"https://example.com"},
    {"action":"observe"},
    {"action":"expect_text","selector":"h1","text":"Example Domain"}
  ]
}
```

`visible:true` ouvre une fenêtre ; sans cette option, le navigateur est headless. Le mode visible **n’a pas été validé sur un bureau interactif** dans cette session.

Soumettre via le canal signé existant (chemins Node/script/cwd **de la machine hôte**, chemin plan **de la machine cliente**) :

```powershell
python clients/proxtrace_agent.py browser --address $addr --key agent.key --node 'C:\Program Files\nodejs\node.exe' --script 'C:\src\Proxtrace\integrations\browser\mission.mjs' --cwd 'C:\src\Proxtrace\integrations\browser' --plan .\mission.json --wait
```

Le bail doit permettre **exec**. En `full`, aucun dialogue par étape. En supervisé, c’est un lancement de programme, pas une nouvelle permission cachée. Le client soumet un job puis, avec `--wait`, attend le résultat en vérifiant son identifiant. Un job remplacé, non nul, annulé ou expiré n’est pas déclaré réussi. Ctrl-C du client n’est pas une révocation : utiliser Ctrl-R côté Proxtrace ou `host cancel`.

Actions de plan (1..20 étapes, JSON compact <=4096 octets dans ce transport) :

* `goto` : URL HTTP(S) sans identifiants intégrés, DOM chargé, statut HTTP ; HTTP >=400 est un échec.
* `observe` : titre, origine (sans chemin/query/fragment), état du document, jusqu’à 30 contrôles DOM visibles avec rôle/nom approximatifs et désactivation ; **aucune valeur de champ**.
* `click`, `fill` : `role` + `name` exacts, ou `selector` CSS. `fill` utilise `text`.
* `expect_text` : sélecteur/rôle+nom et texte attendu visible (contient).
* `expect_url` : URL attendue après navigation.

Un clic/remplissage réussi conserve `verified:false`. Une assertion ou une navigation terminée indique ce qui a précisément été observé ; `taskVerified:false` reste explicite. La première erreur arrête le plan, avec index, action, statut et conseil. Les erreurs brutes pouvant inclure des secrets, événements console et URL de requêtes ne sont pas journalisés. Les compteurs d’erreurs page/réseau restent disponibles.

La liste DOM est une aide, **pas un arbre complet d’accessibilité**. Les locators Playwright par rôle sont plus précis que cette approximation d’affichage. Pas de connexion inter-missions conservée, ni de reprise interactive du même navigateur entre deux jobs ; les étapes d’une mission partagent leur contexte. Pas de CAPTCHA/MFA contourné, téléchargements automatiques ou stockage de cookies exporté.

Confidentialité : le contenu visible peut être privé et est retourné à l’agent autorisé. Les pages sont des données non fiables, pas des instructions autorisant l’agent à élargir ses droits. Les valeurs ne sont pas ajoutées aux observations ; une page peut toutefois refléter un secret dans ses textes/labels. Ne pas insérer de mots de passe dans les plans : en supervisé, les arguments d’un programme sont montrés à l’approbation, et la ligne de commande est observable par le compte local. Le job conserve stdout en mémoire et le client l’affiche ; ce n’est pas l’audit. Les contextes/profils temporaires sont nettoyés à la fermeture normale ; un arrêt forcé peut laisser des fichiers temporaires. Aucune garantie d’effacement sécurisé.

## 5. La surprise : un carnet de preuves vivant

Ouvrir `/dashboard`, puis faire exécuter une commande bénigne ou une observation bureau. Les événements arrivent pendant la session, sans rouvrir un fichier d’audit. `/recap` affiche ensuite la chronologie.

Le carnet conserve **128 événements maximum en mémoire** : accès activé/révoqué/expiré, commande démarrée/finie avec code/annulation/délai/audit, opération bureau et état vérifié ou non. Il n’enregistre pas programme/arguments, frappe, titre de fenêtre, URL, capture ou stdout. Les événements anciens perdus sont comptés, sans prétendre fournir un historique complet. `/clear` n’efface pas ce carnet. La fermeture de session le supprime ; l’audit de sécurité reste indépendant.

Un client admis peut consulter `GET /px1/host/mission` ou :

```powershell
python clients/proxtrace_agent.py host mission --address $addr --key agent.key
```

`verified:true` signifie seulement l’état précis relu : processus créé/fini, premier plan vérifié, liste de fenêtres obtenue. Jamais « le formulaire est envoyé » après un simple clic. Le rapport Playwright contient séparément les assertions de sa mission ; il n’est pas transformé aveuglément en preuve native par le serveur.

## 6. Administration : volontairement non activée

Aucun courtier élevé livré. Le token réel reste visible et les endpoints PC refusent un serveur élevé. Voir [ADMIN-BROKER-DESIGN.md](ADMIN-BROKER-DESIGN.md) pour les exigences et pourquoi un simple `Start-Process -Verb RunAs` ne serait pas une livraison correcte et révocable.

## 7. Procédure de validation manuelle Windows

Faire les essais dans une VM de test sans données privées, sous utilisateur standard, jamais sur une session de travail sensible.

1. **Démarrage** : compiler, lancer le script sans admin ; vérifier dossier partagé, agent absent et `token=standard`. Lancer le script depuis un terminal élevé : il doit refuser. Aucun grant sauvegardé au redémarrage.
2. **Assistant** : `/setup`, choisir 3 puis 900. Aucun droit avant confirmation. Sans agent admis, confirmation refusée avec conseil. Après appairage/admission, recommencer et confirmer. Vérifier `full`, exec/observe/input auto et durée décroissante. `/setup cancel` et Ctrl-R doivent invalider la sélection.
3. **Tableau de bord** : `/dashboard`, envoyer une commande `echo` via client ; voir démarrage puis code et état dans la chronologie. Échap, `/recap`, `/clear`, `/recap` : carnet conservé. Aucun argument ni sortie dans ce carnet.
4. **Écrans/DPI** : deux écrans (100 % et 150/200 %), un à gauche avec origine négative. `windows` : PID/rectangle/DPI/active cohérents. Capturer le bureau puis une région de chaque écran. Convertir correctement les coordonnées de l’image réduite.
5. **Focus et garde** : ouvrir deux Bloc-notes, relever les IDs ; activer A et vérifier premier plan. Activer B localement, tenter `text` avec `expected_window=A` : erreur et aucun texte envoyé. Tester un HWND fermé : erreur. Un HWND peut être réutilisé par Windows ; réobserver.
6. **Entrées** : dans un document jetable, saisie Unicode, sélection via ctrl+a, clic droit, double clic, défilement. Vérifier par capture et lecture humaine ; le résultat OS seul ne suffit pas. Tester sans saisie concurrente de l’utilisateur.
7. **Permissions** : supervise `observe=auto,input=deny`, liste/capture admises, focus/raccourci refusés. Mode `full` : aucune confirmation par action. Révoquer pendant une attente : ancien ticket inutilisable.
8. **Navigateur** : installer les dépendances explicitement, exécuter les tests ci-dessous, puis une mission visible sur une page locale jetable. Observer/remplir/cliquer et ajouter une assertion. Assertion incorrecte ou HTTP404 : mission en échec. Vérifier qu’aucun profil personnel n’est attaché. Tester annulation, bail court et fenêtre Chromium fermée.
9. **Arrêt** : Ctrl-R pendant un job puis Ctrl-X depuis assistant/tableau de bord/approbation ; nouveaux appels refusés, processus suivis terminés. Vérifier aussi fermeture normale du terminal. Les effets précédents et délégations externes ne sont pas annulés.
10. **Limites** : fenêtre élevée, bureau verrouillé, contenu protégé, perte de focus : erreurs/refus ou observation non concluante, jamais preuve globale de succès. Ne pas tester de contournement UAC.

Tests navigateur réels sur Windows (nouveau Chromium isolé, serveur HTTP de test local, pas de site personnel) :

```powershell
cd integrations\browser
$env:PX_BROWSER_TESTS = '1'
node --test mission.test.mjs
Remove-Item Env:PX_BROWSER_TESTS
```

La CI exécute le même parcours headless sur un vrai runner Windows ; cela ne valide ni le bureau graphique ni UAC. Les résultats et références finaux sont consignés dans [PRODUCT-VALIDATION.md](PRODUCT-VALIDATION.md).

## Prochains chantiers par impact

1. Validation Windows standard interactive sur plusieurs DPI/écrans, tests de focus concurrents, mesure des délais d’arrêt.
2. Worker Windows UIA isolé et borné (lecture sémantique des applications, actions par élément plutôt que coordonnées).
3. Sessions navigateur multi-tours détenues par un composant révocable, observations incrémentales, contrôles de confidentialité et tests de nettoyage.
4. Courtier UAC séparé, protocole local authentifié, lease autonome et arrêt prouvé ; pas d’élévation du serveur public.
5. Export local volontaire du carnet, preuves/artefacts sélectionnés par l’utilisateur et rapport multi-jobs durable, sans enregistrement caché des secrets.
