//! SSH connection to a host, through the system's `ssh` (see docs/adr/0001).

use std::time::Duration;

use anyhow::{Context, Result, bail};
use openssh::{KnownHosts, Session, SessionBuilder, Stdio};
use tokio::io::AsyncWriteExt;

/// SSH destination `[user@]host[:port]`; whatever is missing is left to `~/.ssh/config` (port 22 by default).
#[derive(Debug, PartialEq)]
pub struct Address {
    pub user: Option<String>,
    pub host: String,
    pub port: Option<u16>,
}

impl Address {
    pub fn parse(s: &str) -> Result<Self> {
        let (user, rest) = match s.split_once('@') {
            Some((u, r)) => (Some(u), r),
            None => (None, s),
        };
        // shortcut: IPv6 rejected, add it with the [v6]:port syntax if needed.
        if rest.contains('[') || rest.matches(':').count() > 1 {
            bail!("address \"{s}\": IPv6 not supported");
        }
        let (host, port) = match rest.split_once(':') {
            Some((h, p)) => {
                let port = p.parse::<u16>().ok().filter(|&p| p != 0);
                (h, Some(port.with_context(|| format!("address \"{s}\": invalid port \"{p}\""))?))
            }
            None => (rest, None),
        };
        if user == Some("") {
            bail!("address \"{s}\": empty user");
        }
        if host.is_empty() {
            bail!("address \"{s}\": empty host name");
        }
        // A name starting with '-' would be read as an option by ssh.
        if host.starts_with('-') || user.is_some_and(|u| u.starts_with('-')) {
            bail!("address \"{s}\": cannot start with \"-\"");
        }
        Ok(Self { user: user.map(String::from), host: host.to_string(), port })
    }
}

/// SSH options for an address; whatever is not set here comes from `~/.ssh/config`.
pub(crate) fn builder(address: &Address) -> SessionBuilder {
    let mut b = SessionBuilder::default();
    b.known_hosts_check(KnownHosts::Add) // accept-new, explicit (ADR 0001)
        .connect_timeout(Duration::from_secs(10));
    if let Some(u) = &address.user {
        b.user(u.clone());
    }
    if let Some(p) = address.port {
        b.port(p);
    }
    b
}

/// Opens a connection; close it with `Session::close`.
pub async fn connect(address: &Address) -> Result<Session> {
    connect_with(address, builder(address)).await
}

pub(crate) async fn connect_with(address: &Address, b: SessionBuilder) -> Result<Session> {
    b.connect_mux(&address.host)
        .await
        .with_context(|| format!("cannot open SSH connection to \"{}\"", address.host))
}

/// Runs a remote command and returns its stdout; errors on a non-zero exit code.
pub async fn run(session: &Session, program: &str, args: &[&str]) -> Result<String> {
    let out = session.command(program).args(args).output().await?;
    if !out.status.success() {
        bail!(
            "`{program}` failed ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8(out.stdout)?.trim().to_string())
}

/// Content of a remote file, `None` if it does not exist.
pub async fn read(session: &Session, path: &str) -> Result<Option<String>> {
    let out = session.command("sh").args(["-c", r#"[ -f "$1" ] || exit 3; cat "$1""#, "sh", path]).output().await?;
    match out.status.code() {
        Some(0) => Ok(Some(String::from_utf8(out.stdout)?)),
        Some(3) => Ok(None),
        _ => bail!("cannot read {path}: {}", String::from_utf8_lossy(&out.stderr).trim()),
    }
}

/// Writes a remote file atomically (temporary file then rename).
pub async fn write(session: &Session, path: &str, content: &str) -> Result<()> {
    let mut child = session
        .command("sh")
        .args(["-c", r#"umask 022 && cat > "$1.delest-tmp" && mv -f "$1.delest-tmp" "$1""#, "sh", path])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .await?;
    let mut stdin = child.stdin().take().context("remote stdin unavailable")?;
    stdin.write_all(content.as_bytes()).await?;
    stdin.shutdown().await?;
    drop(stdin);
    let out = child.wait_with_output().await?;
    if !out.status.success() {
        bail!("cannot write {path}: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

/// Writes the file only if it differs; returns `true` if it changed.
pub async fn write_if_changed(session: &Session, path: &str, content: &str) -> Result<bool> {
    if read(session, path).await?.as_deref() == Some(content) {
        return Ok(false);
    }
    write(session, path, content).await?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(user: Option<&str>, host: &str, port: Option<u16>) -> Address {
        Address { user: user.map(String::from), host: host.into(), port }
    }

    #[test]
    fn parse_ok() {
        assert_eq!(Address::parse("prod").unwrap(), a(None, "prod", None));
        assert_eq!(Address::parse("deploy@1.2.3.4").unwrap(), a(Some("deploy"), "1.2.3.4", None));
        assert_eq!(Address::parse("deploy@h.example:2222").unwrap(), a(Some("deploy"), "h.example", Some(2222)));
        assert_eq!(Address::parse("h:22").unwrap(), a(None, "h", Some(22)));
    }

    #[test]
    fn parse_err() {
        for s in ["", "@h", "u@", ":22", "h:", "h:0", "h:abc", "h:70000", "u@::1", "u@[::1]:22", "-oProxyCommand=x", "-l@h"] {
            assert!(Address::parse(s).is_err(), "{s} should be rejected");
        }
    }

    /// Real connection to a Debian sshd started by testcontainers (requires Docker).
    #[tokio::test]
    async fn real_connection() {
        use testcontainers::core::{IntoContainerPort, WaitFor};
        use testcontainers::runners::{AsyncBuilder, AsyncRunner};
        use testcontainers::GenericBuildableImage;

        // Throwaway key and known_hosts: the test touches neither the agent nor the user's ~/.ssh.
        let dir = tempfile::tempdir().unwrap();
        let key = dir.path().join("id_ed25519");
        let ok = std::process::Command::new("ssh-keygen")
            .args(["-q", "-t", "ed25519", "-N", "", "-f"])
            .arg(&key)
            .status()
            .unwrap();
        assert!(ok.success());
        let pubkey = std::fs::read_to_string(key.with_extension("pub")).unwrap();

        let container = GenericBuildableImage::new("delest-test-sshd", "latest")
            .with_dockerfile_string(
                "FROM debian:trixie-slim\n\
                 RUN apt-get update && apt-get install -y --no-install-recommends openssh-server \
                     && rm -rf /var/lib/apt/lists/* && ssh-keygen -A && useradd -m delest\n\
                 COPY authorized_keys /home/delest/.ssh/authorized_keys\n\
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

        let addr = Address::parse(&format!("delest@127.0.0.1:{port}")).unwrap();
        let mut b = builder(&addr);
        b.keyfile(&key)
            .user_known_hosts_file(dir.path().join("known_hosts"))
            .config_file("/dev/null");
        let s = connect_with(&addr, b).await.unwrap();
        assert_eq!(run(&s, "id", &["-un"]).await.unwrap(), "delest");
        assert!(run(&s, "false", &[]).await.is_err());
        let f = "/tmp/delest-test";
        assert_eq!(read(&s, f).await.unwrap(), None);
        assert!(write_if_changed(&s, f, "a 'b' $c\n").await.unwrap());
        assert!(!write_if_changed(&s, f, "a 'b' $c\n").await.unwrap());
        assert_eq!(read(&s, f).await.unwrap().as_deref(), Some("a 'b' $c\n"));
        s.close().await.unwrap();
    }
}
