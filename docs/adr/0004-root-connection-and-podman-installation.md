# delest connects as root and installs Podman 6.2.1 or later itself

The **Connection** is always made as root, while **Containers** run without privileges (ADR 0005): delest will have to manage parts of the **Host** other than **Units** (WireGuard, reverse proxy…), and `delest init` installs or upgrades Podman with the distribution's package manager (apt or dnf) up to at least version 6.2.1. A version that is already sufficient is left alone. If the distribution does not provide a recent enough version, `init` fails without looking for another source.

## Considered Options

- SSH user in a `delest` group with polkit rights limited to managing units (former ADR 0002): that group is no longer enough once delest manages more than units.
- Only check the Podman version and print the install command: the server stays unmodified, but the Host is not ready in a single command.
- Exact Podman version: no source provides it on every distribution.

## Consequences

A delest SSH key grants full root access to the Hosts. A distribution whose repositories do not yet have Podman 6.2.1 (Debian 13 ships 5.4) cannot be used.
