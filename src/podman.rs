//! Podman installation on a host (see docs/adr/0004).

use anyhow::{Result, bail};
use openssh::Session;

use crate::ssh::run;

pub const MIN_VERSION: (u32, u32, u32) = (6, 2, 1);

/// Checks that the connection is root, then installs or upgrades Podman up to `MIN_VERSION`.
/// Returns the installed version.
pub async fn install(session: &Session) -> Result<String> {
    require_root(session).await?;
    let before = version(session).await;
    if let Some(v) = &before
        && is_sufficient(v)
    {
        return Ok(v.clone());
    }

    // shortcut: only apt and dnf are supported; add zypper/pacman if a host needs it.
    let action = if before.is_some() { "upgrade" } else { "installation" };
    if run(session, "sh", &["-c", "command -v apt-get"]).await.is_ok() {
        let apt = ["DEBIAN_FRONTEND=noninteractive", "apt-get", "-y", "-q"];
        run(session, "env", &[&apt[..], &["update"]].concat()).await?;
        let args: &[&str] = if before.is_some() { &["install", "--only-upgrade", "podman"] } else { &["install", "podman"] };
        run(session, "env", &[&apt[..], args].concat()).await?;
    } else if run(session, "sh", &["-c", "command -v dnf"]).await.is_ok() {
        let verb = if before.is_some() { "upgrade" } else { "install" };
        run(session, "dnf", &["-y", "-q", verb, "podman"]).await?;
    } else {
        bail!("Podman {action} impossible: neither apt-get nor dnf on the host; install Podman {} or later", min());
    }

    match version(session).await {
        Some(v) if is_sufficient(&v) => Ok(v),
        Some(v) => bail!("the host's distribution provides Podman {v}, delest requires {} or later", min()),
        None => bail!("Podman not found after {action}"),
    }
}

/// The connection must be root (ADR 0004).
pub async fn require_root(session: &Session) -> Result<()> {
    if run(session, "id", &["-u"]).await? != "0" {
        bail!("delest must connect as root (use root@<host>)");
    }
    Ok(())
}

async fn version(session: &Session) -> Option<String> {
    let out = run(session, "podman", &["--version"]).await.ok()?;
    Some(out.rsplit(' ').next()?.to_string())
}

/// `6.2.1`, `6.10.0-rc1` or `6.3.0~dev`; an unreadable version is deemed insufficient.
fn is_sufficient(v: &str) -> bool {
    let mut n = v.split('.').map(|p| p.split(|c: char| !c.is_ascii_digit()).next().and_then(|d| d.parse::<u32>().ok()));
    match (n.next().flatten(), n.next().flatten(), n.next().flatten()) {
        (Some(a), Some(b), Some(c)) => (a, b, c) >= MIN_VERSION,
        _ => false,
    }
}

fn min() -> String {
    let (a, b, c) = MIN_VERSION;
    format!("{a}.{b}.{c}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_comparison() {
        for v in ["6.2.1", "6.2.2", "6.10.0", "7.0.0", "6.3.0-rc1", "6.2.1~dev"] {
            assert!(is_sufficient(v), "{v}");
        }
        for v in ["6.2.0", "6.1.9", "5.4.2", "4.9.3", "", "6.2", "abc", "6.2.0-rc9"] {
            assert!(!is_sufficient(v), "{v}");
        }
    }

    /// Real installation on a Fedora with sshd (Docker and network required, slow):
    /// `cargo test -- --ignored real_install`
    #[tokio::test]
    #[ignore]
    async fn real_install() {
        use crate::ssh::{Address, builder, connect_with};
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
                 RUN dnf -y -q install openssh-server && ssh-keygen -A && useradd -m other\n\
                 COPY authorized_keys /root/.ssh/authorized_keys\n\
                 COPY authorized_keys /home/other/.ssh/authorized_keys\n\
                 RUN chown -R other /home/other/.ssh && chmod 700 /root/.ssh /home/other/.ssh\n\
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
        let connect = async |user: &str| {
            let addr = Address::parse(&format!("{user}@127.0.0.1:{port}")).unwrap();
            let mut b = builder(&addr);
            b.keyfile(&key).user_known_hosts_file(dir.path().join("known_hosts")).config_file("/dev/null");
            connect_with(&addr, b).await.unwrap()
        };

        let s = connect("other").await;
        assert!(format!("{:#}", install(&s).await.unwrap_err()).contains("root"));
        s.close().await.unwrap();

        let s = connect("root").await;
        let v = install(&s).await.unwrap();
        assert!(is_sufficient(&v), "{v}");
        // Already up to date: nothing is reinstalled.
        assert_eq!(install(&s).await.unwrap(), v);
        s.close().await.unwrap();
    }
}
