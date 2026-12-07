# delest

Outil qui déploie des fichiers Quadlet sur des machines exécutant Podman et systemd, sans agent côté machine.

## Language

**Hôte**:
Une machine cible déclarée dans la configuration du projet, gérée indépendamment des autres.
_Avoid_: serveur, machine, cible

**Adresse**:
La destination SSH (`[utilisateur@]nom[:port]`) par laquelle delest atteint un **Hôte**, où `nom` est un nom de machine, un alias SSH ou une adresse IPv4.
_Avoid_: host, URL

**Mode**:
La manière dont Podman tourne sur un **Hôte** : `rootful` (services système) ou `rootless` (services d'un utilisateur).

**Connexion**:
La session SSH ouverte vers un **Hôte** à son **Adresse**, par laquelle passent toutes les commandes distantes.
_Avoid_: session, lien

**Groupe delest**:
Le groupe Unix d'un **Hôte** en **Mode** `rootful` dont les membres peuvent gérer les unités Quadlet sans être root.
