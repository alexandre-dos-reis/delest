# delest

Outil qui génère des fichiers Quadlet à partir d'une description et les déploie sur des machines exécutant Podman et systemd, sans agent côté machine.

## Language

**Hôte**:
Une machine cible déclarée dans la **Description**, gérée indépendamment des autres.
_Avoid_: serveur, machine, cible

**Adresse**:
La destination SSH (`[utilisateur@]nom[:port]`) par laquelle delest atteint un **Hôte**, où `nom` est un nom de machine, un alias SSH ou une adresse IPv4.
_Avoid_: host, URL

**Utilisateur delest**:
Le compte Unix non privilégié d'un **Hôte**, créé par delest, sous lequel tournent tous les **Conteneurs** de tous les **Projets**.
_Avoid_: utilisateur SSH (c'est root), mode rootless

**Connexion**:
La session SSH ouverte vers un **Hôte** à son **Adresse**, par laquelle passent toutes les commandes distantes.
_Avoid_: session, lien

**Description**:
Le fichier YAML, écrit par le consommateur, qui déclare un **Projet** dans un seul environnement (production, staging…) : ses **Hôtes**, **Services**, **Réseaux** et **Volumes**.
_Avoid_: config, configuration, manifeste, compose

**Projet**:
L'ensemble déployé à partir d'une **Description**, identifié par un nom qui préfixe tout ce que delest crée sur un **Hôte**.

**Service**:
Une charge de travail déclarée dans la **Description**, exécutée sous forme d'un ou plusieurs **Conteneurs**.
_Avoid_: conteneur, application. Le service systemd est toujours appelé « service systemd ».

**Conteneur**:
Une instance en cours d'exécution d'un **Service** sur un **Hôte**.

**Réseau**:
Un réseau Podman qui relie les **Services** d'un **Projet**. Chaque Projet a un Réseau par défaut.

**Volume**:
Un stockage nommé et persistant, déclaré dans la **Description** et monté dans des **Services**. Ses données survivent à son retrait de la Description.

**Unité**:
Un fichier Quadlet généré par delest à partir de la **Description** et déposé sur un **Hôte**. C'est un terme interne : le consommateur n'a pas à le connaître.
_Avoid_: fichier Quadlet (côté consommateur)

**Reverse proxy**:
Le composant unique d'un **Hôte**, installé par delest, qui reçoit le trafic HTTP et HTTPS (ports 80 et 443) et le transmet aux **Services** de tous les **Projets** selon leur domaine.
_Avoid_: proxy, Caddy, ingress
