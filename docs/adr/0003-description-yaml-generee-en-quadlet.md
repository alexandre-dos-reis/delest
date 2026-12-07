# delest génère les fichiers Quadlet à partir d'une **Description** YAML

Le consommateur décrit ses **Services**, **Réseaux** et **Volumes** dans un seul fichier YAML, la **Description**, sans rien connaître de Quadlet, et delest en génère les fichiers Quadlet. Le vocabulaire reprend celui de Docker Compose (`image`, `ports`, `depends_on`, `healthcheck`…) parce qu'il est déjà connu, mais delest ne promet aucune compatibilité avec Compose. Le fichier est validé par un JSON Schema que delest génère à partir de ses types : on a ainsi le typage et l'aide à l'écriture dans l'éditeur, sans langage exotique.

## Considered Options

- Fichiers Quadlet écrits à la main et envoyés tels quels (conception initiale) : ils obligent le consommateur à connaître Quadlet.
- TOML : la syntaxe est lourde pour des structures imbriquées (`[[hosts]]`).
- KDL ou Nickel : la syntaxe est plus agréable ou le typage plus riche, mais ce sont des formats peu connus.
- Pkl : le meilleur typage dans l'éditeur, mais il exige un binaire externe à côté de delest.
- Compatibilité réelle avec un sous-ensemble de `compose.yaml` : les utilisateurs s'attendraient à tout le reste de Compose.

## Consequences

Le terme « service » est retenu, plutôt que « conteneur », parce qu'un Service pourra un jour compter plusieurs **Conteneurs** (`replicas`). Il n'y a pas d'échappement : une option de Podman que delest ne modélise pas est inaccessible tant qu'elle n'est pas ajoutée au format. Tous les **Hôtes** reçoivent les mêmes déclarations : une Description correspond donc à un seul environnement, et staging a sa propre Description, puisque deux Hôtes servant le même domaine se disputeraient son certificat TLS. Seuls les Services (unités `.container`), les Réseaux et les Volumes sont pris en charge : `.pod` et `.image` pourront venir plus tard, alors que `.build` et `.kube` sont exclus.

delest ne gère pas les secrets. Les valeurs sensibles passent par l'interpolation `${VAR}` dans `environment`, lue dans l'environnement de la machine qui lance delest : elles restent hors de Git, mais sont écrites en clair dans les **Unités** sur l'Hôte.
