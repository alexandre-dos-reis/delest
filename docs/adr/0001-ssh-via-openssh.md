# SSH via le binaire OpenSSH du système (crate `openssh`, tokio)

La **Connexion** passe par le crate `openssh` (backend `native-mux`), qui pilote le `ssh` de l'utilisateur avec un ControlMaster. Toute la configuration existante (`~/.ssh/config`, agent, `known_hosts`, `ProxyJump`) est ainsi respectée sans être réimplémentée. Contrepartie acceptée : le code est async (tokio en `current_thread`) et seule l'authentification sans saisie est possible (clé sans phrase de passe ou chargée dans l'agent).

## Considered Options

- `std::process::Command` + `ssh` : sans dépendance et synchrone, mais il faudrait gérer nous-mêmes le multiplexage et l'analyse des erreurs.
- `russh` / `ssh2` : il faudrait réimplémenter `~/.ssh/config`, `ProxyJump` et l'agent, et le comportement serait différent de celui du `ssh` de l'utilisateur.

## Consequences

Les clés d'hôte inconnues sont acceptées à la première connexion (`StrictHostKeyChecking=accept-new`, valeur par défaut du crate), puis vérifiées. Une clé qui change provoque une erreur.
