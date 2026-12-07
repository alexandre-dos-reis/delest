# GitOps : pistes à l'étude

> **Statut : réflexion, aucune décision prise.** Notes issues d'une discussion du 2026-12-07. Quand une direction sera choisie, l'écrire dans un ADR (`docs/adr/`).

delest est déjà proche du modèle GitOps : la **Description** (`delest.yaml`) est déclarative et versionnée, `plan` compare l'état voulu à celui de l'**Hôte**, et `apply` est idempotent avec retour arrière. La question est de savoir qui déclenche `apply`, et d'où.

## Piste 1 : push depuis la CI (recommandée pour commencer)

Le dépôt d'infrastructure est la source de vérité, et la CI pilote les Hôtes par SSH :

| Moment | Action |
|---|---|
| Pull request | `delest plan`, résultat posté en commentaire : la revue porte sur le vrai diff de l'Hôte |
| Merge sur `main` | `delest apply` |
| Tâche planifiée (par exemple toutes les heures) | `delest plan` échoue s'il y a un écart : **détection de dérive** |
| Retour arrière | `git revert`, puis le pipeline réapplique |

**À ajouter dans delest :**
- `plan --exit-code` : 0 s'il n'y a rien à faire, 2 en cas d'écart, 1 en cas d'erreur (comme Terraform), pour la détection de dérive ;
- un verrou sur l'Hôte (`flock` sur `/run/delest.lock`) pendant `apply`. Aujourd'hui, rien n'empêche deux pipelines simultanés de se marcher dessus.

**Secrets :** les `${VAR}` viennent des secrets de la CI, comme aujourd'hui.

**Point faible :** la CI détient une clé SSH **root** pour tous les Hôtes. Il faut au minimum un environnement protégé (approbation, limité à `main`) et une clé distincte par environnement.

Effort estimé : environ une demi-journée.

## Piste 2 : pull depuis l'Hôte (vrai GitOps)

Chaque Hôte se réconcilie seul. Un timer systemd lance périodiquement une synchronisation : `git fetch` avec une deploy key en lecture seule, puis application locale.

**Pour :**
- aucun accès root entrant, la CI n'a plus de clé SSH ;
- la dérive est **corrigée**, pas seulement détectée ;
- un Hôte isolé rattrape son retard à son retour ;
- les Hôtes derrière un NAT ou injoignables depuis la CI deviennent possibles.

**Contre :**
- les secrets doivent vivre sur l'Hôte (fichier lisible par root seul, ou un coffre) ;
- il faut installer quelque chose sur l'Hôte. Ce n'est pas un démon, juste un timer, mais ça écorne le « rien à installer » du README. C'est la forme la plus simple du « mode agent optionnel » de la feuille de route.

Deux façons de la réaliser :

### 2a. `delest sync`, écrit dans delest

delest saurait exécuter ses commandes **localement** et plus seulement par SSH. Il faudrait une petite abstraction « exécuteur », SSH ou local, puisque tout passe aujourd'hui par une session `openssh`. On garde toutes les garanties d'`apply` : validation, retour arrière, refus des domaines déjà pris.

### 2b. Materia, alimenté par `delest generate`

[Materia](https://awesome.ecosyste.ms/projects/github.com%2Fstryan%2Fmateria) est un outil GitOps existant pour les Quadlets Podman (Go, GPL-3.0). Il tourne sur l'Hôte, interroge un dépôt Git, installe les composants (fichiers Quadlet et fichiers de données), gère variables et secrets (age), redémarre ce qui change et supprime ce qui n'est plus attribué. Un `MANIFEST.toml` répartit les composants entre les Hôtes. Il existe un [exemple réel](https://codeberg.org/clesecq/gitops) d'une vingtaine de services sur Fedora CoreOS.

Materia attend des **fichiers Quadlet écrits à la main**, ce que l'ADR 0003 écarte. Il ne remplace donc pas delest, mais pourrait **consommer ce qu'il génère**, sur le modèle Helm + Argo CD :

```
delest.yaml ──(CI : delest generate)──▶ dépôt « rendu » (Quadlet + .caddy) ──(pull)──▶ Materia sur l'Hôte
```

**Ce qu'on gagnerait :** du pull sans écrire d'agent, et une gestion des secrets sur l'Hôte (age), qui manque à delest.

**À vérifier avant de choisir** (hypothèses, ni la documentation ni le code de Materia n'ont été lus) :
- Materia offre-t-il l'équivalent des garanties d'`apply` : validation préalable, retour arrière avec journaux, refus d'un domaine déjà pris par un autre **Projet** ?
- En rootless, Materia utilise par défaut les dossiers XDG (`~/.config/containers/systemd`). L'ADR 0005 impose `/etc/containers/systemd/users/<uid>/`, pour que l'**Utilisateur delest** ne puisse pas modifier ses propres **Unités**. Est-ce configurable ?
- `delest init` reste nécessaire (Utilisateur delest, nftables, **Reverse proxy**). Comment s'articule-t-il avec Materia ?
- Les sites `.caddy` peuvent passer en fichiers de données, mais comment déclencher le rechargement du Reverse proxy ?

Effort estimé pour un essai : environ une demi-journée.

## Outils écartés ou non étudiés

- **[doco-cd](https://github.com/kimdre/doco-cd)** : écarté. C'est du GitOps pour Docker Compose et Swarm, avec Docker comme prérequis. Aucune prise en charge connue de Podman, ni de Quadlet ou systemd.
- **[quadit](https://docs.rs/crate/quadit/latest)** : outil GitOps pour Quadlet en Rust, orienté rootless. Non étudié. Il a sans doute la même limite que Materia (fichiers Quadlet écrits à la main).

## Recommandation provisoire

1. **Maintenant :** piste 1, avec `plan --exit-code` et le verrou sur l'Hôte. C'est simple, on garde toutes les garanties d'`apply`, et ça couvre l'essentiel : revue du diff, source de vérité dans Git, retour arrière par `git revert`, détection de dérive.
2. **Si le pull devient nécessaire** (plus de clé root dans la CI, Hôtes injoignables, correction automatique de la dérive) : faire d'abord l'essai de la piste 2b (Materia + `delest generate`). Si les points à vérifier se règlent, on évite d'écrire un agent. Sinon, piste 2a.

**Dans tous les cas :** épingler les tags d'images (`app:1.4.2`, jamais `latest`) et laisser Renovate ou Dependabot ouvrir les PR de mise à jour. Sinon, Git n'est plus vraiment la source de vérité.
