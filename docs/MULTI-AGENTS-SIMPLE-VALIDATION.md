# Validation du parcours guidé multi-agents

## Architecture réutilisée

Le scheduler `Board`, SQLite, les identités Ed25519, le protocole `/pxm1/`, les ressources, tentatives et déduplications restent ceux de la tranche précédente. L’interface locale ne réimplémente pas ces règles. Le serveur expert et les anciens clients conservent leurs points d’entrée ; le schéma SQLite reste compatible. Le panneau utilise une nouvelle base par dossier dans les données Proxtrace, sans toucher aux bases expertes existantes.

Le runtime Windows est construit avec PyInstaller en mode répertoire. C’est une dépendance de fabrication, pas d’installation utilisateur. L’alternative d’une réécriture Rust du scheduler aurait dupliqué la logique de sécurité et les migrations sans bénéfice immédiat ; on garde donc Python encapsulé pour cette tranche. Le code source reste exécutable pour les développeurs avec les dépendances existantes et `PROXTRACE_PYTHON`.

Le panneau d’administration écoute uniquement sur 127.0.0.1, un port distinct du serveur des agents. Ses appels exigent un secret aléatoire non présent dans le HTML public, un Host et une Origin exacts ; pas de CORS. Le lien initial place le secret dans le fragment, jamais dans une requête réseau ou un journal. CSP sans scripts distants, refus d’iframe, échappement des textes distants par textContent. Cloudflare n’est lancé que devant le port `/pxm1/`, jamais devant le panneau.

Une invitation contient l’URL, un ticket de demande à usage unique valable dix minutes, le SHA-256 du client servi par cette application et les instructions du client. Ni clé privée ni code d’admission. Le ticket ne donne aucun grant. Une demande signée prouve la possession de la clé ; l’utilisateur approuve cette clé dans le panneau, puis le même agent récupère sa session par un appel de statut signé. Les anciens codes begin/prove restent disponibles dans le service expert.

## Résultat final vérifié

Code **`065c6fe`**, [CI 49267662507](https://github.com/MaxLananas/Proxtrace/actions/runs/49267662507) : **quatre jobs réussis** (Linux, Windows, Chromium Windows et archive). **28 tests Python réussis** sur Linux et Windows, plus les tests Rust historiques et le nouveau routage du launcher. Le test Chromium du parcours guidé passe avec le client réellement téléchargé depuis le serveur, pas une copie réservée au dépôt. Le composant Windows relocalisé passe son auto-test, puis le `proxtrace.exe` de l’archive le lance effectivement et repasse le test. Les sept fichiers et leurs résultats sont réellement produits et relus.

L’[archive Windows testée](https://github.com/MaxLananas/Proxtrace/actions/runs/49267662507/artifacts/16741870238) est disponible comme artefact GitHub (environ 20 Mo ; connexion GitHub et durée de conservation applicables). Cette mise à jour documentaire ne change pas le code validé et ne publie pas de release.

## Tests exécutés

* Suite Python : 28 tests, dont six nouveaux scénarios guidés. Vrais sockets d’administration et d’agents, stockage et fichiers, pas de réponses d’API simulées. Consentement exigé, absence d’accès admin via le port tunnel, Host/Origin/secret, invitations individuelles, données privées absentes des invitations/logs, deux puis sept identités, permissions, révocation ciblée et arrêt.
* Binaire Windows autonome : construit, copié dans un autre dossier puis lancé avec `--self-test`. Ce test n’installe pas Python sur la destination ; le composant utilise ses bibliothèques embarquées. Il lance réellement les deux serveurs, produit et relit sept fichiers, récupère les résultats, révoque et arrête. Il utilise un dossier temporaire synthétique et peut tourner sur le runner élevé ; il **ne prouve pas** un démarrage sous token standard avec choix du dossier Windows.
* Interface principale Rust : choix Multi-agents testé par raccourci et sélection de ligne ; compilation sans avertissement et tests de régression du launcher. Le vrai binaire principal de l’archive lance aussi son composant embarqué via le diagnostic synthétique, sans dépendre d’un interpréteur système.
* Chromium Windows : vrai chargement de l’interface, choix de dossier saisi (pas d’automatisation du dialogue natif), consentement, invitations, téléchargement/hash du client, appairage de deux clients indépendants, tâches créées via formulaires, fichiers réellement produits et résultats visibles, révocation et arrêt. Le tunnel de ce test est une substitution locale explicitement synthétique.
* Package Windows complet : ZIP avec `proxtrace.exe` et `multi-agent/proxtrace-multi.exe` et ses dépendances, produit comme artefact CI téléchargeable. Les releases futures utilisent le même script de fabrication ; aucune release n’est publiée par ces changements.

## Corrections découvertes

Les tests du launcher attendaient deux lignes permanentes : adaptation à la troisième entrée Multi-agents. Le premier packaging a révélé que PyInstaller résout les fichiers data relativement au dossier de spec : chemins de ressources rendus absolus. Les erreurs de packaging sont remontées dans les annotations CI pour éviter d’annoncer un composant livré sur la seule compilation Rust.

## Limites et essai humain court

Aucune conversation Arena réelle ni PC personnel de l’utilisateur n’est accessible ici. Le tunnel Cloudflare réel, son téléchargement et les restrictions réseau Arena ne sont pas simulés comme des succès. Le dialogue natif de dossier, SmartScreen, les ACL réelles et le comportement sous utilisateur standard doivent être vérifiés sur un PC Windows. Le runner Windows CI peut avoir un token élevé ; le lancement utilisateur normal du service reste refusé sous admin.

Procédure manuelle : extraire l’archive complète, ouvrir Multi-agents, choisir un dossier vide, consentir, attendre la connexion. Coller deux invitations dans deux conversations distinctes, approuver leurs demandes, créer deux tâches avec sorties différentes, relancer les conversations au besoin. Vérifier les fichiers et résultats. Laisser un agent silencieux plus de trois minutes pendant une tâche, puis vérifier expiration et réattribution ; révoquer cet agent et vérifier que l’autre reste autorisé. Arrêter la mission. Rouvrir la session et constater résultats conservés mais permissions désactivées. Répéter avec cinq autres conversations si leurs plateformes permettent réellement ces appels.
