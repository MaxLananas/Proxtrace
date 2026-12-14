# Composant Windows multi-agents

Le composant autonome conserve le scheduler Python existant au lieu de le réécrire. Il est construit sous Windows avec PyInstaller en mode répertoire : l’interpréteur Python, SQLite et les bibliothèques nécessaires l’accompagnent. L’utilisateur n’installe ni Python ni pip. Le navigateur Windows sert uniquement d’interface locale ; aucun service web d’administration n’est publié par Cloudflare.

Le dossier `multi-agent` doit rester à côté de `proxtrace.exe`, sans déplacer son sous-dossier `_internal`. L’actualisation historique du seul EXE ne met pas à jour ce composant : utiliser l’archive complète pour cette fonctionnalité. Aucun téléchargement de code ni réparation automatique non consentie au démarrage.

Composants tiers : Python (licence PSF et notices tierces dans PYTHON-LICENSE.txt), SQLite (domaine public, bibliothèque fournie avec Python), cryptography (Apache-2.0 ou BSD-3-Clause et notices des composants OpenSSL/Rust), blake3 (licences incluses dans ses métadonnées), PyInstaller (GPL avec exception de distribution du bootloader, voir ses métadonnées). Les fichiers de licence des packages sont copiés sous `_internal` avec leurs métadonnées `.dist-info`. Les dépendances de build sont installées depuis PyPI, les versions directes sont fixées ; cela ne constitue pas une construction entièrement reproductible de toutes les dépendances transitives ni une signature du binaire Windows.

Le composant n’est pas signé Authenticode par ce workflow. Ne désactivez ni Defender ni SmartScreen ; en cas de blocage, vérifiez la provenance et l’empreinte de l’archive, ou attendez une distribution signée. Aucun contournement UAC n’est nécessaire.
