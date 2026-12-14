> Nouvelle tranche : [reprise entre les tours Arena, pauses propres et sorties contrôlées](ARENA-HARNESS.md).

# Multi-agents : démarrer sans programmer

## Installer cette version sur Windows

1. Télécharger **[l’archive Windows complète testée](https://github.com/MaxLananas/Proxtrace/actions/runs/49267662507/artifacts/16741870238)**. Pour les constructions ultérieures, dans l’artefact `proxtrace-multi-agents-windows` de la dernière exécution CI réussie du fork : [ouvrir les téléchargements de test](https://github.com/MaxLananas/Proxtrace/actions/workflows/ci.yml?query=branch%3Aarena%2Fb552d913-proxtrace).
2. Extraire tous les fichiers : ne pas lancer Proxtrace depuis l’intérieur du ZIP. Garder le dossier `multi-agent` à côté de `proxtrace.exe`. S’il y a un ZIP à l’intérieur du téléchargement GitHub, extraire aussi celui-ci.
3. Double-cliquer sur `proxtrace.exe`, sans « Exécuter en tant qu’administrateur ».
4. Sélectionner **Multi-agents**, puis Entrée (ou la touche `m`). L’interface s’ouvre dans le navigateur du PC. Garder la fenêtre Proxtrace ouverte.

Pas d’installation Python, de terminal, de configuration SQLite ou de création de clés sur votre PC. L’archive embarque le composant nécessaire. **Le fichier `proxtrace.exe` seul et les anciennes versions n’embarquent pas ce composant.** Cette construction de test n’est pas une nouvelle release publiée ni un binaire signé Authenticode. Ne désactivez pas vos protections Windows si elles la bloquent.

L’accès aux artefacts GitHub peut demander une connexion à GitHub. Les téléchargements de test expirent selon la durée de conservation de GitHub ; ne pas télécharger une vieille release en pensant qu’elle contient cette fonction.

## Choisir votre dossier

Cliquer **Choisir un dossier**, sélectionner le dossier du projet, accepter la conservation locale des missions puis **Ouvrir ma session**. Choisir un dossier dédié, sans mots de passe. Si le sélecteur Windows n’est pas disponible, coller le chemin du dossier dans le champ affiché.

Les textes de missions, messages et résultats sont conservés sur votre PC pour les retrouver. Le stockage est choisi automatiquement dans les données de Proxtrace, hors du dossier des agents. Les clés privées restent chez les agents. Les permissions actives ne survivent pas au redémarrage ; les fichiers créés restent dans le dossier.

Proxtrace réutilise le composant Cloudflare configuré/installé, ou trouvé sur le PC. S’il manque, le bouton **Installer le composant Cloudflare** demande votre accord puis utilise l’installateur existant de Proxtrace, sans contourner ses contrôles. La connexion démarre automatiquement ensuite. Attendre **Prêt à recevoir des agents**. Il faut une connexion Internet autorisant Cloudflare ; l’interface signale les échecs et propose de reconnecter.

## Connecter vos deux premiers agents

1. Cliquer **Ajouter un agent**, puis **Copier le texte**.
2. Coller cette invitation dans une première conversation Arena et demander à l’agent de suivre les étapes.
3. Lorsque sa demande apparaît dans Proxtrace (valable cinq minutes), vérifier le nom et sélectionner **Lecture et création de fichiers** ou **Lecture seulement**, puis **Autoriser cet agent**. Aucun identifiant à recopier, aucune clé à partager, aucun code à saisir.
4. Refaire **Ajouter un agent** pour une deuxième conversation : invitation différente, clé différente.

L’invitation indique à l’agent comment télécharger le client depuis votre application avec vérification de son empreinte, créer sa propre clé dans son environnement et demander l’accès. Ce n’est pas à vous d’exécuter ces commandes. Un agent compatible doit pouvoir exécuter Python, installer sa dépendance et joindre votre URL de tunnel. Si Arena ne permet pas l’une de ces opérations, cette conversation ne peut pas se connecter : Proxtrace ne peut pas lever ces restrictions.

Si l’agent n’attend plus lorsque vous l’autorisez, utiliser **Copier le briefing Arena** sur sa carte et coller le texte dans sa conversation. Le nom de l’agent est une étiquette, pas une preuve de confiance : autorisez seulement la demande provoquée par l’invitation que vous venez de transmettre. Une invitation ne permet que de demander l’accès, elle ne donne pas de permission.

Pour sept agents, répéter le même parcours cinq fois. Pas de configuration supplémentaire.

## Lancer votre première mission

Écrire votre objectif dans **Quelle est votre mission ?**, puis choisir :

### Je répartis

Remplir les cartes de tâches :

* Tâche 1 : « Prépare le texte de présentation du site », agent 1, fichier `texte.md`.
* Tâche 2 : « Propose les couleurs, la disposition et le style du site », agent 2, fichier `design.md`.
* Facultatif : ajouter une troisième tâche « Vérifie les deux propositions », choisir un agent, sélectionner les tâches 1 et 2 à attendre, fichier `verification.md`.

Cliquer **Lancer la mission**. Les fichiers de sortie doivent avoir des noms nouveaux : Proxtrace ne remplace pas silencieusement un fichier existant. Les tâches peuvent aussi déclarer des fichiers existants à lire. Les dépendances incluent automatiquement leurs fichiers de sortie dans les ressources de lecture de la tâche suivante.

### Un agent coordonne

Autoriser l’un des agents avec **Lecture, création et coordination**, le sélectionner comme coordinateur, écrire l’objectif, puis **Lancer la mission**. Il doit réellement consulter ses messages et proposer un plan. Proxtrace ne découpe pas lui-même une phrase avec une IA cachée.

Lorsque la proposition arrive, cliquer **Relire la répartition**, vérifier les tâches, agents et fichiers puis **Approuver la répartition**. Les tâches sont alors disponibles. Une proposition n’accorde aucune permission supplémentaire. Si le coordinateur disparaît, les autres tâches existantes ne sont pas annulées ; vous pouvez choisir un autre coordinateur.

### Faire avancer les agents

Si une conversation Arena est inactive, cliquer **Copier le briefing Arena** sur sa carte et lui envoyer le texte. Faites-le après l’autorisation, après la création/approbation d’une mission et quand une tâche dépendante devient disponible. Proxtrace ne peut pas réveiller une conversation Arena ni garantir son travail entre deux tours.

Le panneau montre les tâches en attente, en cours, bloquées, interrompues et les résultats réellement reçus. **Lire le récapitulatif** rassemble les réponses et reçus de fichiers. « J’ai vérifié ces résultats » enregistre votre acceptation, ce n’est pas une vérification automatique de qualité.

## Reprendre la main

* **Révoquer** sur un agent coupe seulement cette identité et libère ses réservations. Les autres peuvent continuer.
* **Arrêter cette mission** annule son travail non terminé.
* **Arrêter tous les agents** bloque cette session. Pour recommencer, fermer puis rouvrir une session et redonner les autorisations.
* Une tâche expirée/interrompue/échouée peut être **réattribuée après vérification** des fichiers déjà créés. L’ancienne réponse ne pourra pas remplacer le résultat d’une nouvelle tentative.
* Les autorisations durent 30 minutes, renouvelables par bouton. Le mode guidé tolère 3 minutes sans appel réseau et borne une tentative à 15 minutes ; les agents doivent consulter leurs messages régulièrement pendant leurs tours actifs.

Ne fermez pas seulement l’onglet en pensant arrêter le travail : utiliser **Quitter le mode multi-agents** ou l’arrêt global. L’interface et les commandes de contrôle sont locales ; Cloudflare expose uniquement le protocole des agents et le client public, pas votre panneau d’administration. Ne partagez jamais l’adresse locale privée du panneau.

## Ce que cette version ne promet pas

Lecture et création de fichiers uniquement : pas de commandes distantes multi-agents, pas de contrôle partagé du navigateur ou du bureau, pas d’UAC, pas de fusion automatique de modifications contradictoires. Les fichiers déjà créés ne sont pas annulés par un stop. Un système de fichiers bloqué peut retarder une opération et l’arrêt ; aucune borne temps réel n’est promise.

Les anciennes bases du mode expert sont conservées et ne sont pas converties ni supprimées. Le nouveau panneau possède son stockage par dossier ; il ne reprend pas automatiquement les permissions personnalisées du serveur historique. Le changement de session ne réactive aucune permission silencieusement.

Les tests automatiques utilisent des clients programmés et un navigateur réel. Un tunnel simulé localement dans les tests ne prouve pas l’accès à Cloudflare ni celui de conversations Arena. Le parcours manuel sur votre PC et avec de vraies conversations Arena reste nécessaire. Voir [la validation du parcours guidé](MULTI-AGENTS-SIMPLE-VALIDATION.md).
