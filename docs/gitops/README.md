# GitOps: options under study

> **Status: exploration, no decision made.** Notes from a discussion on 2026-12-07. Once a direction is chosen, write it down in an ADR (`docs/adr/`).

delest is already close to the GitOps model: the **Description** (`delest.yaml`) is declarative and versioned, `plan` compares the desired state with the **Host**'s, and `apply` is idempotent with rollback. The question is who triggers `apply`, and from where.

## Option 1: push from CI (recommended to start)

The infrastructure repository is the source of truth, and CI drives the Hosts over SSH:

| When | Action |
|---|---|
| Pull request | `delest plan`, result posted as a comment: the review covers the Host's actual diff |
| Merge to `main` | `delest apply` |
| Scheduled job (hourly, for example) | `delest plan` fails if there is a difference: **drift detection** |
| Rollback | `git revert`, then the pipeline reapplies |

**To add to delest:**
- `plan --exit-code`: 0 if there is nothing to do, 2 on a difference, 1 on error (like Terraform), for drift detection;
- a lock on the Host (`flock` on `/run/delest.lock`) during `apply`. Today, nothing prevents two concurrent pipelines from stepping on each other.

**Secrets:** `${VAR}` values come from CI secrets, as today.

**Weak spot:** CI holds a **root** SSH key for every Host. At minimum it needs a protected environment (approval, restricted to `main`) and a separate key per environment.

Estimated effort: about half a day.

## Option 2: pull from the Host (true GitOps)

Each Host reconciles itself. A systemd timer periodically runs a sync: `git fetch` with a read-only deploy key, then a local apply.

**Pros:**
- no inbound root access, CI no longer holds an SSH key;
- drift is **corrected**, not just detected;
- an isolated Host catches up when it comes back;
- Hosts behind NAT or unreachable from CI become possible.

**Cons:**
- secrets must live on the Host (a file readable by root only, or a vault);
- something has to be installed on the Host. Not a daemon, just a timer, but it dents the README's "nothing to install". It is the simplest form of the roadmap's "optional agent mode".

Two ways to build it:

### 2a. `delest sync`, written into delest

delest would be able to run its commands **locally** and not only over SSH. That needs a small "executor" abstraction, SSH or local, since everything currently goes through an `openssh` session. All of `apply`'s guarantees are kept: validation, rollback, rejection of domains already taken.

### 2b. Materia, fed by `delest generate`

[Materia](https://awesome.ecosyste.ms/projects/github.com%2Fstryan%2Fmateria) is an existing GitOps tool for Podman Quadlets (Go, GPL-3.0). It runs on the Host, polls a Git repository, installs components (Quadlet files and data files), handles variables and secrets (age), restarts what changes and removes what is no longer assigned. A `MANIFEST.toml` distributes components across Hosts. There is a [real-world example](https://codeberg.org/clesecq/gitops) of about twenty services on Fedora CoreOS.

Materia expects **hand-written Quadlet files**, which ADR 0003 rules out. So it does not replace delest, but it could **consume what delest generates**, on the Helm + Argo CD model:

```
delest.yaml ──(CI: delest generate)──▶ "rendered" repository (Quadlet + .caddy) ──(pull)──▶ Materia on the Host
```

**What we would gain:** pull without writing an agent, and secret management on the Host (age), which delest lacks.

**To check before choosing** (assumptions, neither Materia's documentation nor its code has been read):
- Does Materia offer the equivalent of `apply`'s guarantees: prior validation, rollback with logs, rejection of a domain already taken by another **Project**?
- Rootless, Materia defaults to XDG directories (`~/.config/containers/systemd`). ADR 0005 requires `/etc/containers/systemd/users/<uid>/`, so that the **delest user** cannot modify its own **Units**. Is that configurable?
- `delest init` is still needed (delest user, nftables, **Reverse proxy**). How does it fit with Materia?
- The `.caddy` sites can become data files, but how is the Reverse proxy reload triggered?

Estimated effort for a trial: about half a day.

## Tools ruled out or not studied

- **[doco-cd](https://github.com/kimdre/doco-cd)**: ruled out. It is GitOps for Docker Compose and Swarm, with Docker as a prerequisite. No known support for Podman, Quadlet or systemd.
- **[quadit](https://docs.rs/crate/quadit/latest)**: GitOps tool for Quadlet in Rust, rootless-oriented. Not studied. It probably has the same limit as Materia (hand-written Quadlet files).

## Tentative recommendation

1. **Now:** option 1, with `plan --exit-code` and the Host lock. It is simple, keeps all of `apply`'s guarantees, and covers the essentials: diff review, source of truth in Git, rollback through `git revert`, drift detection.
2. **If pull becomes necessary** (no more root key in CI, unreachable Hosts, automatic drift correction): first trial option 2b (Materia + `delest generate`). If the open questions are resolved, we avoid writing an agent. Otherwise, option 2a.

**In every case:** pin image tags (`app:1.4.2`, never `latest`) and let Renovate or Dependabot open the update PRs. Otherwise Git is no longer really the source of truth.
