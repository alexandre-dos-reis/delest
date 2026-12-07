//! Préparation d'un Hôte : Utilisateur delest, Reverse proxy et redirection de 80/443 (ADR 0005, 0006).

use anyhow::{Context, Result};
use openssh::Session;

use crate::ssh::{ecrire_si_different, run};

pub const UTILISATEUR: &str = "delest";
const MACHINE: &str = "delest@";
pub const IMAGE_PROXY: &str = "docker.io/library/caddy:2.11.9";
pub const CONTENEUR_PROXY: &str = "delest-reverse-proxy";
const DOSSIER_PROXY: &str = "/etc/delest/reverse-proxy";
pub const DOSSIER_SITES: &str = "/etc/delest/reverse-proxy/sites";
const EN_TETE: &str = "# Géré par delest (init), ne pas modifier.\n";

/// Utilisateur delest, linger, nftables, dossiers et pare-feu ; sans effet s'ils sont déjà en place.
const PREPARER: &str = r#"set -eu
if ! id -u delest >/dev/null 2>&1; then
  useradd --create-home --shell /usr/sbin/nologin --comment "delest (conteneurs rootless)" delest
fi
grep -q '^delest:' /etc/subuid && grep -q '^delest:' /etc/subgid \
  || { echo "aucune plage subuid/subgid pour l'utilisateur delest (/etc/subuid, /etc/subgid)" >&2; exit 1; }
loginctl enable-linger delest
systemctl start "user@$(id -u delest).service"
if ! command -v nft >/dev/null; then
  if command -v apt-get >/dev/null; then DEBIAN_FRONTEND=noninteractive apt-get -y -q install nftables >/dev/null
  else dnf -y -q install nftables; fi
fi
mkdir -p /etc/delest/reverse-proxy/sites "/etc/containers/systemd/users/$(id -u delest)"
# Les fichiers créés ensuite héritent de ce type : le reverse proxy rootless peut les lire.
if command -v selinuxenabled >/dev/null && selinuxenabled; then chcon -R -t container_file_t /etc/delest/reverse-proxy; fi
if command -v firewall-cmd >/dev/null && firewall-cmd --state >/dev/null 2>&1; then
  firewall-cmd -q --permanent --add-port=8080/tcp --add-port=8443/tcp --add-port=8443/udp
  firewall-cmd -q --reload
fi
"#;

/// 80 et 443 redirigés vers le Reverse proxy rootless ; recréée à chaque chargement.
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

const SERVICE_NFTABLES: &str = "[Unit]
Description=Redirection de 80 et 443 vers le reverse proxy delest
After=nftables.service firewalld.service

[Service]
Type=oneshot
RemainAfterExit=yes
ExecStart=/usr/sbin/nft -f /etc/delest/nftables.nft
ExecStop=/usr/sbin/nft delete table inet delest

[Install]
WantedBy=multi-user.target
";

/// Caddy écoute sur 8080/8443 ; ses redirections automatiques pointeraient vers :8443, d'où la redirection explicite.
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

pub fn dossier_unites(uid: &str) -> String {
    format!("/etc/containers/systemd/users/{uid}")
}

pub async fn uid(session: &Session) -> Result<String> {
    run(session, "id", &["-u", UTILISATEUR]).await.context("utilisateur delest absent : lancer `delest init` d'abord")
}

/// `systemctl` dans le gestionnaire systemd de l'Utilisateur delest.
pub async fn systemctl(session: &Session, args: &[&str]) -> Result<String> {
    run(session, "systemctl", &[&["--user", "-M", MACHINE], args].concat()).await
}

/// Commande lancée en tant qu'Utilisateur delest, dans son gestionnaire systemd (environnement rootless complet).
pub async fn en_delest(session: &Session, args: &[&str]) -> Result<String> {
    run(session, "systemd-run", &[&["-M", MACHINE, "--user", "--wait", "--pipe", "--quiet", "--"], args].concat()).await
}

/// Prépare l'Hôte après l'installation de Podman.
pub async fn preparer(session: &Session) -> Result<()> {
    run(session, "sh", &["-c", PREPARER]).await?;

    ecrire_si_different(session, "/etc/delest/nftables.nft", NFTABLES).await?;
    ecrire_si_different(session, "/etc/systemd/system/delest-nftables.service", SERVICE_NFTABLES).await?;
    let nft = "systemctl daemon-reload && systemctl enable -q delest-nftables.service && systemctl restart delest-nftables.service";
    run(session, "sh", &["-c", nft]).await?;

    let d = dossier_unites(&uid(session).await?);
    let conteneur = format!(
        "{EN_TETE}
[Unit]
Description=Reverse proxy delest (Caddy)

[Container]
ContainerName={CONTENEUR_PROXY}
Image={IMAGE_PROXY}
Network={CONTENEUR_PROXY}.network
PublishPort=8080:8080
PublishPort=8443:8443
PublishPort=8443:8443/udp
Volume={CONTENEUR_PROXY}-data.volume:/data
Volume={DOSSIER_PROXY}:/etc/caddy:ro
NoNewPrivileges=true

[Service]
Restart=always

[Install]
WantedBy=default.target
"
    );
    let fichiers = [
        (format!("{d}/{CONTENEUR_PROXY}.container"), conteneur),
        (format!("{d}/{CONTENEUR_PROXY}.network"), format!("{EN_TETE}\n[Network]\nNetworkName={CONTENEUR_PROXY}\n")),
        (format!("{d}/{CONTENEUR_PROXY}-data.volume"), format!("{EN_TETE}\n[Volume]\nVolumeName={CONTENEUR_PROXY}-data\n")),
        (format!("{DOSSIER_PROXY}/Caddyfile"), CADDYFILE.to_string()),
    ];
    let mut change = false;
    for (chemin, contenu) in &fichiers {
        change |= ecrire_si_different(session, chemin, contenu).await?;
    }
    // Télécharger avant de démarrer : un pull lent dépasserait le délai de démarrage de systemd.
    en_delest(session, &["podman", "pull", "--quiet", IMAGE_PROXY]).await?;
    systemctl(session, &["daemon-reload"]).await?;
    systemctl(session, &[if change { "restart" } else { "start" }, &format!("{CONTENEUR_PROXY}.service")]).await?;
    Ok(())
}
