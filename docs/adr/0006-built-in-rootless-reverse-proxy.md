# The Reverse proxy (Caddy) is built into delest and runs rootless behind an nftables redirect

Each **Host** has a single **Reverse proxy**, Caddy, installed by `delest init` from an image whose version delest pins, which receives the HTTP and HTTPS traffic of all **Projects**. As in Uncloud, the consumer does not declare it: they publish a **Service** port under a domain (`ports: ["app.example.com:8000/https"]`), and the Reverse proxy reaches the **Container** by name on a shared **Network**, with no port published on the Host. Caddy runs rootless under the **delest user** and listens on 8080 and 8443, to which root redirects 80 and 443 with an nftables rule. No Container is therefore rootful.

The domain is mandatory, the protocol defaults to `https` (`/http` for plain HTTP), and a domain targets a single port of a single Service. Each Project places its own sites file, included by Caddy: `apply` only touches that file and rejects a domain already taken by another Project. TLS certificates are kept in a dedicated volume.

## Considered Options

- Caddy declared by each consumer as an ordinary Service: two Projects cannot hold 80 and 443 at the same time.
- Rootful Caddy opening 80 and 443 directly: the first choice, dropped because a rootful container cannot join rootless Networks. Each Service would have had to be published on a loopback port chosen by delest, with those assignments kept on the Host, and the component most exposed to the Internet would have run as root.
- Lower `net.ipv4.ip_unprivileged_port_start` to 80: every account on the Host could open ports 80 to 1023.

## Consequences

`init` manages an nftables rule on the Host, which is acceptable since 80 and 443 do not change. Services published under a domain join the Reverse proxy's shared Network, where they can also reach the published Services of other Projects: this is consistent with the lack of isolation between Projects (ADR 0005).
