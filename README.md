# delest

**Délestez vos déploiements.**
Un outil léger et rapide, écrit en Rust, pour déployer des conteneurs Podman avec Quadlet et systemd.

> **Statut : pré-alpha.** Ce README décrit la conception cible. `init`, `generate`, `plan` et `apply` sont implémentées ; `status`, `logs`, `rollback` et les options communes sont à venir.

---

## Pourquoi delest ?

[Quadlet](https://docs.podman.io/en/latest/markdown/podman-systemd.unit.5.html) transforme de simples fichiers en services systemd gérant des conteneurs Podman. C'est simple, robuste, et ça ne demande aucun démon. Mais il faut apprendre son format, et l'outillage autour manque : envoyer les fichiers sur un serveur, les valider, recharger systemd, redémarrer ce qui a changé, vérifier que ça tourne, revenir en arrière si ça échoue.

**delest** s'en charge. Vous décrivez vos services dans un fichier YAML au vocabulaire proche de Docker Compose, et delest génère les fichiers Quadlet puis les déploie, sans rien installer sur le serveur à part Podman, qu'il installe lui-même :

- **Léger** : un binaire Rust unique, pas d'agent ni de démon à maintenir côté serveur.
- **Rapide** : seuls les fichiers modifiés sont envoyés, seuls les services concernés sont redémarrés.
- **Sûr** : chaque changement est validé avant d'être appliqué, et annulé automatiquement s'il échoue.
- **Familier** : une seule description YAML, versionnable dans Git, avec complétion et validation dans l'éditeur grâce à un JSON Schema. Aucune connaissance de Quadlet n'est nécessaire.
- **Transparent** : sur le serveur, delest ne fait que ce que vous feriez à la main (déposer des fichiers Quadlet, `systemctl`, `journalctl`).

## Ce que delest ne fait pas

- Ce n'est **pas un orchestrateur** : pas de placement automatique, pas de réseau entre machines, pas de découverte de services. Chaque hôte est géré indépendamment.
- Il ne **construit pas d'images** et n'héberge pas de registre : il déploie des images déjà publiées.
- Il ne remplace pas un outil de supervision : il vérifie l'état au moment du déploiement, pas en continu.

Si vous cherchez un cluster multi-machines, regardez plutôt des outils comme Uncloud ou Nomad.

## Prérequis

**Sur le serveur :**

- Linux avec systemd et cgroup v2
- Un accès SSH **en root** par clé (voir `docs/adr/0004-connexion-root-et-installation-podman.md`). Root ne sert qu'à préparer l'hôte : les conteneurs, eux, tournent sans privilèges
- Une distribution utilisant apt ou dnf et fournissant **Podman 6.2.1 ou plus récent** : `delest init` l'installe ou le met à jour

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
# 1. Préparer l'hôte : installe ou met à jour Podman (6.2.1 minimum)
delest init root@203.0.113.10

# 2. Relire les fichiers Quadlet générés depuis ./delest.yaml
delest generate out/

# 3. Voir ce qui changerait sur l'hôte, sans rien modifier
delest plan

# 4. Appliquer
delest apply

# 5. Vérifier (à venir)
delest status
delest logs app -f
```

## Description

Tout se déclare dans un seul fichier, `delest.yaml`, que delest cherche dans le dossier courant :

```yaml
# deploy/delest.yaml
project: monapp

hosts:
  prod-1: { address: root@203.0.113.10 }

volumes:
  app-db: {}

services:
  app-db:
    image: docker.io/library/postgres:17
    volumes:
      - app-db:/var/lib/postgresql/data
      - ./init:/docker-entrypoint-initdb.d:ro   # ~delest/monapp/init sur l'hôte
    environment:
      POSTGRES_PASSWORD: ${DB_PASSWORD}   # lu dans l'environnement de delest
  app:
    image: ghcr.io/moi/app:1.4.2
    ports:
      - app.example.com:8000          # HTTPS via le reverse proxy, certificat automatique
      - www.example.com:8000
    depends_on: [app-db]
    restart: on-failure
    # delest attend que le service soit sain avant de considérer le déploiement réussi
    healthcheck:
      test: curl -f http://localhost:8000/healthz
      interval: 5s
      retries: 3
      start_period: 30s
```

Le vocabulaire s'inspire de Docker Compose, mais delest **n'est pas compatible avec Compose** : seuls les champs ci-dessous sont acceptés, et tout champ inconnu est une erreur.

| Champ d'un service | Rôle |
|---|---|
| `image` | Image à exécuter (déjà publiée) |
| `command` | Commande qui remplace celle de l'image |
| `environment` | Variables d'environnement ; `${VAR}` est remplacé par la valeur de la machine qui lance delest |
| `ports` | `domaine:port[/https\|/http]` : publié via le reverse proxy (HTTPS par défaut). `[ip:]hôte:conteneur[/tcp\|/udp]` : port de l'hôte, 1024 ou plus, hors 8080 et 8443 |
| `volumes` | Volumes nommés (déclarés sous `volumes:`) ou dossiers relatifs (`./data:/data`, soit `~delest/<projet>/data` sur l'hôte) ; chemins absolus et `..` refusés |
| `networks` | Réseaux déclarés sous `networks:` ; par défaut, le réseau du projet |
| `depends_on` | Services à démarrer avant celui-ci |
| `restart` | `no`, `always` ou `on-failure` |
| `healthcheck` | `test`, `interval`, `retries`, `start_period` |

Quelques règles :

- Tous les hôtes reçoivent les mêmes services : une description correspond à **un seul environnement**. Staging a sa propre description, car deux hôtes servant le même domaine se disputeraient son certificat.
- Un domaine ne peut être publié qu'une fois, sur un seul port d'un seul service, mais plusieurs domaines peuvent viser le même port.
- Ce que delest crée sur un hôte est préfixé par le nom du projet (`monapp-app`), ce qui permet à plusieurs projets de cohabiter. Les services d'un projet partagent un réseau par défaut et s'y joignent par leur nom court (`app-db`).
- Une variable `${VAR}` absente fait échouer la génération (`$$` donne un `$` littéral). delest ne gère pas les secrets : la valeur reste hors de Git, mais elle est écrite en clair sur l'hôte.

Pour la complétion et la validation dans l'éditeur, delest fournira un JSON Schema, à référencer en tête du fichier (`# yaml-language-server: $schema=…`). En attendant, `delest generate` valide le fichier et signale chaque erreur avec le service concerné.

> Définissez un `healthcheck` dès que possible : sans lui, un service qui démarre mais répond en erreur passerait pour un succès. `generate` (et à terme `plan`) affiche un avertissement s'il manque.

### Hôtes et SSH

L'authentification SSH passe par votre configuration habituelle (`~/.ssh/config`, agent SSH). Elle doit se faire sans saisie : une clé protégée par une phrase de passe doit être chargée dans l'agent (`ssh-add`).

Une adresse s'écrit `[root@]host[:port]`. Sans utilisateur ni port, ce sont ceux de `~/.ssh/config` qui s'appliquent (port 22 par défaut) ; delest vérifie sur l'hôte que la connexion est bien en root. Les alias de `~/.ssh/config` fonctionnent. IPv6 n'est pas encore pris en charge.

## Commandes

| Commande | Rôle |
|---|---|
| `delest init <adresse>` | Se connecte en root (`[root@]host[:port]`), installe Podman ou le met à jour s'il est plus ancien que 6.2.1, crée l'utilisateur `delest` et active son `linger`, installe le reverse proxy et la redirection nftables de 80 et 443, et ouvre 8080/8443 dans firewalld s'il est actif. Peut être relancée sans risque |
| `delest generate <dossier>` | Génère les fichiers Quadlet et les sites du reverse proxy (`<projet>.caddy`) de `./delest.yaml` dans un dossier local, sans connexion, pour les relire |
| `delest plan` | Valide la description, génère les fichiers Quadlet et les compare au serveur, sans rien changer |
| `delest apply` | Génère, envoie, valide, recharge systemd, redémarre les services modifiés et attend leur état sain |
| `delest status` | État des services systemd et des conteneurs |
| `delest logs <service> [-f]` | Journaux d'un service (`journalctl -u`) |
| `delest rollback <service>` | Revient à la version précédente des fichiers |

`plan` et `apply` traitent les hôtes de `delest.yaml` un par un. `apply` applique directement, sans demander de confirmation : lancez `plan` d'abord.

À venir : `--host <nom>` pour cibler un hôte, `--service <nom>` pour un seul service.

`delest` retourne un code de sortie non nul en cas d'échec, ce qui le rend utilisable dans un pipeline.

## Comment fonctionne `apply`

1. **Comparaison** : delest valide `delest.yaml`, en génère les fichiers Quadlet et les sites du reverse proxy, puis les compare au contenu actuel de l'hôte. Un domaine déjà publié par un autre projet arrête tout.
2. **Validation** de l'ensemble des fichiers qu'aurait l'hôte, avec le générateur Quadlet en mode essai (`quadlet -user -dryrun`) dans un dossier temporaire. En cas d'erreur, **rien n'est modifié**.
3. **Préparation** : création des dossiers montés (`~delest/<projet>/…`) et téléchargement des images modifiées, avant d'arrêter quoi que ce soit.
4. **Remplacement atomique** des fichiers modifiés et retrait de ceux qui ont disparu de `delest.yaml`, après l'arrêt de leurs services.
5. **`systemctl --user daemon-reload`** pour l'utilisateur `delest`, puis redémarrage des services modifiés, dans l'ordre de leurs dépendances (`depends_on`). Avec un `healthcheck`, le démarrage attend que le service soit sain.
6. **En cas d'échec** : affichage de la fin des journaux du service en échec, puis restauration des anciens fichiers et redémarrage de l'ancienne version.
7. **Reverse proxy** : si les sites du projet ont changé, ils sont rechargés sans coupure. S'ils sont refusés, les précédents sont remis.

> Sans `healthcheck`, un service est considéré comme démarré dès que son conteneur est lancé : un conteneur qui s'arrête aussitôt n'est pas détecté, et le retour arrière ne se déclenche pas.

Un service, réseau ou volume retiré de `delest.yaml` est arrêté et son fichier Quadlet supprimé, ce que `plan` annonce. Les **données** d'un volume ne sont jamais effacées. delest ne gère que les fichiers qu'il a lui-même déposés (repérés par un commentaire d'en-tête) : il ne supprime jamais ce que vous avez posé à la main.

## Exécution sans privilèges

delest se connecte en root, mais **aucun conteneur ne tourne en root** (voir `docs/adr/0005-services-rootless-utilisateur-delest.md`) :

- Tous les services de tous les projets tournent en rootless sous un seul utilisateur non privilégié, `delest`, créé par `delest init`. Son `linger` est activé pour que ses services tournent sans session ouverte.
- Les fichiers Quadlet sont déposés par root dans `/etc/containers/systemd/users/<uid>/` : l'utilisateur `delest` ne peut pas les modifier, donc un conteneur compromis ne peut pas s'y installer durablement.
- Chaque service reçoit `NoNewPrivileges` : aucun processus du conteneur ne peut gagner de privilèges, même par un binaire setuid.
- Les dossiers montés restent dans `~delest/<projet>/`. Les ports de l'hôte sous 1024 sont refusés.
- Les projets d'un même hôte ne sont pas isolés entre eux : ils partagent l'utilisateur `delest`.

## Reverse proxy

Chaque hôte a un reverse proxy, Caddy, installé par `delest init` dans une version fixée par delest (voir `docs/adr/0006-reverse-proxy-integre-rootless.md`). Comme dans Uncloud, on ne le déclare pas : il suffit de publier un port sous un domaine (`app.example.com:8000`).

- Caddy tourne lui aussi en rootless, sous l'utilisateur `delest`, sur les ports 8080 et 8443. Une règle nftables posée par root y redirige 80 et 443.
- Il joint les services par leur nom sur un réseau partagé, `delest-reverse-proxy`, sans publier leur port sur l'hôte. Seuls les services publiés sous un domaine rejoignent ce réseau.
- Chaque projet dépose son propre fichier de sites. `apply` refuse un domaine déjà pris par un autre projet.
- Les certificats sont obtenus automatiquement et gardés dans un volume dédié.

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
        run: delest apply
        working-directory: deploy
```

Conseil : gardez le déploiement dans un **dépôt d'infrastructure séparé** de celui de l'application, et mettez à jour le tag de l'image avec un outil comme Renovate ou Dependabot.

## Sécurité

- delest se connecte en **root** : utilisez une **clé SSH dédiée** au déploiement et protégez-la en conséquence (secret de CI, agent SSH).
- delest accepte la clé d'un hôte inconnu à la première connexion (`StrictHostKeyChecking=accept-new`), puis refuse toute clé qui change. Pour vérifier l'empreinte dès le départ, ajoutez-la vous-même à `known_hosts` avant le premier `delest init`.
- delest n'exécute que le gestionnaire de paquets (apt ou dnf, pour Podman, lors de `init`), `nft` (redirection de 80 et 443), `systemctl`, `journalctl` et des commandes de gestion de fichiers dans les dossiers Quadlet : aucun code de votre dépôt n'est exécuté sur le serveur par l'outil lui-même.
- Les valeurs sensibles (mots de passe, jetons) ne doivent pas figurer dans `delest.yaml` : utilisez l'interpolation `${VAR}` alimentée par les secrets de votre CI. delest ne gère pas encore les secrets Podman : la valeur est écrite en clair dans le fichier Quadlet sur l'hôte.

## Feuille de route

- [x] `init` : connexion root, Podman 6.2.1, utilisateur `delest`, reverse proxy Caddy et redirection nftables
- [x] Génération des fichiers Quadlet et des sites du reverse proxy depuis `delest.yaml` (`generate`)
- [x] `plan` et `apply`, avec validation préalable, attente de la santé, journaux et retour arrière en cas d'échec
- [ ] JSON Schema, `status`, `logs`, `--host`, `--service`
- [ ] `rollback` vers une version antérieure (hors échec de déploiement)
- [ ] Plusieurs hôtes pour un même environnement (en parallèle ou un par un ; certificats partagés à prévoir)
- [ ] `replicas` et mises à jour sans coupure (plusieurs conteneurs par service, redémarrage séquentiel derrière un reverse proxy)
- [ ] Secrets Podman
- [ ] Isolation entre projets (un utilisateur par projet)
- [ ] Durcissement par service (`cap_drop`, `read_only`)
- [ ] Pods et images (`.pod`, `.image`)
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
cargo test -- --ignored installation_reelle   # installe Podman sur un Fedora (lent, réseau)
cargo test -- --ignored deploiement_reel      # init + apply sur un Fedora avec systemd (conteneur privilégié, réseau)
delest init <adresse>   # avec mise activé, le binaire de target/debug est dans le PATH du projet
```

Les contributions sont les bienvenues : ouvrez une issue pour discuter avant une grosse modification.

## Licence

À définir (MIT ou Apache-2.0 suggérées).
