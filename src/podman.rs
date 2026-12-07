//! Installation de Podman sur un Hôte (voir docs/adr/0004).

use anyhow::{Result, bail};
use openssh::Session;

use crate::ssh::run;

pub const VERSION_MIN: (u32, u32, u32) = (6, 2, 1);

/// Vérifie que la Connexion est en root, puis installe ou met à jour Podman jusqu'à `VERSION_MIN`.
/// Renvoie la version installée.
pub async fn installer(session: &Session) -> Result<String> {
    exiger_root(session).await?;
    let avant = version(session).await;
    if let Some(v) = &avant
        && suffisante(v)
    {
        return Ok(v.clone());
    }

    // shortcut: seuls apt et dnf sont gérés ; ajouter zypper/pacman si un Hôte en a besoin.
    let action = if avant.is_some() { "mise à jour" } else { "installation" };
    if run(session, "sh", &["-c", "command -v apt-get"]).await.is_ok() {
        let apt = ["DEBIAN_FRONTEND=noninteractive", "apt-get", "-y", "-q"];
        run(session, "env", &[&apt[..], &["update"]].concat()).await?;
        let args: &[&str] = if avant.is_some() { &["install", "--only-upgrade", "podman"] } else { &["install", "podman"] };
        run(session, "env", &[&apt[..], args].concat()).await?;
    } else if run(session, "sh", &["-c", "command -v dnf"]).await.is_ok() {
        let verbe = if avant.is_some() { "upgrade" } else { "install" };
        run(session, "dnf", &["-y", "-q", verbe, "podman"]).await?;
    } else {
        bail!("{action} de Podman impossible : ni apt-get ni dnf sur l'hôte ; installez Podman {} ou plus récent", min());
    }

    match version(session).await {
        Some(v) if suffisante(&v) => Ok(v),
        Some(v) => bail!("la distribution de l'hôte fournit Podman {v}, delest exige {} ou plus récent", min()),
        None => bail!("Podman introuvable après {action}"),
    }
}

/// La Connexion doit être en root (ADR 0004).
pub async fn exiger_root(session: &Session) -> Result<()> {
    if run(session, "id", &["-u"]).await? != "0" {
        bail!("delest doit se connecter en root (utilisez root@<hôte>)");
    }
    Ok(())
}

async fn version(session: &Session) -> Option<String> {
    let sortie = run(session, "podman", &["--version"]).await.ok()?;
    Some(sortie.rsplit(' ').next()?.to_string())
}

/// `6.2.1`, `6.10.0-rc1` ou `6.3.0~dev` ; une version illisible est jugée insuffisante.
fn suffisante(v: &str) -> bool {
    let mut n = v.split('.').map(|p| p.split(|c: char| !c.is_ascii_digit()).next().and_then(|d| d.parse::<u32>().ok()));
    match (n.next().flatten(), n.next().flatten(), n.next().flatten()) {
        (Some(a), Some(b), Some(c)) => (a, b, c) >= VERSION_MIN,
        _ => false,
    }
}

fn min() -> String {
    let (a, b, c) = VERSION_MIN;
    format!("{a}.{b}.{c}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comparaison() {
        for v in ["6.2.1", "6.2.2", "6.10.0", "7.0.0", "6.3.0-rc1", "6.2.1~dev"] {
            assert!(suffisante(v), "{v}");
        }
        for v in ["6.2.0", "6.1.9", "5.4.2", "4.9.3", "", "6.2", "abc", "6.2.0-rc9"] {
            assert!(!suffisante(v), "{v}");
        }
    }

    /// Installation réelle sur un Fedora avec sshd (Docker et réseau requis, lent) :
    /// `cargo test -- --ignored installation_reelle`
    #[tokio::test]
    #[ignore]
    async fn installation_reelle() {
        use crate::ssh::{Adresse, builder, connect_with};
        use testcontainers::GenericBuildableImage;
        use testcontainers::core::{IntoContainerPort, WaitFor};
        use testcontainers::runners::{AsyncBuilder, AsyncRunner};

        let dir = tempfile::tempdir().unwrap();
        let key = dir.path().join("id_ed25519");
        let ok = std::process::Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-f"]).arg(&key).status().unwrap();
        assert!(ok.success());
        let pubkey = std::fs::read_to_string(key.with_extension("pub")).unwrap();
        let container = GenericBuildableImage::new("delest-test-fedora-sshd", "latest")
            .with_dockerfile_string(
                "FROM fedora:latest\n\
                 RUN dnf -y -q install openssh-server && ssh-keygen -A && useradd -m autre\n\
                 COPY authorized_keys /root/.ssh/authorized_keys\n\
                 COPY authorized_keys /home/autre/.ssh/authorized_keys\n\
                 RUN chown -R autre /home/autre/.ssh && chmod 700 /root/.ssh /home/autre/.ssh\n\
                 CMD [\"/usr/sbin/sshd\", \"-D\", \"-e\"]",
            )
            .with_data(pubkey, "./authorized_keys")
            .build_image()
            .await
            .unwrap()
            .with_exposed_port(22.tcp())
            .with_wait_for(WaitFor::message_on_stderr("Server listening"))
            .start()
            .await
            .unwrap();
        let port = container.get_host_port_ipv4(22).await.unwrap();
        let connecter = async |user: &str| {
            let addr = Adresse::parse(&format!("{user}@127.0.0.1:{port}")).unwrap();
            let mut b = builder(&addr);
            b.keyfile(&key).user_known_hosts_file(dir.path().join("known_hosts")).config_file("/dev/null");
            connect_with(&addr, b).await.unwrap()
        };

        let s = connecter("autre").await;
        assert!(format!("{:#}", installer(&s).await.unwrap_err()).contains("root"));
        s.close().await.unwrap();

        let s = connecter("root").await;
        let v = installer(&s).await.unwrap();
        assert!(suffisante(&v), "{v}");
        // Déjà à jour : rien n'est réinstallé.
        assert_eq!(installer(&s).await.unwrap(), v);
        s.close().await.unwrap();
    }
}
