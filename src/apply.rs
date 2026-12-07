//! `plan` et `apply` : compare les fichiers générés à ceux d'un Hôte, puis les applique, avec retour arrière en cas d'échec.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{Context, Result, ensure};
use openssh::Session;

use crate::description::{self, Description, Unite};
use crate::hote::{self, CONTENEUR_PROXY, DOSSIER_SITES};
use crate::podman::exiger_root;
use crate::ssh::{ecrire, lire, run};

/// Unité systemd produite par Quadlet pour un fichier.
fn service(fichier: &str) -> String {
    if let Some(n) = fichier.strip_suffix(".container") {
        format!("{n}.service")
    } else if let Some(n) = fichier.strip_suffix(".network") {
        format!("{n}-network.service")
    } else {
        format!("{}-volume.service", fichier.trim_end_matches(".volume"))
    }
}

fn services<'a>(fichiers: impl IntoIterator<Item = &'a String>) -> Vec<String> {
    fichiers.into_iter().map(|f| service(f)).collect()
}

/// `systemctl <verbe> <services…>` pour l'Utilisateur delest.
async fn systemctl_sur(session: &Session, verbe: &str, services: &[String]) -> Result<String> {
    let mut args = vec![verbe];
    args.extend(services.iter().map(String::as_str));
    hote::systemctl(session, &args).await
}

/// Affiche ce qui change sur l'Hôte ; avec `appliquer`, l'applique.
pub async fn deployer(session: &Session, d: &Description, unites: &[Unite], sites: Option<&Unite>, appliquer: bool) -> Result<()> {
    exiger_root(session).await?;
    let uid = hote::uid(session).await?;
    let dossier = hote::dossier_unites(&uid);
    let p = &d.project;
    let en_tete = description::en_tete(p);

    // Fichiers de ce Projet sur l'Hôte, repérés par leur en-tête (jamais ceux posés à la main).
    let liste = run(
        session,
        "sh",
        &["-c", r#"cd "$1" && for f in *; do [ -f "$f" ] && head -n1 "$f" | grep -qxF "$2" && echo "$f"; done; true"#, "sh", &dossier, en_tete.trim_end()],
    )
    .await?;
    let mut actuels = BTreeMap::new();
    for f in liste.lines() {
        actuels.insert(f.to_string(), lire(session, &format!("{dossier}/{f}")).await?.unwrap_or_default());
    }
    let nouveaux: BTreeMap<String, String> = unites.iter().map(|u| (u.fichier.clone(), u.contenu.clone())).collect();
    let changes: Vec<&String> = nouveaux.iter().filter(|(f, c)| actuels.get(*f) != Some(*c)).map(|(f, _)| f).collect();
    let retires: Vec<&String> = actuels.keys().filter(|f| !nouveaux.contains_key(*f)).collect();

    let chemin_sites = format!("{DOSSIER_SITES}/{p}.caddy");
    let sites_actuels = lire(session, &chemin_sites).await?;
    let sites_nouveaux = sites.map(|s| s.contenu.clone());
    let sites_changent = sites_actuels != sites_nouveaux;
    if let Some(s) = &sites_nouveaux {
        let autres = run(
            session,
            "sh",
            &["-c", r#"cd "$1" && for f in *.caddy; do [ "$f" != "$2" ] && [ -f "$f" ] && cat "$f"; done; true"#, "sh", DOSSIER_SITES, &format!("{p}.caddy")],
        )
        .await?;
        let pris: BTreeSet<&str> = description::domaines(&autres).collect();
        for dom in description::domaines(s) {
            ensure!(!pris.contains(dom), "domaine « {dom} » déjà publié par un autre projet sur cet hôte");
        }
    }

    for f in &changes {
        println!("  {} {f}", if actuels.contains_key(*f) { "~" } else { "+" });
    }
    for f in &retires {
        println!("  - {f}");
    }
    if sites_changent {
        println!("  ~ sites du reverse proxy ({p}.caddy)");
    }
    if changes.is_empty() && retires.is_empty() && !sites_changent {
        println!("  rien à changer");
        return Ok(());
    }
    if !appliquer {
        return Ok(());
    }

    if !changes.is_empty() || !retires.is_empty() {
        valider(session, &dossier, &actuels, &nouveaux).await?;
        // Dossiers montés : créés par l'Utilisateur delest, qui en est donc propriétaire.
        let mut args = vec!["-c", r#"h=$(getent passwd delest | cut -d: -f6); cd /; for r; do runuser -u delest -- mkdir -p -- "$h/$r"; done"#, "sh"];
        let dossiers = d.dossiers();
        args.extend(dossiers.iter().map(String::as_str));
        run(session, "sh", &args).await?;
        // Télécharger avant d'arrêter quoi que ce soit : un pull lent dépasserait le délai de démarrage.
        for (nom, s) in &d.services {
            if changes.iter().any(|f| **f == format!("{p}-{nom}.container")) {
                println!("  téléchargement de {}", s.image);
                hote::en_delest(session, &["podman", "pull", "--quiet", &s.image]).await?;
            }
        }

        if !retires.is_empty() {
            // Un service déjà arrêté ou absent n'est pas une erreur.
            let _ = systemctl_sur(session, "stop", &services(retires.iter().copied())).await;
            let mut rm = vec!["-f", "--"];
            let chemins: Vec<String> = retires.iter().map(|f| format!("{dossier}/{f}")).collect();
            rm.extend(chemins.iter().map(String::as_str));
            run(session, "rm", &rm).await?;
        }
        for f in &changes {
            ecrire(session, &format!("{dossier}/{f}"), &nouveaux[*f]).await?;
        }
        hote::systemctl(session, &["daemon-reload"]).await?;
        let a_demarrer = services(changes.iter().copied());
        if a_demarrer.is_empty() {
            // Seulement des retraits : rien à redémarrer.
        } else if let Err(e) = systemctl_sur(session, "restart", &a_demarrer).await {
            journaux(session, &a_demarrer).await;
            restaurer(session, &dossier, &actuels, &changes, &retires).await.context("échec du retour arrière")?;
            return Err(e.context("démarrage en échec : la version précédente a été restaurée"));
        }
    }

    if sites_changent {
        match &sites_nouveaux {
            Some(c) => ecrire(session, &chemin_sites, c).await?,
            None => drop(run(session, "rm", &["-f", "--", &chemin_sites]).await?),
        }
        if let Err(e) = recharger_proxy(session).await {
            match &sites_actuels {
                Some(c) => ecrire(session, &chemin_sites, c).await?,
                None => drop(run(session, "rm", &["-f", "--", &chemin_sites]).await?),
            }
            return Err(e.context("le reverse proxy refuse les nouveaux sites : les précédents ont été restaurés"));
        }
    }
    println!("  appliqué");
    Ok(())
}

/// Valide l'ensemble des Unités qu'aurait l'Hôte avec le générateur Quadlet, dans un dossier temporaire.
async fn valider(session: &Session, dossier: &str, actuels: &BTreeMap<String, String>, nouveaux: &BTreeMap<String, String>) -> Result<()> {
    let tmp = run(session, "mktemp", &["-d"]).await?;
    let res = async {
        let mut args = vec!["-c", r#"cp -a "$1"/. "$2"/ && cd "$2" && shift 2 && rm -f -- "$@""#, "sh", dossier, &tmp];
        args.extend(actuels.keys().map(String::as_str));
        run(session, "sh", &args).await?;
        for (f, c) in nouveaux {
            ecrire(session, &format!("{tmp}/{f}"), c).await?;
        }
        let quadlet = format!("QUADLET_UNIT_DIRS={tmp}");
        run(session, "env", &[&quadlet, "/usr/libexec/podman/quadlet", "-user", "-dryrun"]).await.context("le générateur Quadlet refuse les fichiers")
    }
    .await;
    run(session, "rm", &["-rf", "--", &tmp]).await?;
    res.map(drop)
}

/// Remet les fichiers d'avant et redémarre ce qui tournait.
async fn restaurer(session: &Session, dossier: &str, actuels: &BTreeMap<String, String>, changes: &[&String], retires: &[&String]) -> Result<()> {
    let ajoutes: Vec<&String> = changes.iter().copied().filter(|f| !actuels.contains_key(*f)).collect();
    if !ajoutes.is_empty() {
        let _ = systemctl_sur(session, "stop", &services(ajoutes.iter().copied())).await;
    }
    for f in changes.iter().chain(retires) {
        let chemin = format!("{dossier}/{f}");
        match actuels.get(*f) {
            Some(c) => ecrire(session, &chemin, c).await?,
            None => drop(run(session, "rm", &["-f", "--", &chemin]).await?),
        }
    }
    hote::systemctl(session, &["daemon-reload"]).await?;
    let avant = services(changes.iter().chain(retires).copied().filter(|f| actuels.contains_key(*f)));
    if !avant.is_empty() {
        systemctl_sur(session, "restart", &avant).await?;
    }
    Ok(())
}

/// Fin des journaux des services qui ne sont pas actifs.
async fn journaux(session: &Session, services: &[String]) {
    for s in services {
        if hote::systemctl(session, &["is-active", "--quiet", s]).await.is_ok() {
            continue;
        }
        let filtre = format!("_SYSTEMD_USER_UNIT={s}");
        if let Ok(j) = run(session, "journalctl", &["--no-pager", "-q", "-n", "20", &filtre]).await {
            eprintln!("--- {s} ---\n{j}");
        }
    }
}

async fn recharger_proxy(session: &Session) -> Result<()> {
    hote::en_delest(session, &["podman", "exec", CONTENEUR_PROXY, "caddy", "reload", "--config", "/etc/caddy/Caddyfile", "--adapter", "caddyfile"])
        .await
        .map(drop)
        .context("rechargement du reverse proxy impossible (lancer `delest init` s'il est absent)")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noms_de_service() {
        assert_eq!(service("p-app.container"), "p-app.service");
        assert_eq!(service("p-default.network"), "p-default-network.service");
        assert_eq!(service("p-db.volume"), "p-db-volume.service");
    }

    /// Hôte Fedora réel (systemd, sshd) dans un conteneur privilégié : init, apply, retour arrière, retrait.
    /// Docker et réseau requis, plusieurs minutes : `cargo test -- --ignored deploiement_reel --nocapture`
    #[tokio::test]
    #[ignore]
    async fn deploiement_reel() {
        use crate::ssh::{Adresse, builder, connect_with};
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
                 # L'image Fedora perd les file capabilities de newuidmap ; un vrai Fedora les a.\n\
                 RUN dnf -y -q reinstall shadow-utils\n\
                 COPY authorized_keys /root/.ssh/authorized_keys\n\
                 RUN chmod 700 /root/.ssh && chmod 600 /root/.ssh/authorized_keys\n\
                 # Hors de l'overlay de Docker : le stockage rootless de Podman ne peut pas s'y empiler.\n\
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
        let port_ssh = container.get_host_port_ipv4(22).await.unwrap();
        let port_web = container.get_host_port_ipv4(80).await.unwrap();

        let addr = Adresse::parse(&format!("root@127.0.0.1:{port_ssh}")).unwrap();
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
        let s = session.expect("sshd injoignable");

        crate::podman::installer(&s).await.unwrap();
        hote::preparer(&s).await.unwrap();
        hote::preparer(&s).await.unwrap(); // idempotent

        let deployer_yaml = async |yaml: &str| {
            let d = Description::parse(yaml).unwrap();
            let unites = d.unites(|_| None).unwrap();
            let sites = d.sites().unwrap();
            deployer(&s, &d, &unites, sites.as_ref(), true).await
        };
        let web = |extra: &str| {
            format!(
                "project: t\nhosts: {{}}\nservices:\n  web:\n    image: docker.io/library/nginx:1.27-alpine\n    ports: [\"web.test:80/http\"]\n    volumes: [\"./html:/usr/share/nginx/html:ro\"]\n{extra}"
            )
        };
        // Sans healthcheck, le service est « démarré » avant que nginx écoute : on réessaie.
        let get = async || {
            for _ in 0..20 {
                let out = std::process::Command::new("curl")
                    .args(["-s", "-f", "-m", "5", "-H", "Host: web.test", &format!("http://127.0.0.1:{port_web}/")])
                    .output()
                    .unwrap();
                if out.status.success() {
                    return String::from_utf8_lossy(&out.stdout).to_string();
                }
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
            }
            String::new()
        };

        deployer_yaml(&web("")).await.unwrap();
        let html = "/home/delest/t/html/index.html";
        run(&s, "sh", &["-c", &format!("echo bonjour > {html} && chown delest: {html}")]).await.unwrap();
        // 80 → nftables → 8080 → Caddy rootless → t-web:80 sur le réseau partagé.
        assert_eq!(get().await.trim(), "bonjour");
        deployer_yaml(&web("")).await.unwrap(); // rien à changer

        // Un service qui ne devient jamais sain : retour à la version précédente, qui répond toujours.
        // (Sans healthcheck, un conteneur qui s'arrête aussitôt passe pour démarré : d'où l'avertissement.)
        let err = deployer_yaml(&web("    command: \"false\"\n    healthcheck: { test: \"true\", interval: 1s }\n")).await.unwrap_err();
        assert!(format!("{err:#}").contains("restaurée"), "{err:#}");
        assert_eq!(get().await.trim(), "bonjour");

        // Retrait : Unités et sites supprimés, service arrêté.
        deployer_yaml("project: t\nhosts: {}\n").await.unwrap();
        let reste = run(&s, "sh", &["-c", "ls /etc/containers/systemd/users/*/ /etc/delest/reverse-proxy/sites/"]).await.unwrap();
        assert!(!reste.contains("t-web") && !reste.contains("t.caddy"), "{reste}");
        assert!(hote::systemctl(&s, &["is-active", "--quiet", "t-web.service"]).await.is_err());
        s.close().await.unwrap();
    }
}
