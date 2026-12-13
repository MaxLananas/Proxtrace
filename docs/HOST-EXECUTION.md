# Exécution PC explicitement autorisée — host-exec-v1

Évolution de branche, non publiée comme nouvelle release. Cette tranche ajoute **l’exécution temporaire, contrôlée et toujours approuvée d’un programme au niveau du compte utilisateur**. Ce n’est ni un accès total, ni un système de permissions fichiers fines hors dossier, ni une sandbox Windows. Les routes fichiers existantes restent isolées dans le dossier partagé.

## Autoriser et révoquer depuis le terminal

L’agent doit d’abord être appairé et admis normalement. Dans la conversation :

1. `/access` décrit les capacités réellement disponibles.
2. `/access request-execution` affiche l’avertissement : une commande peut lire, écrire, supprimer, utiliser le réseau et agir au-delà du dossier.
3. `/access confirm-execution` confirme explicitement cet élargissement. Sans l’étape précédente, cette commande refuse. Une autorisation sans audit disponible est refusée.
4. Chaque appel distant demande **encore** une approbation distincte ; aucun mode automatique n’est proposé pour cette nouvelle capacité.
5. `/access revoke` ou **Ctrl-R**, même pendant une saisie ou une approbation, révoque cette permission et demande l’interruption de la commande contrôlée. Une demande `host.exec` en attente est refusée. Une ancienne approbation n’est plus valable après révocation, même si le droit est ensuite réactivé.
6. **Ctrl-X** ou `/stop` est l’arrêt d’urgence : révocation terminale de la session, refus des approbations, annulation des commandes contrôlées, fermeture de l’interface et arrêt du tunnel par le chemin normal de fermeture. Il faut une nouvelle session pour redonner cet accès.

Ces droits ne sont **jamais enregistrés** dans une politique de dossier ni restaurés au prochain démarrage. Les permissions des outils historiques restent indépendantes : révoquer `host-exec-v1` ne désactive pas automatiquement un outil PowerShell déjà autorisé. Ctrl-X révoque la session entière. L’activation est indiquée en permanence dans la conversation et dans l’en-tête des panneaux ; une opération active a un état propre.

Une approbation passe devant le chat et présente programme, tableau exact des arguments, dossier de travail, niveau du processus initial, délai et explication fournie par l’agent. Flèches ↑/↓ ou ←/→ parcourent les longues demandes ; `y` accepte, `n` refuse, `t` permet de motiver le refus. Ctrl-R et Ctrl-X restent prioritaires.

## Ce qu’un agent doit implémenter

`GET /px1/self` annonce `extensions: ["chat-v1", "host-exec-v1"]`. Toutes les requêtes ci-dessous utilisent les mêmes signatures, clé appairée, session, timestamps et nonces anti-rejeu que les autres routes. Un agent Arena/Claude Code n’obtient aucun nouveau canal automatiquement : son intégration doit effectuer ces appels signés et gérer les approbations et états.

### POST /px1/host/exec

Exemple de corps JSON sous Windows :

```json
{
  "program": "C:\\Windows\\System32\\cmd.exe",
  "args": ["/D", "/C", "echo Bonjour"],
  "cwd": "C:\\Users\\Public",
  "privilege": "user",
  "timeout_ms": 5000,
  "explain": "Afficher un message de test, sans modifier de fichier"
}
```

Programme et dossier doivent être absolus et existants. Les chemins sont résolus avant l’approbation. Sur Windows, seul un programme `.exe` explicite est accepté ; passer un script via son interpréteur explicite. Aucun shell implicite n’est ajouté. Au plus 64 arguments, 4096 octets par argument, 16 Kio au total ; les caractères de contrôle sont refusés. Explication obligatoire, au plus 512 octets. Délai obligatoire entre 100 et 300 000 ms. Seul `privilege: "user"` est supporté.

Enregistrer l’exemple dans un fichier local `request.json`, puis après appairage et autorisation locale :

```powershell
$body = Get-Content -Raw .\request.json
python clients/proxtrace_agent.py call --address URL --key agent.key --path /px1/host/exec --json $body
python clients/proxtrace_agent.py call --address URL --key agent.key --method GET --path /px1/host/status
python clients/proxtrace_agent.py call --address URL --key agent.key --path /px1/host/cancel --json '{}'
```

Adapter l’échappement JSON aux règles de la version PowerShell utilisée. Ne pas transmettre de secrets comme arguments.

L’appel de lancement attend l’approbation humaine puis retourne rapidement `result: {"job":1,"state":"running"}`. Les entrées standard sont fermées : pas de terminal distant interactif. Une seule commande est active à la fois. Les demandes refusées ne sont pas exécutées. Une nouvelle requête est nécessaire après refus ; une requête signée réutilisée est toujours un rejeu.

### GET /px1/host/status

Retourne l’autorisation de session, la portée et le dernier job. Pendant l’exécution : `job: {"id":1,"state":"running"}`. À la fin :

```json
{"id":1,"state":"finished","code":0,"cancelled":false,"timed_out":false,
 "stdout":"Bonjour\r\n","stderr":"","truncated":false,"audit_completion":true}
```

Les résultats sont volatils, disponibles jusqu’au prochain lancement ou à la fermeture. L’intégration doit vérifier l’identifiant et récupérer le résultat avant de démarrer l’opération suivante. Pas de streaming : les derniers 16 Kio de chaque flux sont renvoyés à la fin. UTF-8 avec remplacement des octets invalides ; un programme Windows qui émet une autre page de code peut produire des caractères de remplacement. Les sorties ne sont pas copiées dans le journal de sécurité ni automatiquement dans le chat. `audit_completion: false` signale que l’enregistrement final a échoué ; l’intention avait déjà été enregistrée avant le lancement. Une fin d’opération ne peut pas être annulée rétroactivement en cas de panne du journal.

### POST /px1/host/cancel

Demande l’annulation de la commande active. La réponse peut encore indiquer `running` jusqu’à l’interruption effective ; interroger `status` pour le résultat. Cela ne révoque pas la permission de lancer une commande suivante. Une session suspendue/révoquée/terminée ne peut appeler aucune de ces routes.

Les erreurs de syntaxe retournent le code existant `px1.request.bad_request`. Absence de droit, révocation, processus déjà actif ou niveau de privilège incompatible sont des refus `px1.policy.denied`, avec un détail exploitable lorsque disponible. Le budget du noyau est chargé avant tout lancement ; l’audit d’intention doit réussir avant l’effet. Le programme, ses arguments et sa sortie ne sont pas enregistrés dans l’audit, car ils peuvent contenir des secrets ; le journal consigne l’autorisation, l’intention, l’identifiant, l’issue et les demandes de révocation.

## Processus et limites Windows

Le processus est créé **suspendu**, rattaché à un Job Object avec kill-on-close, puis repris. Si le rattachement ou la reprise échoue, le lancement échoue fermé et le processus est supprimé. Limites fixes de cette tranche : 512 Mio par processus, 1 Gio pour le job, 32 processus et 50 % CPU. L’environnement est limité à des variables nécessaires au fonctionnement, sans copie générale des variables du serveur.

Le délai couvre l’exécution après création du processus ; il ne constitue pas une garantie de délai pour un appel système Windows de création ou une E/S système bloquée. Dans ces cas, la fermeture forcée du programme peut rester nécessaire. À la fin, à l’annulation ou au délai, les descendants du job sont arrêtés. Cette API n’est donc **pas** un lanceur d’applications persistantes. Les tests Linux utilisent un groupe de processus ; cela ne garantit pas le confinement de programmes qui créent volontairement une autre session et ne remplace pas les mécanismes Windows.

Un programme peut déléguer à un processus préexistant, un service, un navigateur, une tâche planifiée ou déclencher une demande UAC normale. Ces effets peuvent sortir de l’arbre contrôlé et ne sont pas garantis annulables par Proxtrace. Une suppression, un envoi réseau ou une modification déjà effectuée ne sont pas annulés. Les mécanismes ne sont pas une barrière de sécurité contre du code arbitraire exécuté avec les droits du compte.

L’endpoint refuse les lancements si **Proxtrace lui-même est élevé** et exige de le relancer sans administration. Cela évite de transformer le serveur entier en shell administrateur. Il n’implémente pas de courtier UAC ni d’exécution administrateur contrôlée. `privilege=user` décrit le processus initial ; cela n’empêche pas un programme de demander une élévation visible par les mécanismes Windows. Refuser toute invite UAC inattendue. Aucun contournement UAC, service permanent ou démarrage automatique ajouté.

## Capacités non livrées dans cette tranche

* Permissions hors dossier distinctes lecture/création/modification/suppression avec racines multiples et opérations atomiques.
* API dédiée de lancement/fermeture d’applications persistantes autorisées.
* UI Automation, observation du bureau, souris/clavier à distance, capture protégée.
* Automatisation navigateur, profil isolé, DOM, cookies ou interaction web native.
* Courtier d’administration UAC avec consentement corrélé et annulation contrôlée.

Ne pas confondre l’absence de ces API avec une interdiction technique : une commande libre peut produire certains de ces effets elle-même. Si l’on souhaite interdire strictement ces effets, **ne pas autoriser l’exécution arbitraire**, ni les outils historiques capables d’en produire.

## Compilation et vérification

```powershell
cargo build --workspace --release --locked
./spec/tools/test-windows.ps1
.\target\release\proxtrace.exe --workspace "C:\projets\exemple"
```

Le script couvre la compilation de tous les targets, le noyau, l’écran, les routes signées, les contrôleurs de processus et les interactions conversationnelles. Les tests graphiques réels, les bureaux protégés et UAC ne sont pas couverts et ne sont pas des fonctionnalités livrées. Voir le rapport de validation pour les résultats CI réellement obtenus ; la présence de tests n’en annonce pas la réussite.
