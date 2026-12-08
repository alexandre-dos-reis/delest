//! Host preparation: delest user, reverse proxy and 80/443 redirection (ADR 0005, 0006).

use anyhow::{Context, Result};
use openssh::Session;

use crate::ssh::{run, write_if_changed};

pub const USER: &str = "delest";
const MACHINE: &str = "delest@";
pub const PROXY_IMAGE: &str = "docker.io/library/caddy:2.11.9";
pub const PROXY_CONTAINER: &str = "delest-reverse-proxy";
const PROXY_DIR: &str = "/etc/delest/reverse-proxy";
pub const SITES_DIR: &str = "/etc/delest/reverse-proxy/sites";
const HEADER: &str = "# Managed by delest (init), do not edit.\n";

/// delest user, linger, nftables, directories and firewall; no effect if already in place.
const PREPARE: &str = r#"set -eu
if ! id -u delest >/dev/null 2>&1; then
  useradd --create-home --shell /usr/sbin/nologin --comment "delest (rootless containers)" delest
fi
grep -q '^delest:' /etc/subuid && grep -q '^delest:' /etc/subgid \
  || { echo "no subuid/subgid range for the delest user (/etc/subuid, /etc/subgid)" >&2; exit 1; }
loginctl enable-linger delest
systemctl start "user@$(id -u delest).service"
if ! command -v nft >/dev/null; then
  if command -v apt-get >/dev/null; then DEBIAN_FRONTEND=noninteractive apt-get -y -q install nftables >/dev/null
  else dnf -y -q install nftables; fi
fi
mkdir -p /etc/delest/reverse-proxy/sites "/etc/containers/systemd/users/$(id -u delest)"
# Files created afterwards inherit this type: the rootless reverse proxy can read them.
if command -v selinuxenabled >/dev/null && selinuxenabled; then chcon -R -t container_file_t /etc/delest/reverse-proxy; fi
if command -v firewall-cmd >/dev/null && firewall-cmd --state >/dev/null 2>&1; then
  firewall-cmd -q --permanent --add-port=8080/tcp --add-port=8443/tcp --add-port=8443/udp
  firewall-cmd -q --reload
fi
"#;

/// 80 and 443 redirected to the rootless reverse proxy; recreated on every load.
const NFTABLES: &str = "table inet delest
delete table inet delest
table inet delest {
\tchain prerouting {
\t\ttype nat hook prerouting priority dstnat; policy accept;
\t\ttcp dport 80 redirect to :8080
\t\ttcp dport 443 redirect to :8443
\t\tudp dport 443 redirect to :8443
\t}
}
";

const NFTABLES_SERVICE: &str = "[Unit]
Description=Redirect 80 and 443 to the delest reverse proxy
After=nftables.service firewalld.service

[Service]
Type=oneshot
RemainAfterExit=yes
ExecStart=/usr/sbin/nft -f /etc/delest/nftables.nft
ExecStop=/usr/sbin/nft delete table inet delest

[Install]
WantedBy=multi-user.target
";

/// Caddy listens on 8080/8443; its automatic redirects would point to :8443, hence the explicit redirect.
const CADDYFILE: &str = "{
\thttp_port 8080
\thttps_port 8443
\tauto_https disable_redirects
}

http:// {
\tredir https://{host}{uri} 308
}

import /etc/caddy/sites/*.caddy
";

pub fn units_dir(uid: &str) -> String {
    format!("/etc/containers/systemd/users/{uid}")
}

pub async fn uid(session: &Session) -> Result<String> {
    run(session, "id", &["-u", USER]).await.context("delest user missing: run `delest init` first")
}

/// `systemctl` in the delest user's systemd manager.
pub async fn systemctl(session: &Session, args: &[&str]) -> Result<String> {
    run(session, "systemctl", &[&["--user", "-M", MACHINE], args].concat()).await
}

/// Command run as the delest user, in its systemd manager (full rootless environment).
pub async fn as_delest(session: &Session, args: &[&str]) -> Result<String> {
    run(session, "systemd-run", &[&["-M", MACHINE, "--user", "--wait", "--pipe", "--quiet", "--"], args].concat()).await
}

/// Prepares the host after Podman is installed.
pub async fn prepare(session: &Session) -> Result<()> {
    run(session, "sh", &["-c", PREPARE]).await?;

    write_if_changed(session, "/etc/delest/nftables.nft", NFTABLES).await?;
    write_if_changed(session, "/etc/systemd/system/delest-nftables.service", NFTABLES_SERVICE).await?;
    let nft = "systemctl daemon-reload && systemctl enable -q delest-nftables.service && systemctl restart delest-nftables.service";
    run(session, "sh", &["-c", nft]).await?;

    let d = units_dir(&uid(session).await?);
    let container = format!(
        "{HEADER}
[Unit]
Description=delest reverse proxy (Caddy)

[Container]
ContainerName={PROXY_CONTAINER}
Image={PROXY_IMAGE}
Network={PROXY_CONTAINER}.network
PublishPort=8080:8080
PublishPort=8443:8443
PublishPort=8443:8443/udp
Volume={PROXY_CONTAINER}-data.volume:/data
Volume={PROXY_DIR}:/etc/caddy:ro
NoNewPrivileges=true

[Service]
Restart=always

[Install]
WantedBy=default.target
"
    );
    let files = [
        (format!("{d}/{PROXY_CONTAINER}.container"), container),
        (format!("{d}/{PROXY_CONTAINER}.network"), format!("{HEADER}\n[Network]\nNetworkName={PROXY_CONTAINER}\n")),
        (format!("{d}/{PROXY_CONTAINER}-data.volume"), format!("{HEADER}\n[Volume]\nVolumeName={PROXY_CONTAINER}-data\n")),
        (format!("{PROXY_DIR}/Caddyfile"), CADDYFILE.to_string()),
    ];
    let mut changed = false;
    for (path, content) in &files {
        changed |= write_if_changed(session, path, content).await?;
    }
    // Pull before starting: a slow pull would exceed systemd's start timeout.
    as_delest(session, &["podman", "pull", "--quiet", PROXY_IMAGE]).await?;
    systemctl(session, &["daemon-reload"]).await?;
    systemctl(session, &[if changed { "restart" } else { "start" }, &format!("{PROXY_CONTAINER}.service")]).await?;
    Ok(())
}
