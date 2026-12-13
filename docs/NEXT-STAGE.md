# Suite livrée : navigateur multi-tours, UIA isolée et export volontaire

Cette évolution complète [le poste de contrôle](PRODUCT-LAB.md). Elle ne transforme pas le mode `full` en administrateur et ne prétend pas valider un bureau utilisateur absent de l’environnement de développement.

## 1. Navigateur conservé entre plusieurs tours

Le même Chromium et le même contexte temporaire restent ouverts pendant un **job interactif détenu par Proxtrace**. Pas de serveur TCP supplémentaire, pas de port CDP personnel : les requêtes empruntent les appels signés existants. Le processus Node et ses descendants restent dans le groupe/Job Object contrôlé.

Après installation explicite de Node/Playwright décrite dans PRODUCT-LAB, admission de l’agent et `/access full 900` puis confirmation :

```powershell
python clients/proxtrace_agent.py browser --keep-open --visible --timeout-ms 300000 --address $addr --key agent.key --node 'C:\Program Files\nodejs\node.exe' --script 'C:\src\Proxtrace\integrations\browser\mission.mjs' --cwd 'C:\src\Proxtrace\integrations\browser'
```

Noter le `job` retourné, par exemple **7**. Adapter les chemins de la machine hôte. `--visible` est optionnel ; son comportement sur un bureau utilisateur reste à tester. Sans lui le navigateur est headless.

Créer **sur le client** un fichier UTF-8 `tour1.json` :

```json
{"id":1,"steps":[{"action":"goto","url":"https://example.com"},{"action":"observe"}]}
```

```powershell
python clients/proxtrace_agent.py host input --job 7 --input-file .\tour1.json --wait --address $addr --key agent.key
```

Après lecture de l’observation, envoyer `tour2.json` dans le même contexte :

```json
{"id":2,"steps":[{"action":"expect_text","selector":"h1","text":"Example Domain"}]}
```

```powershell
python clients/proxtrace_agent.py host input --job 7 --input-file .\tour2.json --wait --address $addr --key agent.key
```

Pour fermer proprement, un fichier `fermer.json` contenant `{"id":3,"close":true}`, envoyé de la même façon. Ctrl-R retire le bail et demande l’arrêt de tout le job ; `host cancel` annule le job seulement ; Ctrl-X ferme la session entière. EOF ferme aussi le contexte du worker.

### Bornes et garanties exactes

* Job interactif **opt-in** (`interactive:true` dans host/exec). Les anciens programmes conservent stdin fermé par défaut.
* `POST /px1/host/input` : `{"job":7,"text":"une ligne JSON"}` ; exécution autorisée, génération et identifiant du job vérifiés à nouveau avant mise en file. En supervisé, la règle `exec` s’applique aussi aux lignes ; en automatique, pas de nouvelle confirmation par ligne.
* Queue d’entrée de **2 lignes**, 8192 octets par ligne ; écriture dans un thread séparé pour ne pas bloquer le serveur sur un stdin plein. HTTP202 signifie **mis en file**, pas exécuté.
* Les IDs JSON doivent être des entiers positifs strictement croissants, <=2147483647. Un ID déjà mis en file est refusé avant nouvel envoi, même si une nouvelle signature HTTP est utilisée. Le worker vérifie aussi ses IDs et limite ses tours à 128. Ne pas réutiliser un ID pour « réessayer » une action.
* stdout/stderr disponibles pendant l’exécution via `host status` : **dernière tranche glissante de 16 Kio par flux**, pas une file durable. Le client attend la réponse corrélée avec `--wait` et détecte un job remplacé ; n’avoir qu’une requête en attente et lire sa réponse avant la suivante. Troncature, timeout ou perte de réponse ne prouvent pas l’absence d’effet.
* Réponses navigateur limitées à 12000 octets ; un dépassement produit un échec explicite, pas un faux résultat valide tronqué.
* Le délai initial du job est plafonné à **300000 ms**, et aussi au bail restant. Un nouveau tour **ne renouvelle pas** ce délai. Une session navigateur n’est donc pas un daemon permanent ; plusieurs jobs successifs créent des contextes distincts.
* Les valeurs de champs, cookies et stockage ne sont pas exportés par le protocole. Les noms/textes visibles peuvent contenir des données privées. Les requêtes privées passent dans le corps signé, pas dans les arguments du lancement multi-tours. Préférer `--input-file` dans un dossier privé plutôt que des secrets dans l’historique shell ; ne pas versionner de tels fichiers.
* Le worker lancé directement avec `node mission.mjs --session` n’a pas d’authentification réseau ni de bail Proxtrace : il lit seulement son stdin. Les garanties de révocation décrites supposent son lancement par le job Proxtrace.

## 2. Windows UI Automation dans un worker isolé

### Observation

```powershell
python clients/proxtrace_agent.py desktop windows --address $addr --key agent.key
python clients/proxtrace_agent.py desktop accessibility --window 123 --address $addr --key agent.key
python clients/proxtrace_agent.py host status --address $addr --key agent.key
```

Remplacer 123 par un HWND vivant. La seconde commande renvoie un **job asynchrone**, pas un arbre déjà observé. Le résultat JSON du worker arrive dans stdout ; vérifier état fini, code, `timed_out`, `truncated` et `ok`.

Le worker Windows PowerShell utilise les vraies API .NET UI Automation. Il renvoie au maximum **24 éléments**, profondeur 6, rôles, classes, noms bornés, identités runtime, état activé/hors-écran et patterns disponibles. Il ne lit pas ValuePattern. Les noms des champs éditables/documents, classes d’édition Win32 et descendants sensibles sont masqués, même si le provider annonce incorrectement `IsPassword=false` ou un rôle Pane. Les noms restant visibles sont privés : ils sont retournés à l’agent admis, jamais dans l’audit ni le carnet.

Le provider peut être incomplet, mensonger ou bloqué. Le script n’explore pas un arbre non borné ; le **processus séparé est tué après 5 secondes**, ou plus tôt selon bail/annulation. Aucun objet COM/provider n’est conservé dans le serveur HTTP. Erreurs avec phase/code numérique seulement, pas de message brut contenant du texte privé. Un provider arbitraire peut toutefois encoder des données dans ses noms : ce n’est pas une garantie universelle de détection des secrets.

### Action par identité

À partir d’un `runtime_id` récent d’un élément non protégé annonçant InvokePattern :

```powershell
python clients/proxtrace_agent.py desktop accessibility_invoke --window 123 --runtime-id '[42,123,7]' --address $addr --key agent.key
```

Cette action exige **input**, pas seulement observe. Elle recherche l’identité exacte dans le même arbre borné, refuse les champs protégés/désactivés et appelle uniquement InvokePattern. Un élément déplacé hors du budget ou une identité périmée produit un refus. Pas d’évaluation PowerShell fournie par l’agent : seuls le HWND et des entiers validés sont insérés dans le script fixe.

Le retour d’InvokePattern **ne prouve pas** que l’application a terminé son travail : réobserver et vérifier son état. Pas de saisie arbitraire de mot de passe, ValuePattern, sélection, scroll ou focus UIA livrés dans cette tranche ; les interactions Win32 existantes restent disponibles. `expected_window` n’est pas accepté pour UIA : l’action vise une identité explicite, pas le premier plan.

Les workers UIA partagent l’emplacement de job unique avec le navigateur : il faut fermer le navigateur avant de lancer un job UIA. Les captures/clics Win32 ne nécessitent pas ce slot de processus. Les workflows multi-jobs simultanés restent un chantier distinct.

## 3. Export local volontaire du carnet

Dans Proxtrace :

```text
/recap export C:\Users\Alice\Documents\mission-001.json
```

Choisir un chemin absolu dans un répertoire privé existant. Création **exclusive**, jamais d’écrasement d’un fichier existant ; aucune exportation automatique ni route distante d’export. Le snapshot est pris sans garder le verrou du carnet pendant l’écriture. Intention d’audit préalable sans chemin ni contenu.

L’export contient les métadonnées des 128 événements retenus et le compteur de pertes, pas les captures, frappes, titres, URL, arguments ou sorties. Il n’est ni signé comme preuve externe ni une archive complète du journal de sécurité. Unix : création mode0600 ; Windows : ACL héritées du dossier choisi. Une erreur d’écriture peut laisser un fichier partiel, annoncé comme tel ; pas de promesse d’effacement sécurisé. Révoquer n’annule pas les effets passés.

## 4. Validation réelle et pack pour ton Windows standard

La CI continue les suites Rust et le vrai Chromium Windows. Le test navigateur vérifie désormais deux tours dans le même contexte, maintien de l’état d’un champ, assertion après clic, rejet d’ID répété et fermeture. Les tests natifs exécutent aussi un vrai processus lisant stdin et publient stdout avant sa fin.

Un nouveau test crée une vraie fenêtre WinForms jetable et interroge son provider UIA dans un autre processus, puis vérifie une invocation en relisant le label de la fixture. Ce n’est pas un clic simulé ni une validation du bureau personnel. La validation finale et les limites sont consignées dans [NEXT-STAGE-VALIDATION.md](NEXT-STAGE-VALIDATION.md).

Dans un **checkout source**, sur **ton Windows, sans administrateur**, avec Rust/MSVC et PowerShell7, pour tester le parcours réellement standard et produire volontairement un rapport local :

```powershell
pwsh -NoProfile -File .\spec\tools\validate-user-session.ps1 -IncludeUia -ReportPath "$env:USERPROFILE\Documents\proxtrace-validation-001.json"
```

Aucun téléversement. Rapport créé exclusivement, sans nom d’utilisateur, titre, capture, argument ou cookie. Il conserve les codes d’échec au lieu de déclarer l’ensemble réussi. Les essais multi-écrans/DPI, focus concurrent, clavier/souris et arrêt du navigateur visible sur une session standard restent ceux de PRODUCT-LAB : le pack ne les invente pas.

## 5. Administration et limites non franchies

Le courtier UAC n’est toujours **pas livré**. L’environnement permet de lancer des tests Windows CI, pas d’accepter et d’éprouver un dialogue UAC normal sous un utilisateur standard. Lancer silencieusement un processus élevé ou le laisser survivre à la révocation serait une régression, pas un achèvement.

Les refus de token élevé restent actifs, les grants ne sont pas restaurés au redémarrage et aucune protection Windows n’est désactivée. [ADMIN-BROKER-DESIGN.md](ADMIN-BROKER-DESIGN.md) reste une conception, explicitement distincte du code disponible. Les validations interactives restantes nécessitent une vraie machine/session appropriée ; elles ne peuvent pas être remplacées par « ça compile » ou par un succès de fixture.
