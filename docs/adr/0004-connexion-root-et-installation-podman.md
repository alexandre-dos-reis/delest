# delest se connecte en root et installe lui-même Podman 6.2.1 ou plus récent

La **Connexion** se fait toujours en root, alors que les **Conteneurs** tournent sans privilèges (ADR 0005) : delest devra gérer d'autres éléments de l'**Hôte** que les **Unités** (WireGuard, reverse proxy…), et `delest init` installe Podman, ou le met à jour, avec le gestionnaire de paquets de la distribution (apt ou dnf) jusqu'à la version 6.2.1 au minimum. Une version déjà suffisante n'est pas modifiée. Si la distribution ne fournit pas de version assez récente, `init` échoue sans chercher d'autre source.

## Considered Options

- Utilisateur SSH membre d'un groupe `delest` doté de droits polkit limités à la gestion des unités (ancien ADR 0002) : ce groupe ne suffit plus dès que delest gère autre chose que des unités.
- Vérifier seulement la version de Podman et afficher la commande d'installation : on garde un serveur non modifié, mais l'Hôte n'est pas prêt en une seule commande.
- Version exacte de Podman : aucune source ne la fournit sur toutes les distributions.

## Consequences

Une clé SSH de delest donne un accès root complet aux Hôtes. Une distribution dont les dépôts n'ont pas encore Podman 6.2.1 (Debian 13 fournit la 5.4) n'est pas utilisable.
