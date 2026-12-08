# All Services run rootless under a single delest user

Root is only used for the **Connection** and to prepare the **Host**. All **Containers**, of all **Projects**, run rootless under the same unprivileged account, the **delest user**, which delest creates. Each Service also gets `NoNewPrivileges=true`. This minimizes what a compromised Container can do on the Host, without multiplying accounts as long as separating Projects is not needed.

## Considered Options

- A `mode: rootful | rootless` setting per Host: it grants root to a whole Project, the opposite of the "as strict as possible" principle.
- One user per Project: better isolation between Projects, postponed.
- Drop all capabilities or make the filesystem read-only by default: many common images would no longer start (Postgres switches user at startup, for example).

## Consequences

Projects on the same Host are not isolated from each other: they share the delest user. **Units** are placed in `/etc/containers/systemd/users/<uid>/` rather than `~/.config/containers/systemd/`: a compromised Container that reached the delest user could not rewrite its own Units to survive a reboot.

A Host directory can only be mounted in relative form (`./data:/data`), and it then refers to `~delest/<project>/data`, which delest creates. Absolute paths and paths going up a level (`..`) are rejected.

A Service cannot publish a Host port below 1024. Ports 80 and 443 are reserved for the **Reverse proxy** (ADR 0006).
