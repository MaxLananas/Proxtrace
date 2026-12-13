# Courtier administrateur — conception seulement, pas une fonctionnalité livrée

## Décision

Ne pas ajouter un bouton qui lance simplement `RunAs` et prétend ensuite garantir l’arrêt. Le serveur HTTP non élevé, ses grants et son Job Object ne deviennent pas automatiquement capables de contrôler un processus élevé. Les endpoints PC continuent de refuser un token élevé ; le choix `full` ne change pas cette règle.

L’environnement de développement ne possède pas de bureau Windows interactif. Le runner Windows CI dispose d’un token élevé mais ne permet pas de valider le dialogue UAC normal et sa révocation par une session standard. Une architecture sensible, non testée sur ce parcours, ne serait pas une tranche complète.

## Architecture requise avant implémentation

* Exécutable distinct, pas d’élévation du serveur exposé au tunnel. Aucune persistance, service ou tâche planifiée installé implicitement.
* Sélection/avertissement local puis lancement explicite par la voie Windows `runas`, avec consentement UAC visible (ou refus utilisateur). Aucun accès au bureau sécurisé, aucune confirmation automatique.
* Console élevée visible, token réellement inspecté, compte/session Windows et durée affichés. La simple appartenance du compte au groupe Administrateurs ne prouve rien.
* Canal IPC local à ACL explicite, identité du pair contrôlée, protocole versionné, session/nonce/délais et preuve de possession d’un secret éphémère transmis par un canal approprié. Pas de secret dans les arguments, l’environnement hérité, un fichier du workspace ou un port TCP ouvert. Un pipe précréé/nom choisi seul n’est pas une authentification suffisante.
* Nouveau consentement dans le composant élevé ; pas de réutilisation silencieuse du grant utilisateur. Capacités limitées au bail et informations de privilège dans chaque réponse.
* Kill switch élevé autonome et lease monotone autonome. Perte du canal, heartbeat absent, expiration ou fermeture : refus des nouveaux ordres, terminaison des enfants et sortie. Aucun espoir exclusif de `TerminateProcess` depuis le processus standard.
* Job Object créé côté élevé et attachement avant toute exécution utilisateur. Prouver le comportement sur délégation/instances préexistantes ; ne jamais promettre une annulation des effets passés.
* Audit avant effet des deux côtés, corrélation sans duplication d’arguments, données ou secrets. Les échecs de journalisation refusent les nouveaux effets.

## Tests bloquants

1. Utilisateur standard : accepter, refuser, annuler, expirer et fermer la fenêtre UAC.
2. Fausse instance IPC, autre utilisateur/session, rejeu, canal squatté, serveur remplacé et messages altérés : tous refusés.
3. Révocation standard pendant une commande élevée, perte du serveur, mort du composant élevé et redémarrage : aucune autorité restaurée silencieusement.
4. Inspection effective des tokens et des processus descendants, restrictions d’ouverture de handles, limites des Job Objects et latence du watchdog.
5. Arrêt local d’urgence disponible même si le canal, le serveur public ou son interface est bloqué.

Ce document n’est ni une API administrateur disponible, ni une assertion de réussite de ces tests. Aucune configuration Windows/protection/UAC n’est modifiée pour contourner leur absence.
