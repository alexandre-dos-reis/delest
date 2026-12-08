# delest

**Offload your deployments.**
A light and fast tool, written in Rust, to deploy Podman containers with Quadlet and systemd.

> **Status: pre-alpha.** This README describes the target design. `init`, `generate`, `plan` and `apply` are implemented; `status`, `logs`, `rollback` and the common options are coming.

---

## Why delest?

[Quadlet](https://docs.podman.io/en/latest/markdown/podman-systemd.unit.5.html) turns plain files into systemd services that manage Podman containers. It is simple, robust, and needs no daemon. But you have to learn its format, and the tooling around it is missing: sending the files to a server, validating them, reloading systemd, restarting what changed, checking that it runs, rolling back if it fails.

**delest** takes care of that. You describe your services in a YAML file with a vocabulary close to Docker Compose, and delest generates the Quadlet files and deploys them, installing nothing on the server except Podman, which it installs itself:

- **Light**: a single Rust binary, no agent or daemon to maintain on the server.
- **Fast**: only modified files are sent, only the affected services are restarted.
- **Safe**: every change is validated before being applied, and automatically reverted if it fails.
- **Familiar**: a single YAML description, versionable in Git, with completion and validation in the editor through a JSON Schema. No knowledge of Quadlet is needed.
- **Transparent**: on the server, delest only does what you would do by hand (placing Quadlet files, `systemctl`, `journalctl`).

## What delest does not do

- It is **not an orchestrator**: no automatic placement, no cross-machine networking, no service discovery. Each host is managed independently.
- It does **not build images** or host a registry: it deploys images that are already published.
- It does not replace a monitoring tool: it checks state at deployment time, not continuously.

If you are looking for a multi-machine cluster, look at tools like Uncloud or Nomad instead.

## Requirements

**On the server:**

- Linux with systemd and cgroup v2
- **Root** SSH access with a key (see `docs/adr/0004-root-connection-and-podman-installation.md`). Root is only used to prepare the host: the containers themselves run without privileges
- A distribution using apt or dnf and providing **Podman 6.2.1 or later**: `delest init` installs or upgrades it

**On your machine:** an `ssh` client and the `delest` binary.

## Installation

```bash
# from source (once published on crates.io)
cargo install delest

# or from the repository
git clone https://github.com/<you>/delest
cd delest
cargo install --path .
```

## Quick start

```bash
# 1. Prepare the host: installs or upgrades Podman (6.2.1 minimum)
delest init root@203.0.113.10

# 2. Review the Quadlet files generated from ./delest.yaml
delest generate out/

# 3. See what would change on the host, without modifying anything
delest plan

# 4. Apply
delest apply

# 5. Check (coming)
delest status
delest logs app -f
```

## Description

Everything is declared in a single file, `delest.yaml`, which delest looks for in the current directory:

```yaml
# deploy/delest.yaml
project: myapp

hosts:
  prod-1: { address: root@203.0.113.10 }

volumes:
  app-db: {}

services:
  app-db:
    image: docker.io/library/postgres:17
    volumes:
      - app-db:/var/lib/postgresql/data
      - ./init:/docker-entrypoint-initdb.d:ro   # ~delest/myapp/init on the host
    environment:
      POSTGRES_PASSWORD: ${DB_PASSWORD}   # read from delest's environment
  app:
    image: ghcr.io/me/app:1.4.2
    ports:
      - app.example.com:8000          # HTTPS through the reverse proxy, automatic certificate
      - www.example.com:8000
    depends_on: [app-db]
    restart: on-failure
    # delest waits for the service to be healthy before considering the deployment successful
    healthcheck:
      test: curl -f http://localhost:8000/healthz
      interval: 5s
      retries: 3
      start_period: 30s
```

The vocabulary is inspired by Docker Compose, but delest **is not compatible with Compose**: only the fields below are accepted, and any unknown field is an error.

| Service field | Role |
|---|---|
| `image` | Image to run (already published) |
| `command` | Command replacing the image's |
| `environment` | Environment variables; `${VAR}` is replaced with the value from the machine running delest |
| `ports` | `domain:port[/https\|/http]`: published through the reverse proxy (HTTPS by default). `[ip:]host:container[/tcp\|/udp]`: host port, 1024 or above, except 8080 and 8443 |
| `volumes` | Named volumes (declared under `volumes:`) or relative directories (`./data:/data`, i.e. `~delest/<project>/data` on the host); absolute paths and `..` are rejected |
| `networks` | Networks declared under `networks:`; by default, the project's network |
| `depends_on` | Services to start before this one |
| `restart` | `no`, `always` or `on-failure` |
| `healthcheck` | `test`, `interval`, `retries`, `start_period` |

A few rules:

- All hosts receive the same services: a description matches **a single environment**. Staging has its own description, since two hosts serving the same domain would fight over its certificate.
- A domain can only be published once, on a single port of a single service, but several domains can target the same port.
- What delest creates on a host is prefixed with the project name (`myapp-app`), which lets several projects coexist. A project's services share a default network and reach each other by their short name (`app-db`).
- A missing `${VAR}` variable makes generation fail (`$$` gives a literal `$`). delest does not manage secrets: the value stays out of Git, but it is written in clear text on the host.

For completion and validation in the editor, delest will provide a JSON Schema, to reference at the top of the file (`# yaml-language-server: $schema=…`). Meanwhile, `delest generate` validates the file and reports each error with the service concerned.

> Define a `healthcheck` whenever possible: without it, a service that starts but answers with errors would pass as a success. `generate` (and eventually `plan`) prints a warning when it is missing.

### Hosts and SSH

SSH authentication goes through your usual configuration (`~/.ssh/config`, SSH agent). It must be non-interactive: a passphrase-protected key must be loaded in the agent (`ssh-add`).

An address is written `[root@]host[:port]`. Without a user or port, those of `~/.ssh/config` apply (port 22 by default); delest checks on the host that the connection is indeed root. `~/.ssh/config` aliases work. IPv6 is not supported yet.

## Commands

| Command | Role |
|---|---|
| `delest init <address>` | Connects as root (`[root@]host[:port]`), installs Podman or upgrades it if older than 6.2.1, creates the `delest` user and enables its `linger`, installs the reverse proxy and the nftables redirection of 80 and 443, and opens 8080/8443 in firewalld if it is active. Safe to rerun |
| `delest generate <dir>` | Generates the Quadlet files and reverse proxy sites (`<project>.caddy`) of `./delest.yaml` into a local directory, without connecting, for review |
| `delest plan` | Validates the description, generates the Quadlet files and compares them with the server, without changing anything |
| `delest apply` | Generates, sends, validates, reloads systemd, restarts the modified services and waits for them to be healthy |
| `delest status` | State of the systemd services and containers |
| `delest logs <service> [-f]` | A service's logs (`journalctl -u`) |
| `delest rollback <service>` | Goes back to the previous version of the files |

`plan` and `apply` process the hosts of `delest.yaml` one by one. `apply` applies directly, without asking for confirmation: run `plan` first.

Coming: `--host <name>` to target one host, `--service <name>` for a single service.

`delest` returns a non-zero exit code on failure, which makes it usable in a pipeline.

## How `apply` works

1. **Comparison**: delest validates `delest.yaml`, generates its Quadlet files and reverse proxy sites, then compares them with the host's current content. A domain already published by another project stops everything.
2. **Validation** of the full set of files the host would have, with the Quadlet generator in dry-run mode (`quadlet -user -dryrun`) in a temporary directory. On error, **nothing is modified**.
3. **Preparation**: creation of the mounted directories (`~delest/<project>/…`) and pulling of the modified images, before stopping anything.
4. **Atomic replacement** of the modified files and removal of those that disappeared from `delest.yaml`, after stopping their services.
5. **`systemctl --user daemon-reload`** for the `delest` user, then restart of the modified services, in their dependency order (`depends_on`). With a `healthcheck`, the start waits for the service to be healthy.
6. **On failure**: the tail of the failing service's logs is printed, then the old files are restored and the old version restarted.
7. **Reverse proxy**: if the project's sites changed, they are reloaded without downtime. If they are rejected, the previous ones are put back.

> Without a `healthcheck`, a service is considered started as soon as its container is launched: a container that exits immediately is not detected, and the rollback is not triggered.

A service, network or volume removed from `delest.yaml` is stopped and its Quadlet file deleted, which `plan` announces. A volume's **data** is never erased. delest only manages the files it placed itself (identified by a header comment): it never deletes what you placed by hand.

## Running without privileges

delest connects as root, but **no container runs as root** (see `docs/adr/0005-rootless-services-under-delest-user.md`):

- All services of all projects run rootless under a single unprivileged user, `delest`, created by `delest init`. Its `linger` is enabled so that its services run without an open session.
- Quadlet files are placed by root in `/etc/containers/systemd/users/<uid>/`: the `delest` user cannot modify them, so a compromised container cannot persist there.
- Each service gets `NoNewPrivileges`: no process in the container can gain privileges, even through a setuid binary.
- Mounted directories stay within `~delest/<project>/`. Host ports below 1024 are rejected.
- Projects on the same host are not isolated from each other: they share the `delest` user.

## Reverse proxy

Each host has a reverse proxy, Caddy, installed by `delest init` in a version pinned by delest (see `docs/adr/0006-built-in-rootless-reverse-proxy.md`). As in Uncloud, you do not declare it: you just publish a port under a domain (`app.example.com:8000`).

- Caddy also runs rootless, under the `delest` user, on ports 8080 and 8443. An nftables rule set by root redirects 80 and 443 there.
- It reaches services by name on a shared network, `delest-reverse-proxy`, without publishing their port on the host. Only services published under a domain join this network.
- Each project places its own sites file. `apply` rejects a domain already taken by another project.
- Certificates are obtained automatically and kept in a dedicated volume.

## Continuous integration

```yaml
# .github/workflows/deploy.yml (infrastructure repository)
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
      - name: SSH key
        run: |
          mkdir -p ~/.ssh
          echo "${{ secrets.DEPLOY_SSH_KEY }}" > ~/.ssh/id_ed25519
          chmod 600 ~/.ssh/id_ed25519
          ssh-keyscan -H ${{ secrets.DEPLOY_HOST }} >> ~/.ssh/known_hosts
      - name: Deploy
        run: delest apply
        working-directory: deploy
```

Tip: keep the deployment in an **infrastructure repository separate** from the application's, and update the image tag with a tool like Renovate or Dependabot.

## Security

- delest connects as **root**: use a **dedicated SSH key** for deployment and protect it accordingly (CI secret, SSH agent).
- delest accepts an unknown host's key on first connection (`StrictHostKeyChecking=accept-new`), then rejects any key that changes. To check the fingerprint from the start, add it to `known_hosts` yourself before the first `delest init`.
- delest only runs the package manager (apt or dnf, for Podman, during `init`), `nft` (redirection of 80 and 443), `systemctl`, `journalctl` and file management commands in the Quadlet directories: no code from your repository is run on the server by the tool itself.
- Sensitive values (passwords, tokens) must not appear in `delest.yaml`: use `${VAR}` interpolation fed by your CI secrets. delest does not manage Podman secrets yet: the value is written in clear text in the Quadlet file on the host.

## Roadmap

- [x] `init`: root connection, Podman 6.2.1, `delest` user, Caddy reverse proxy and nftables redirection
- [x] Generation of Quadlet files and reverse proxy sites from `delest.yaml` (`generate`)
- [x] `plan` and `apply`, with prior validation, health wait, logs and rollback on failure
- [ ] JSON Schema, `status`, `logs`, `--host`, `--service`
- [ ] `rollback` to an earlier version (outside of a failed deployment)
- [ ] Several hosts for the same environment (in parallel or one by one; shared certificates to plan for)
- [ ] `replicas` and zero-downtime updates (several containers per service, sequential restart behind a reverse proxy)
- [ ] Podman secrets
- [ ] Isolation between projects (one user per project)
- [ ] Per-service hardening (`cap_drop`, `read_only`)
- [ ] Pods and images (`.pod`, `.image`)
- [ ] Machine-readable output (`--output json`)
- [ ] Optional agent mode on the server

## Comparison

| | delest | Uncloud | Kamal | Ansible |
|---|---|---|---|---|
| Engine | Podman + Quadlet | Docker | Docker | your choice |
| Daemon on the server | no | yes | no | no |
| Coordinated multi-machine | no (independent hosts) | yes | partial | yes, to write |
| systemd integration | native | no | no | to write |

## Development

The Rust version is pinned in `mise.toml`. Docker (for the tests) is not managed by mise.

```bash
mise install        # installs the project's Rust toolchain
cargo build
cargo test          # requires Docker: starts a Debian sshd through testcontainers
cargo test -- --ignored real_install      # installs Podman on a Fedora (slow, network)
cargo test -- --ignored real_deployment   # init + apply on a Fedora with systemd (privileged container, network)
delest init <address>   # with mise enabled, the target/debug binary is on the project PATH
```

Contributions are welcome: open an issue to discuss before a large change.

## License

To be decided (MIT or Apache-2.0 suggested).
