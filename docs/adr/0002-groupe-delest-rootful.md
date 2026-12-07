# En mode rootful, l'utilisateur SSH est root ou membre du groupe `delest`

En **Mode** `rootful`, l'utilisateur de l'**Adresse** doit être root ou membre du groupe `delest`. Le groupe donne les droits nécessaires par une règle polkit (`org.freedesktop.systemd1.manage-units`) et par l'appartenance de `/etc/containers/systemd` au groupe, sans sudo. Ces droits sont mis en place une seule fois par un administrateur, à terme via `delest init` lancé en root. En Mode `rootless`, aucun groupe n'est requis.

## Considered Options

- `sudo -n` devant les commandes : il faut alors une règle sudoers, et les droits accordés dépassent ce dont delest a besoin.
- Exiger `root@` : ça impose une connexion SSH en root.
