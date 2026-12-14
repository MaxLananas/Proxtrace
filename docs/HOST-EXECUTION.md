> Évolution produit ultérieure : [PRODUCT-LAB.md](PRODUCT-LAB.md) décrit maintenant assistant, tableau de bord, carnet de preuves, bureau enrichi et navigateur Playwright optionnel. [PRODUCT-VALIDATION.md](PRODUCT-VALIDATION.md) contient la validation actuelle. Les limites « pas de DOM navigateur » ci-dessous concernent le binaire Rust seul et la tranche historique.

# Accès PC temporaire : exécution automatique, supervision et bureau Windows

Évolution de branche, pas une nouvelle release. **Le profil `full` est désormais un choix explicite : les commandes et actions bureau autorisées s’exécutent sans confirmation par action.** Il donne l’autorité accessible au compte courant, pas un droit administrateur, ni une garantie de contrôle universel. Les routes fichiers historiques restent dans le dossier partagé ; hors dossier, les opérations fichiers passent actuellement par des commandes.

## Activation exacte depuis le terminal

1. Démarrer Proxtrace **sans administrateur**, partager le dossier voulu et appairer/admettre normalement le client. Aucune nouvelle autorité PC au démarrage.
2. Entrer `/access` pour les capacités et l’état.
3. Choisir **un** profil temporaire :
   * `/access full 900` : quinze minutes d’exécution et d’actions bureau automatiques ;
   * `/access supervised 900` : exécution, observation et saisie demandent chacune une approbation ;
   * `/access supervised 900 exec=auto,observe=ask,input=deny` : réglages indépendants `auto`, `ask`, `deny`. Les capacités omises sont refusées. Autoriser `exec`, même seul, expose indirectement tous les fichiers, sessions et réseaux accessibles au compte : ces réglages ne sont pas une sandbox.
4. Lire le danger affiché : commandes arbitraires, lecture de secrets accessibles, écrasement/suppression, sessions, réseau, autres programmes, absence de retour arrière garanti.
5. Entrer `/access confirm-profile`. Sans sélection préalable, l’activation refuse. L’agent doit être admis, le journal accessible et le processus réellement non élevé. Durée obligatoire de **1 à 14 400 secondes**, non sauvegardée.
6. La bannière conversation/panneaux/approbation indique profil, règle d’exécution, durée restante et privilège réel du processus (pas l’appartenance du compte au groupe Administrateurs). `/access` expose aussi chaque règle et le dernier résultat de commande.
7. `/access revoke` ou **Ctrl-R** révoque le bail et demande l’interruption du processus suivi. **Ctrl-X** ou `/stop` révoque toute la session et ferme le tunnel. Fermer normalement la session retire aussi le bail. Toute nouvelle activation invalide les anciens tickets.

Ancienne interface conservée : `/access request-execution` puis `/access confirm-execution` active seulement l’exécution supervisée pour **15 minutes**. Les permissions des outils historiques restent indépendantes ; Ctrl-X coupe toute la session, contrairement à la seule révocation PC.

L’expiration est fondée sur une horloge monotone. Les nouveaux appels sont refusés dès l’échéance ; le délai du processus est plafonné à la durée restante et la boucle locale révoque les demandes en attente. La révocation n’annule pas les effets passés et n’est pas une transaction. Les opérations bureau sont synchrones, courtes et unitaires : un appel OS déjà engagé peut terminer avant la prise en compte de l’arrêt. Des processus lancés via un courtier OS externe, tâches ou autres délégations peuvent échapper au Job Object ; aucune promesse d’annulation universelle.

## Contrat signé et découverte

`GET /px1/self` annonce `host-exec-v1` et `host-desktop-v1`. Même signature Ed25519, clé appairée, session, timestamps, nonces anti-rejeu et contrôle d’admission que les routes existantes. Les octets exacts méthode/chemin/corps sont signés. Une permission locale n’est jamais activable par une route distante. Les demandes `ask` restent prioritaires ; les demandes `auto` ne passent pas par une confirmation humaine par action. Le ticket de génération est revérifié avant effet, même après une approbation.

### `POST /px1/host/exec`

```json
{"program":"C:\\Windows\\System32\\cmd.exe","cwd":"C:\\Users\\Alice","args":["/D","/C","echo host-ok & exit 7"],"privilege":"user","timeout_ms":30000,"explain":"Afficher une phrase de test et retourner 7"}
```

Programme existant et dossier **absolus** sur la machine hôte ; sous Windows, programme `.exe`, utiliser un interpréteur explicite pour les scripts. Pas de liste fermée de programmes autorisés. Arguments : 64 maximum, 16 Kio cumulés, pas de caractères de contrôle. Délai 100..300000 ms, aussi plafonné au bail. Réponse avec identifiant de job, puis interrogation de `GET /px1/host/status`. **Une seule commande contrôlée active** ; une nouvelle commande peut remplacer le résultat fini précédent. Le client doit conserver ses résultats.

`GET /px1/host/status` renvoie profil, règles, secondes restantes, privilège réel, fonctions implémentées et dernier job : état, code, derniers 16 Kio de stdout et de stderr, troncature, annulation, expiration et `audit_completion`. `POST /px1/host/cancel` demande l’annulation sans révoquer le bail.

Spawn Windows suspendu, rattachement Job Object puis reprise ; limites mémoire/processus/CPU, flux bornés, environnement réduit. **Pas une sandbox** : fichiers, registre, sessions et réseau sont ceux accessibles au compte. Les applications graphiques sont lançables mais restent soumises au délai et au suivi du processus ; les programmes qui délèguent à une instance existante ont d’autres durées de vie.

### `POST /px1/host/desktop`

Windows interactif uniquement. Profil/règle `observe` pour capture, `input` pour les autres opérations.

```json
{"action":"capture"}
{"action":"move","x":300,"y":200}
{"action":"click","x":300,"y":200}
{"action":"text","text":"Bonjour é !"}
{"action":"key","key":"enter"}
```

* Capture réelle GDI du bureau virtuel, redimensionnée proportionnellement à **1280 × 720 maximum**, BMP 32 bits en base64 dans `result.capture`. Champs `width`, `height` pour l’image ; `left`, `top`, `screen_width`, `screen_height` pour les coordonnées originales. Conversion : `x = left + image_x * screen_width / width` (idem y). La capture peut révéler des secrets visibles ; elle n’est pas stockée dans l’audit.
* Pointeur/clic gauche via Windows, coordonnées absolues du bureau virtuel (valeurs négatives possibles).
* Texte Unicode via `SendInput`, 1..256 unités UTF-16 sans contrôles, **dans la fenêtre active**. Touches : `enter`, `tab`, `escape`, `backspace`, `delete`, `left`, `up`, `right`, `down`, `home`, `end`. Pas de maintien persistant d’une touche ou d’un bouton.
* Résultat OS, audit final ; `application_effect_verified: false` : accepter l’entrée ne prouve pas que l’application l’a traitée. Une indisponibilité renvoie une erreur, jamais une image de démonstration. UIPI, bureau verrouillé, capture protégée, applications/services non interactifs restent des limites.

Le navigateur peut être lancé par `host exec` et utilisé visuellement par capture/clic/saisie/Entrée, comme une application. **Pas de DOM, protocole navigateur, lecture garantie des pages ou contournement CAPTCHA/MFA.** Ni Arena ni Claude ne découvrent/utilisent automatiquement ce canal : il faut intégrer le client et analyser ses réponses/captures.

## Client de référence : exemple d’intégration bout en bout

Python 3.8+, `python -m pip install blake3`. Les exemples PowerShell suivants supposent une adresse serveur réellement joignable et un chemin utilisateur existant (adapter `Alice`). Ne pas mettre de secrets dans les arguments, l’historique shell ou les explications.

```powershell
$addr = 'https://VOTRE-ADRESSE-DE-TUNNEL'
python clients/proxtrace_agent.py keygen --key agent.key
python clients/proxtrace_agent.py pair --address $addr --key agent.key --name mon-agent
# Saisir le code affiché au terminal Proxtrace ; admettre localement.
python clients/proxtrace_agent.py hello --address $addr --key agent.key --path /px1/self
# Côté Proxtrace : /access full 900 puis /access confirm-profile.
python clients/proxtrace_agent.py host status --address $addr --key agent.key
python clients/proxtrace_agent.py host exec --address $addr --key agent.key --program 'C:\Windows\System32\cmd.exe' --cwd 'C:\Users\Alice' --args-json '["/D","/C","echo host-ok & exit 7"]' --explain 'Phrase et code de test'
python clients/proxtrace_agent.py host status --address $addr --key agent.key
# Répéter host status jusqu’à state=finished ; vérifier code=7 et stdout.
python clients/proxtrace_agent.py desktop capture --address $addr --key agent.key --output bureau.bmp
# Le fichier local est créé exclusivement : changer de nom pour la capture suivante.
# Après analyse de l’image, choisir les coordonnées originales d’un champ voulu :
python clients/proxtrace_agent.py desktop click --address $addr --key agent.key --x 300 --y 200
python clients/proxtrace_agent.py desktop text --address $addr --key agent.key --text 'Bonjour'
python clients/proxtrace_agent.py desktop key --address $addr --key agent.key --press enter
python clients/proxtrace_agent.py host cancel --address $addr --key agent.key
# Côté Proxtrace : Ctrl-R, puis vérifier que host exec/desktop sont refusés.
```

L’intégrateur doit séquencer les jobs, conserver les résultats, gérer erreurs/expiration et refaire une capture pour vérifier les effets. Ne pas cliquer aveuglément les coordonnées d’exemple. Les commandes ne sont pas approuvées individuellement en `full`. Cet exemple décrit le chemin réel, **pas une validation manuelle effectuée sur un bureau Windows pendant ce développement**.

## Administration et limites de validation

Aucun courtier UAC n’est livré. Le serveur **refuse toujours l’exécution et le bureau quand son propre token est élevé**, et refuse un grant `elevated=true`. Le profil `full` n’est pas une élévation. Installer dans un emplacement protégé, piloter une fenêtre élevée ou modifier une ressource administrateur nécessite normalement une confirmation UAC Windows visible et une architecture élevée distincte, encore à réaliser. Aucun contournement UAC, installation persistante, désactivation de protection ou démarrage automatique.

Voir [ACCESS-VALIDATION.md](ACCESS-VALIDATION.md) pour les commits réellement testés, les résultats CI et les essais interactifs manquants.
