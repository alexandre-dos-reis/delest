//! Connexion SSH vers un Hôte, via le `ssh` du système (voir docs/adr/0001).

use std::time::Duration;

use anyhow::{Context, Result, bail};
use openssh::{KnownHosts, Session, SessionBuilder, Stdio};
use tokio::io::AsyncWriteExt;

/// Destination SSH `[user@]host[:port]` ; ce qui manque est laissé à `~/.ssh/config` (port 22 par défaut).
#[derive(Debug, PartialEq)]
pub struct Adresse {
    pub user: Option<String>,
    pub host: String,
    pub port: Option<u16>,
}

impl Adresse {
    pub fn parse(s: &str) -> Result<Self> {
        let (user, rest) = match s.split_once('@') {
            Some((u, r)) => (Some(u), r),
            None => (None, s),
        };
        // shortcut: IPv6 refusée, à ajouter avec la syntaxe [v6]:port si besoin.
        if rest.contains('[') || rest.matches(':').count() > 1 {
            bail!("adresse « {s} » : IPv6 non supporté");
        }
        let (host, port) = match rest.split_once(':') {
            Some((h, p)) => {
                let port = p.parse::<u16>().ok().filter(|&p| p != 0);
                (h, Some(port.with_context(|| format!("adresse « {s} » : port invalide « {p} »"))?))
            }
            None => (rest, None),
        };
        if user == Some("") {
            bail!("adresse « {s} » : utilisateur vide");
        }
        if host.is_empty() {
            bail!("adresse « {s} » : nom d'hôte vide");
        }
        // Un nom commençant par '-' serait lu comme une option par ssh.
        if host.starts_with('-') || user.is_some_and(|u| u.starts_with('-')) {
            bail!("adresse « {s} » : ne peut pas commencer par « - »");
        }
        Ok(Self { user: user.map(String::from), host: host.to_string(), port })
    }
}

/// Options SSH d'une Adresse ; ce qui n'est pas fixé ici vient de `~/.ssh/config`.
pub(crate) fn builder(adresse: &Adresse) -> SessionBuilder {
    let mut b = SessionBuilder::default();
    b.known_hosts_check(KnownHosts::Add) // accept-new, explicite (ADR 0001)
        .connect_timeout(Duration::from_secs(10));
    if let Some(u) = &adresse.user {
        b.user(u.clone());
    }
    if let Some(p) = adresse.port {
        b.port(p);
    }
    b
}

/// Ouvre une Connexion ; la fermer avec `Session::close`.
pub async fn connect(adresse: &Adresse) -> Result<Session> {
    connect_with(adresse, builder(adresse)).await
}

pub(crate) async fn connect_with(adresse: &Adresse, b: SessionBuilder) -> Result<Session> {
    b.connect_mux(&adresse.host)
        .await
        .with_context(|| format!("connexion SSH à « {} » impossible", adresse.host))
}

/// Exécute une commande distante et renvoie son stdout ; erreur si le code de sortie est non nul.
pub async fn run(session: &Session, program: &str, args: &[&str]) -> Result<String> {
    let out = session.command(program).args(args).output().await?;
    if !out.status.success() {
        bail!(
            "`{program}` a échoué ({}) : {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8(out.stdout)?.trim().to_string())
}

/// Contenu d'un fichier distant, `None` s'il n'existe pas.
pub async fn lire(session: &Session, chemin: &str) -> Result<Option<String>> {
    let out = session.command("sh").args(["-c", r#"[ -f "$1" ] || exit 3; cat "$1""#, "sh", chemin]).output().await?;
    match out.status.code() {
        Some(0) => Ok(Some(String::from_utf8(out.stdout)?)),
        Some(3) => Ok(None),
        _ => bail!("lecture de {chemin} impossible : {}", String::from_utf8_lossy(&out.stderr).trim()),
    }
}

/// Écrit un fichier distant de façon atomique (fichier temporaire puis renommage).
pub async fn ecrire(session: &Session, chemin: &str, contenu: &str) -> Result<()> {
    let mut child = session
        .command("sh")
        .args(["-c", r#"umask 022 && cat > "$1.delest-tmp" && mv -f "$1.delest-tmp" "$1""#, "sh", chemin])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .await?;
    let mut stdin = child.stdin().take().context("stdin distant indisponible")?;
    stdin.write_all(contenu.as_bytes()).await?;
    stdin.shutdown().await?;
    drop(stdin);
    let out = child.wait_with_output().await?;
    if !out.status.success() {
        bail!("écriture de {chemin} impossible : {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

/// Écrit le fichier seulement s'il diffère ; renvoie `true` s'il a changé.
pub async fn ecrire_si_different(session: &Session, chemin: &str, contenu: &str) -> Result<bool> {
    if lire(session, chemin).await?.as_deref() == Some(contenu) {
        return Ok(false);
    }
    ecrire(session, chemin, contenu).await?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn a(user: Option<&str>, host: &str, port: Option<u16>) -> Adresse {
        Adresse { user: user.map(String::from), host: host.into(), port }
    }

    #[test]
    fn parse_ok() {
        assert_eq!(Adresse::parse("prod").unwrap(), a(None, "prod", None));
        assert_eq!(Adresse::parse("deploy@1.2.3.4").unwrap(), a(Some("deploy"), "1.2.3.4", None));
        assert_eq!(Adresse::parse("deploy@h.example:2222").unwrap(), a(Some("deploy"), "h.example", Some(2222)));
        assert_eq!(Adresse::parse("h:22").unwrap(), a(None, "h", Some(22)));
    }

    #[test]
    fn parse_err() {
        for s in ["", "@h", "u@", ":22", "h:", "h:0", "h:abc", "h:70000", "u@::1", "u@[::1]:22", "-oProxyCommand=x", "-l@h"] {
            assert!(Adresse::parse(s).is_err(), "{s} devrait être refusée");
        }
    }

    /// Connexion réelle vers un sshd Debian lancé par testcontainers (nécessite Docker).
    #[tokio::test]
    async fn connexion_reelle() {
        use testcontainers::core::{IntoContainerPort, WaitFor};
        use testcontainers::runners::{AsyncBuilder, AsyncRunner};
        use testcontainers::GenericBuildableImage;

        // Clé et known_hosts jetables : le test ne touche ni l'agent ni ~/.ssh de l'utilisateur.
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

        let addr = Adresse::parse(&format!("delest@127.0.0.1:{port}")).unwrap();
        let mut b = builder(&addr);
        b.keyfile(&key)
            .user_known_hosts_file(dir.path().join("known_hosts"))
            .config_file("/dev/null");
        let s = connect_with(&addr, b).await.unwrap();
        assert_eq!(run(&s, "id", &["-un"]).await.unwrap(), "delest");
        assert!(run(&s, "false", &[]).await.is_err());
        let f = "/tmp/delest-test";
        assert_eq!(lire(&s, f).await.unwrap(), None);
        assert!(ecrire_si_different(&s, f, "a 'b' $c\n").await.unwrap());
        assert!(!ecrire_si_different(&s, f, "a 'b' $c\n").await.unwrap());
        assert_eq!(lire(&s, f).await.unwrap().as_deref(), Some("a 'b' $c\n"));
        s.close().await.unwrap();
    }
}
