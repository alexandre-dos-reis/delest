//! `plan` and `apply`: compares the generated files with a host's, then applies them, rolling back on failure.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, ensure};
use openssh::Session;

use crate::description::{self, Description, Unit};
use crate::host::{self, PROXY_CONTAINER, SITES_DIR};
use crate::podman::require_root;
use crate::ssh::{read, run, write};

/// systemd unit produced by Quadlet for a file.
fn service(file: &str) -> String {
    if let Some(n) = file.strip_suffix(".container") {
        format!("{n}.service")
    } else if let Some(n) = file.strip_suffix(".network") {
        format!("{n}-network.service")
    } else {
        format!("{}-volume.service", file.trim_end_matches(".volume"))
    }
}

fn services<'a>(files: impl IntoIterator<Item = &'a String>) -> Vec<String> {
    files.into_iter().map(|f| service(f)).collect()
}

/// `systemctl <verb> <services…>` for the delest user.
async fn systemctl_on(session: &Session, verb: &str, services: &[String]) -> Result<String> {
    let mut args = vec![verb];
    args.extend(services.iter().map(String::as_str));
    host::systemctl(session, &args).await
}

/// Shows what changes on the host; with `apply`, applies it.
pub async fn deploy(session: &Session, d: &Description, units: &[Unit], sites: Option<&Unit>, apply: bool) -> Result<()> {
    require_root(session).await?;
    let uid = host::uid(session).await?;
    let dir = host::units_dir(&uid);
    let p = &d.project;
    let header = description::header(p);

    // This project's files on the host, identified by their header (never hand-placed ones).
    let list = run(
        session,
        "sh",
        &["-c", r#"cd "$1" && for f in *; do [ -f "$f" ] && head -n1 "$f" | grep -qxF "$2" && echo "$f"; done; true"#, "sh", &dir, header.trim_end()],
    )
    .await?;
    let mut current = BTreeMap::new();
    for f in list.lines() {
        current.insert(f.to_string(), read(session, &format!("{dir}/{f}")).await?.unwrap_or_default());
    }
    let new: BTreeMap<String, String> = units.iter().map(|u| (u.file.clone(), u.content.clone())).collect();
    let changed: Vec<&String> = new.iter().filter(|(f, c)| current.get(*f) != Some(*c)).map(|(f, _)| f).collect();
    let removed: Vec<&String> = current.keys().filter(|f| !new.contains_key(*f)).collect();

    let sites_path = format!("{SITES_DIR}/{p}.caddy");
    let current_sites = read(session, &sites_path).await?;
    let new_sites = sites.map(|s| s.content.clone());
    let sites_change = current_sites != new_sites;
    if let Some(s) = &new_sites {
        let others = run(
            session,
            "sh",
            &["-c", r#"cd "$1" && for f in *.caddy; do [ "$f" != "$2" ] && [ -f "$f" ] && cat "$f"; done; true"#, "sh", SITES_DIR, &format!("{p}.caddy")],
        )
        .await?;
        let taken: BTreeSet<&str> = description::domains(&others).collect();
        for dom in description::domains(s) {
            ensure!(!taken.contains(dom), "domain \"{dom}\" already published by another project on this host");
        }
    }

    for f in &changed {
        println!("  {} {f}", if current.contains_key(*f) { "~" } else { "+" });
    }
    for f in &removed {
        println!("  - {f}");
    }
    if sites_change {
        println!("  ~ reverse proxy sites ({p}.caddy)");
    }
    if changed.is_empty() && removed.is_empty() && !sites_change {
        println!("  nothing to change");
        return Ok(());
    }
    if !apply {
        return Ok(());
    }

    if !changed.is_empty() || !removed.is_empty() {
        validate(session, &dir, &current, &new).await?;
        // Mounted directories: created by the delest user, which therefore owns them.
        let mut args = vec!["-c", r#"h=$(getent passwd delest | cut -d: -f6); cd /; for r; do runuser -u delest -- mkdir -p -- "$h/$r"; done"#, "sh"];
        let dirs = d.dirs();
        args.extend(dirs.iter().map(String::as_str));
        run(session, "sh", &args).await?;
        // Pull before stopping anything: a slow pull would exceed the start timeout.
        for (name, s) in &d.services {
            if changed.iter().any(|f| **f == format!("{p}-{name}.container")) {
                println!("  pulling {}", s.image);
                host::as_delest(session, &["podman", "pull", "--quiet", &s.image]).await?;
            }
        }

        if !removed.is_empty() {
            // A service already stopped or missing is not an error.
            let _ = systemctl_on(session, "stop", &services(removed.iter().copied())).await;
            let mut rm = vec!["-f", "--"];
            let paths: Vec<String> = removed.iter().map(|f| format!("{dir}/{f}")).collect();
            rm.extend(paths.iter().map(String::as_str));
            run(session, "rm", &rm).await?;
        }
        for f in &changed {
            write(session, &format!("{dir}/{f}"), &new[*f]).await?;
        }
        host::systemctl(session, &["daemon-reload"]).await?;
        let to_start = services(changed.iter().copied());
        if to_start.is_empty() {
            // Only removals: nothing to restart.
        } else if let Err(e) = systemctl_on(session, "restart", &to_start).await {
            logs(session, &to_start).await;
            restore(session, &dir, &current, &changed, &removed).await.context("rollback failed")?;
            return Err(e.context("start failed: the previous version was restored"));
        }
    }

    if sites_change {
        match &new_sites {
            Some(c) => write(session, &sites_path, c).await?,
            None => drop(run(session, "rm", &["-f", "--", &sites_path]).await?),
        }
        if let Err(e) = reload_proxy(session).await {
            match &current_sites {
                Some(c) => write(session, &sites_path, c).await?,
                None => drop(run(session, "rm", &["-f", "--", &sites_path]).await?),
            }
            return Err(e.context("the reverse proxy rejects the new sites: the previous ones were restored"));
        }
    }
    println!("  applied");
    Ok(())
}

/// Validates the full set of units the host would have with the Quadlet generator, in a temporary directory.
async fn validate(session: &Session, dir: &str, current: &BTreeMap<String, String>, new: &BTreeMap<String, String>) -> Result<()> {
    let tmp = run(session, "mktemp", &["-d"]).await?;
    let res = async {
        let mut args = vec!["-c", r#"cp -a "$1"/. "$2"/ && cd "$2" && shift 2 && rm -f -- "$@""#, "sh", dir, &tmp];
        args.extend(current.keys().map(String::as_str));
        run(session, "sh", &args).await?;
        for (f, c) in new {
            write(session, &format!("{tmp}/{f}"), c).await?;
        }
        let quadlet = format!("QUADLET_UNIT_DIRS={tmp}");
        run(session, "env", &[&quadlet, "/usr/libexec/podman/quadlet", "-user", "-dryrun"]).await.context("the Quadlet generator rejects the files")
    }
    .await;
    run(session, "rm", &["-rf", "--", &tmp]).await?;
    res.map(drop)
}

/// Puts the previous files back and restarts what was running.
async fn restore(session: &Session, dir: &str, current: &BTreeMap<String, String>, changed: &[&String], removed: &[&String]) -> Result<()> {
    let added: Vec<&String> = changed.iter().copied().filter(|f| !current.contains_key(*f)).collect();
    if !added.is_empty() {
        let _ = systemctl_on(session, "stop", &services(added.iter().copied())).await;
    }
    for f in changed.iter().chain(removed) {
        let path = format!("{dir}/{f}");
        match current.get(*f) {
            Some(c) => write(session, &path, c).await?,
            None => drop(run(session, "rm", &["-f", "--", &path]).await?),
        }
    }
    host::systemctl(session, &["daemon-reload"]).await?;
    let before = services(changed.iter().chain(removed).copied().filter(|f| current.contains_key(*f)));
    if !before.is_empty() {
        systemctl_on(session, "restart", &before).await?;
    }
    Ok(())
}

/// Log tail of the services that are not active.
async fn logs(session: &Session, services: &[String]) {
    for s in services {
        if host::systemctl(session, &["is-active", "--quiet", s]).await.is_ok() {
            continue;
        }
        let filter = format!("_SYSTEMD_USER_UNIT={s}");
        if let Ok(j) = run(session, "journalctl", &["--no-pager", "-q", "-n", "20", &filter]).await {
            eprintln!("--- {s} ---\n{j}");
        }
    }
}

async fn reload_proxy(session: &Session) -> Result<()> {
    host::as_delest(session, &["podman", "exec", PROXY_CONTAINER, "caddy", "reload", "--config", "/etc/caddy/Caddyfile", "--adapter", "caddyfile"])
        .await
        .map(drop)
        .context("cannot reload the reverse proxy (run `delest init` if it is missing)")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_names() {
        assert_eq!(service("p-app.container"), "p-app.service");
        assert_eq!(service("p-default.network"), "p-default-network.service");
        assert_eq!(service("p-db.volume"), "p-db-volume.service");
    }

    /// Real Fedora host (systemd, sshd) in a privileged container: init, apply, rollback, removal.
    /// Docker and network required, several minutes: `cargo test -- --ignored real_deployment --nocapture`
    #[tokio::test]
    #[ignore]
    async fn real_deployment() {
        use crate::ssh::{Address, builder, connect_with};
        use testcontainers::GenericBuildableImage;
        use testcontainers::core::IntoContainerPort;
        use testcontainers::runners::{AsyncBuilder, AsyncRunner};
        use testcontainers::ImageExt;

        let dir = tempfile::tempdir().unwrap();
        let key = dir.path().join("id_ed25519");
        let ok = std::process::Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-f"]).arg(&key).status().unwrap();
        assert!(ok.success());
        let pubkey = std::fs::read_to_string(key.with_extension("pub")).unwrap();
        let container = GenericBuildableImage::new("delest-test-fedora-systemd", "latest")
            .with_dockerfile_string(
                "FROM fedora:latest\n\
                 RUN dnf -y -q install systemd openssh-server && systemctl enable sshd\n\
                 # The Fedora image loses newuidmap's file capabilities; a real Fedora has them.\n\
                 RUN dnf -y -q reinstall shadow-utils\n\
                 COPY authorized_keys /root/.ssh/authorized_keys\n\
                 RUN chmod 700 /root/.ssh && chmod 600 /root/.ssh/authorized_keys\n\
                 # Outside Docker's overlay: Podman's rootless storage cannot stack on it.\n\
                 VOLUME [\"/home\", \"/var/lib/containers\"]\n\
                 CMD [\"/sbin/init\"]",
            )
            .with_data(pubkey, "./authorized_keys")
            .build_image()
            .await
            .unwrap()
            .with_exposed_port(22.tcp())
            .with_exposed_port(80.tcp())
            .with_privileged(true)
            .start()
            .await
            .unwrap();
        let ssh_port = container.get_host_port_ipv4(22).await.unwrap();
        let web_port = container.get_host_port_ipv4(80).await.unwrap();

        let addr = Address::parse(&format!("root@127.0.0.1:{ssh_port}")).unwrap();
        let mut session = None;
        for _ in 0..30 {
            let mut b = builder(&addr);
            b.keyfile(&key).user_known_hosts_file(dir.path().join("known_hosts")).config_file("/dev/null");
            if let Ok(s) = connect_with(&addr, b).await {
                session = Some(s);
                break;
            }
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
        }
        let s = session.expect("sshd unreachable");

        crate::podman::install(&s).await.unwrap();
        host::prepare(&s).await.unwrap();
        host::prepare(&s).await.unwrap(); // idempotent

        let deploy_yaml = async |yaml: &str| {
            let d = Description::parse(yaml).unwrap();
            let units = d.units(|_| None).unwrap();
            let sites = d.sites().unwrap();
            deploy(&s, &d, &units, sites.as_ref(), true).await
        };
        let web = |extra: &str| {
            format!(
                "project: t\nhosts: {{}}\nservices:\n  web:\n    image: docker.io/library/nginx:1.27-alpine\n    ports: [\"web.test:80/http\"]\n    volumes: [\"./html:/usr/share/nginx/html:ro\"]\n{extra}"
            )
        };
        // Without a healthcheck, the service is "started" before nginx listens: retry.
        let get = async || {
            for _ in 0..20 {
                let out = std::process::Command::new("curl")
                    .args(["-s", "-f", "-m", "5", "-H", "Host: web.test", &format!("http://127.0.0.1:{web_port}/")])
                    .output()
                    .unwrap();
                if out.status.success() {
                    return String::from_utf8_lossy(&out.stdout).to_string();
                }
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            }
            String::new()
        };

        deploy_yaml(&web("")).await.unwrap();
        let html = "/home/delest/t/html/index.html";
        run(&s, "sh", &["-c", &format!("echo hello > {html} && chown delest: {html}")]).await.unwrap();
        // 80 → nftables → 8080 → rootless Caddy → t-web:80 on the shared network.
        assert_eq!(get().await.trim(), "hello");
        deploy_yaml(&web("")).await.unwrap(); // nothing to change

        // A service that never becomes healthy: back to the previous version, which still answers.
        // (Without a healthcheck, a container that exits immediately passes as started: hence the warning.)
        let err = deploy_yaml(&web("    command: \"false\"\n    healthcheck: { test: \"true\", interval: 1s }\n")).await.unwrap_err();
        assert!(format!("{err:#}").contains("restored"), "{err:#}");
        assert_eq!(get().await.trim(), "hello");

        // Removal: units and sites deleted, service stopped.
        deploy_yaml("project: t\nhosts: {}\n").await.unwrap();
        let left = run(&s, "sh", &["-c", "ls /etc/containers/systemd/users/*/ /etc/delest/reverse-proxy/sites/"]).await.unwrap();
        assert!(!left.contains("t-web") && !left.contains("t.caddy"), "{left}");
        assert!(host::systemctl(&s, &["is-active", "--quiet", "t-web.service"]).await.is_err());
        s.close().await.unwrap();
    }
}
