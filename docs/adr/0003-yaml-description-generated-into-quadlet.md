# delest generates Quadlet files from a YAML **Description**

The consumer describes their **Services**, **Networks** and **Volumes** in a single YAML file, the **Description**, without knowing anything about Quadlet, and delest generates the Quadlet files from it. The vocabulary borrows from Docker Compose (`image`, `ports`, `depends_on`, `healthcheck`…) because it is already familiar, but delest promises no compatibility with Compose. The file is validated by a JSON Schema that delest generates from its types: this gives typing and writing assistance in the editor, without an exotic language.

## Considered Options

- Hand-written Quadlet files sent as is (initial design): they force the consumer to know Quadlet.
- TOML: the syntax is heavy for nested structures (`[[hosts]]`).
- KDL or Nickel: nicer syntax or richer typing, but little-known formats.
- Pkl: the best typing in the editor, but it requires an external binary next to delest.
- Actual compatibility with a subset of `compose.yaml`: users would expect all the rest of Compose.

## Consequences

The term "service" is chosen over "container" because a Service may one day have several **Containers** (`replicas`). There is no escape hatch: a Podman option that delest does not model is unreachable until it is added to the format. All **Hosts** receive the same declarations: a Description therefore matches a single environment, and staging has its own Description, since two Hosts serving the same domain would fight over its TLS certificate. Only Services (`.container` units), Networks and Volumes are supported: `.pod` and `.image` may come later, while `.build` and `.kube` are excluded.

delest does not manage secrets. Sensitive values go through `${VAR}` interpolation in `environment`, read from the environment of the machine running delest: they stay out of Git, but are written in clear text in the **Units** on the Host.
