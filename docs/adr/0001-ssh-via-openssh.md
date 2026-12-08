# SSH through the system's OpenSSH binary (`openssh` crate, tokio)

The **Connection** goes through the `openssh` crate (`native-mux` backend), which drives the user's `ssh` with a ControlMaster. All existing configuration (`~/.ssh/config`, agent, `known_hosts`, `ProxyJump`) is thus honored without being reimplemented. Accepted trade-off: the code is async (tokio `current_thread`) and only non-interactive authentication is possible (a key without a passphrase or loaded in the agent).

## Considered Options

- `std::process::Command` + `ssh`: no dependency and synchronous, but we would have to handle multiplexing and error parsing ourselves.
- `russh` / `ssh2`: we would have to reimplement `~/.ssh/config`, `ProxyJump` and the agent, and the behavior would differ from the user's `ssh`.

## Consequences

Unknown host keys are accepted on first connection (`StrictHostKeyChecking=accept-new`, the crate's default), then checked. A key that changes causes an error.
