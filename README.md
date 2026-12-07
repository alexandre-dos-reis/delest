# delest

**Délestez vos déploiements.**
Un outil léger et rapide, écrit en Rust, pour déployer des conteneurs Podman avec Quadlet et systemd.

> **Statut : pré-alpha.** Ce README décrit la conception cible. Toutes les commandes ne sont pas encore implémentées.

---

## Pourquoi delest ?

[Quadlet](https://docs.podman.io/en/latest/markdown/podman-systemd.unit.5.html) transforme de simples fichiers (`.container`, `.network`, `.volume`…) en services systemd gérant des conteneurs Podman. C'est simple, robuste, et ça ne demande aucun démon. Mais il manque l'outillage autour : envoyer les fichiers sur un serveur, les valider, recharger systemd, redémarrer ce qui a changé, vérifier que ça tourne, revenir en arrière si ça échoue.

**delest** s'en charge, sans rien installer sur le serveur à part Podman :

- **Léger** : un binaire Rust unique, pas d'agent ni de démon à maintenir côté serveur.
- **Rapide** : seuls les fichiers modifiés sont envoyés, seuls les services concernés sont redémarrés.
- **Sûr** : chaque changement est validé avant d'être appliqué, et annulé automatiquement s'il échoue.
- **Transparent** : delest ne fait que ce que vous feriez à la main (copier des fichiers, `systemctl`, `journalctl`). Vos fichiers Quadlet restent des fichiers Quadlet, lisibles et versionnables dans Git.

## Ce que delest ne fait pas

- Ce n'est **pas un orchestrateur** : pas de placement automatique, pas de réseau entre machines, pas de découverte de services. Chaque hôte est géré indépendamment.
- Il ne **construit pas d'images** et n'héberge pas de registre : il déploie des images déjà publiées.
- Il ne remplace pas un outil de supervision : il vérifie l'état au moment du déploiement, pas en continu.

Si vous cherchez un cluster multi-machines, regardez plutôt des outils comme Uncloud ou Nomad.

## Prérequis

**Sur le serveur :**

- Linux avec systemd et cgroup v2
- En mode rootful : utilisateur SSH root ou membre du groupe `delest` (voir `docs/adr/0002-groupe-delest-rootful.md`)
- Podman avec Quadlet (4.4 minimum, une version récente est recommandée pour `Notify=healthy` et les unités modèles)
- Un accès SSH (clé recommandée)

**Sur votre poste :** un client `ssh` et le binaire `delest`.

## Installation

```bash
# depuis les sources (une fois publié sur crates.io)
cargo install delest

# ou depuis le dépôt
git clone https://github.com/<vous>/delest
cd delest
cargo install --path .
```

## Démarrage rapide

```bash
# 1. Préparer l'hôte (pour l'instant : vérifie seulement la connexion SSH)
delest init deploy@203.0.113.10

# 2. Voir ce qui changerait, sans rien modifier
delest plan

# 3. Appliquer
delest apply

# 4. Vérifier
delest status
delest logs app -f
```

## Structure du dépôt

```
deploy/
├── delest.toml          # hôtes et options
└── quadlet/
    ├── app.container
    ├── app-db.container
    ├── app-db.volume
    └── app.network
```

Les fichiers de `quadlet/` sont des fichiers Quadlet standards. delest ne les réécrit pas : il les envoie tels quels.

### Exemple de service

```ini
# quadlet/app.container
[Unit]
Description=Mon application
After=app-db.service
Requires=app-db.service

[Container]
Image=ghcr.io/moi/app:1.4.2
Network=app.network
PublishPort=127.0.0.1:8000:8000

# delest attend que le conteneur soit sain avant de considérer le déploiement réussi
Notify=healthy
HealthCmd=curl -f http://localhost:8000/healthz
HealthInterval=5s
HealthRetries=3
HealthStartPeriod=30s

[Service]
Restart=on-failure
TimeoutStartSec=300

[Install]
WantedBy=multi-user.target
```

> Définissez toujours un contrôle de santé : sans lui, un conteneur qui démarre mais répond en erreur passerait pour un succès.

## Configuration

```toml
# delest.toml
[project]
name = "monapp"

[[hosts]]
name    = "prod-1"
address = "deploy@203.0.113.10"
mode    = "rootful"          # ou "rootless"

[[hosts]]
name    = "staging"
address = "deploy@203.0.113.20"
mode    = "rootless"
```

L'authentification SSH passe par votre configuration habituelle (`~/.ssh/config`, agent SSH). Elle doit se faire sans saisie : une clé protégée par une phrase de passe doit être chargée dans l'agent (`ssh-add`).

Une adresse s'écrit `[user@]host[:port]`. Sans utilisateur ni port, ce sont ceux de `~/.ssh/config` qui s'appliquent (port 22 par défaut). Les alias de `~/.ssh/config` fonctionnent. IPv6 n'est pas encore pris en charge.

## Commandes

| Commande | Rôle |
|---|---|
| `delest init <adresse>` | Vérifie la connexion SSH (`[user@]host[:port]`). À venir : vérifie Podman et cgroup v2, crée les dossiers, active `linger` en mode rootless |
| `delest plan` | Compare les fichiers locaux au serveur et valide le résultat, sans rien changer |
| `delest apply` | Envoie, valide, recharge systemd, redémarre les services modifiés et attend leur état sain |
| `delest status` | État des services systemd et des conteneurs |
| `delest logs <service> [-f]` | Journaux d'un service (`journalctl -u`) |
| `delest rollback <service>` | Revient à la version précédente des fichiers |

Options communes : `--host <nom>` pour cibler un hôte, `--service <nom>` pour un seul service, `--yes` pour ne pas demander de confirmation (CI).

`delest` retourne un code de sortie non nul en cas d'échec, ce qui le rend utilisable dans un pipeline.

## Comment fonctionne `apply`

1. **Comparaison** : delest calcule un hash de chaque fichier local et le compare à celui du serveur.
2. **Envoi** des seuls fichiers modifiés dans un dossier temporaire sur le serveur.
3. **Validation** avec le générateur Quadlet en mode essai (`podman-system-generator --dryrun`, restreint au dossier temporaire via `QUADLET_UNIT_DIRS`). En cas d'erreur, **rien n'est modifié** sur le système réel.
4. **Sauvegarde** de la version précédente, puis remplacement atomique des fichiers.
5. **`systemctl daemon-reload`**, puis redémarrage des services modifiés dans l'ordre de leurs dépendances (`After=`, `Requires=`).
6. **Attente** de l'état actif (avec `Notify=healthy`, jusqu'à ce que le contrôle de santé passe).
7. **En cas d'échec** : restauration des anciens fichiers, rechargement, redémarrage, et affichage de la fin des journaux du service en échec.

delest ne gère que les fichiers qu'il a lui-même déposés (repérés par un commentaire d'en-tête) : il ne supprime jamais ce que vous avez posé à la main.

## Mode rootless

Pour que les services d'un utilisateur tournent sans session ouverte, delest active `loginctl enable-linger` lors de `init`. Les commandes `systemctl --user` sont exécutées via la forme `--machine <utilisateur>@ --user`, qui fonctionne sans session de connexion.

## Intégration continue

```yaml
# .github/workflows/deploy.yml (dépôt d'infrastructure)
name: deploy
on:
  push:
    branches: [main]
    paths: ["deploy/**"]

jobs:
  deploy:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - name: Clé SSH
        run: |
          mkdir -p ~/.ssh
          echo "${{ secrets.DEPLOY_SSH_KEY }}" > ~/.ssh/id_ed25519
          chmod 600 ~/.ssh/id_ed25519
          ssh-keyscan -H ${{ secrets.DEPLOY_HOST }} >> ~/.ssh/known_hosts
      - name: Déployer
        run: delest apply --yes
        working-directory: deploy
```

Conseil : gardez le déploiement dans un **dépôt d'infrastructure séparé** de celui de l'application, et mettez à jour le tag de l'image avec un outil comme Renovate ou Dependabot.

## Sécurité

- Utilisez une **clé SSH dédiée** au déploiement, sur un compte aux droits restreints.
- delest accepte la clé d'un hôte inconnu à la première connexion (`StrictHostKeyChecking=accept-new`), puis refuse toute clé qui change. Pour vérifier l'empreinte dès le départ, ajoutez-la vous-même à `known_hosts` avant le premier `delest init`.
- delest n'exécute que des commandes `systemctl`, `journalctl` et de gestion de fichiers dans les dossiers Quadlet : aucun code de votre dépôt n'est exécuté sur le serveur par l'outil lui-même.
- Les valeurs sensibles (mots de passe, jetons) ne doivent pas figurer dans les fichiers Quadlet versionnés : utilisez les secrets Podman ou un fichier d'environnement géré à part.

## Feuille de route

- [ ] MVP : un hôte, `init`, `plan`, `apply`, `status`, `logs`
- [ ] Sauvegarde et `rollback`
- [ ] Attente de la santé (`Notify=healthy`) et journaux en cas d'échec
- [ ] Plusieurs hôtes (en parallèle ou un par un)
- [ ] Mises à jour sans coupure (unités modèles `app@.container`, deux instances, redémarrage séquentiel derrière un reverse proxy)
- [ ] Sortie lisible par machine (`--output json`)
- [ ] Mode agent optionnel sur le serveur

## Comparaison

| | delest | Uncloud | Kamal | Ansible |
|---|---|---|---|---|
| Moteur | Podman + Quadlet | Docker | Docker | au choix |
| Démon sur le serveur | non | oui | non | non |
| Multi-machines coordonnées | non (hôtes indépendants) | oui | partiel | oui, à écrire |
| Intégration systemd | native | non | non | à écrire |

## Développement

La version de Rust est fixée dans `mise.toml`. Docker (pour les tests) n'est pas géré par mise.

```bash
mise install        # installe la toolchain Rust du projet
cargo build
cargo test          # nécessite Docker : lance un sshd Debian via testcontainers
delest init <adresse>   # avec mise activé, le binaire de target/debug est dans le PATH du projet
```

Les contributions sont les bienvenues : ouvrez une issue pour discuter avant une grosse modification.

## Licence

À définir (MIT ou Apache-2.0 suggérées).
