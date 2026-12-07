# Tous les Services tournent en rootless sous un seul Utilisateur delest

Root ne sert qu'à la **Connexion** et à préparer l'**Hôte**. Tous les **Conteneurs**, de tous les **Projets**, tournent en rootless sous un même compte non privilégié, l'**Utilisateur delest**, que delest crée. Chaque Service reçoit en plus `NoNewPrivileges=true`. On réduit ainsi au maximum ce qu'un Conteneur compromis peut faire sur l'Hôte, sans multiplier les comptes tant que la séparation entre Projets n'est pas nécessaire.

## Considered Options

- Un réglage `mode: rootful | rootless` par Hôte : il accorde root à tout un Projet, à l'inverse du principe « le plus strict possible ».
- Un utilisateur par Projet : meilleure isolation entre Projets, reportée à plus tard.
- Retirer toutes les capabilities ou passer le système de fichiers en lecture seule par défaut : beaucoup d'images courantes ne démarreraient plus (Postgres change d'utilisateur au démarrage, par exemple).

## Consequences

Les Projets d'un même Hôte ne sont pas isolés les uns des autres : ils partagent l'Utilisateur delest. Les **Unités** sont déposées dans `/etc/containers/systemd/users/<uid>/` plutôt que dans `~/.config/containers/systemd/` : un Conteneur compromis qui atteindrait l'Utilisateur delest ne pourrait pas réécrire ses propres Unités pour survivre à un redémarrage.

Un dossier de l'Hôte ne peut être monté que sous forme relative (`./data:/data`), et il désigne alors `~delest/<projet>/data`, que delest crée. Les chemins absolus et ceux qui remontent d'un niveau (`..`) sont refusés.

Un Service ne peut pas publier de port de l'Hôte inférieur à 1024. Les ports 80 et 443 sont réservés au **Reverse proxy** (ADR 0006).
