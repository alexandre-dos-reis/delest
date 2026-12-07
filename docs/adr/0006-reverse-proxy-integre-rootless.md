# Le Reverse proxy (Caddy) est intégré à delest et tourne en rootless derrière une redirection nftables

Chaque **Hôte** a un seul **Reverse proxy**, Caddy, installé par `delest init` à partir d'une image dont delest fixe la version, qui reçoit le trafic HTTP et HTTPS de tous les **Projets**. Comme dans Uncloud, le consommateur ne le déclare pas : il publie un port de **Service** sous un domaine (`ports: ["app.example.com:8000/https"]`), et le Reverse proxy joint le **Conteneur** par son nom sur un **Réseau** partagé, sans port publié sur l'Hôte. Caddy tourne en rootless sous l'**Utilisateur delest** et écoute sur 8080 et 8443, vers lesquels root redirige 80 et 443 par une règle nftables. Aucun Conteneur n'est donc rootful.

Le domaine est obligatoire, le protocole est `https` par défaut (`/http` pour du HTTP seul), et un domaine ne vise qu'un seul port d'un seul Service. Chaque Projet dépose son propre fichier de sites, inclus par Caddy : `apply` ne touche que ce fichier et refuse un domaine déjà pris par un autre Projet. Les certificats TLS sont gardés dans un volume dédié.

## Considered Options

- Caddy déclaré par chaque consommateur comme un Service ordinaire : deux Projets ne peuvent pas occuper 80 et 443 en même temps.
- Caddy rootful ouvrant directement 80 et 443 : c'était le premier choix, abandonné parce qu'un conteneur rootful ne peut pas joindre les Réseaux rootless. Il aurait fallu publier chaque Service sur un port de bouclage choisi par delest et garder ces attributions sur l'Hôte, et le composant le plus exposé à Internet aurait tourné en root.
- Abaisser `net.ipv4.ip_unprivileged_port_start` à 80 : tous les comptes de l'Hôte pourraient ouvrir les ports 80 à 1023.

## Consequences

`init` gère une règle nftables sur l'Hôte, ce qui est acceptable puisque 80 et 443 ne changent pas. Les Services publiés sous un domaine rejoignent le Réseau partagé du Reverse proxy, où ils peuvent aussi joindre les Services publiés des autres Projets : c'est cohérent avec l'absence d'isolation entre Projets (ADR 0005).
