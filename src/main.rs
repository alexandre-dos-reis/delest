mod apply;
mod description;
mod hote;
mod podman;
mod ssh;

use std::path::PathBuf;

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(version, about = "Délestez vos déploiements.")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Prépare un hôte : Podman, utilisateur delest, reverse proxy et redirection de 80/443
    Init {
        /// [root@]host[:port] (port 22 ou celui de ~/.ssh/config par défaut)
        adresse: String,
    },
    /// Montre ce qu'apply changerait sur chaque hôte de ./delest.yaml, sans rien modifier
    Plan,
    /// Applique ./delest.yaml sur chaque hôte, avec retour arrière en cas d'échec
    Apply,
    /// Génère les fichiers Quadlet et les sites du reverse proxy de ./delest.yaml dans un dossier local
    Generate {
        /// Dossier de sortie (créé si besoin)
        dossier: PathBuf,
    },
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Init { adresse } => {
            let session = ssh::connect(&ssh::Adresse::parse(&adresse)?).await?;
            let host = ssh::run(&session, "hostname", &[]).await?;
            let res = async {
                let version = podman::installer(&session).await?;
                println!("{host} : Podman {version}");
                hote::preparer(&session).await?;
                println!("{host} : utilisateur delest, reverse proxy et redirection de 80/443 en place");
                anyhow::Ok(())
            }
            .await;
            session.close().await?;
            res?;
        }
        Command::Plan => deployer(false).await?,
        Command::Apply => deployer(true).await?,
        Command::Generate { dossier } => {
            let d = charger()?;
            std::fs::create_dir_all(&dossier)?;
            for u in d.unites(|v| std::env::var(v).ok())?.into_iter().chain(d.sites()?) {
                std::fs::write(dossier.join(&u.fichier), u.contenu)?;
                println!("{}", u.fichier);
            }
        }
    }
    Ok(())
}

fn charger() -> Result<description::Description> {
    let yaml = std::fs::read_to_string("delest.yaml").context("lecture de ./delest.yaml")?;
    let d = description::Description::parse(&yaml)?;
    for s in d.sans_healthcheck() {
        eprintln!("attention : le service « {s} » n'a pas de healthcheck");
    }
    Ok(d)
}

/// `plan` (sans rien modifier) ou `apply`, hôte par hôte.
async fn deployer(appliquer: bool) -> Result<()> {
    let d = charger()?;
    let unites = d.unites(|v| std::env::var(v).ok())?;
    let sites = d.sites()?;
    ensure!(!d.hosts.is_empty(), "aucun hôte dans delest.yaml");
    for (nom, h) in &d.hosts {
        println!("{nom} ({}) :", h.address);
        let session = ssh::connect(&ssh::Adresse::parse(&h.address)?).await?;
        let res = apply::deployer(&session, &d, &unites, sites.as_ref(), appliquer).await;
        session.close().await?;
        res.with_context(|| format!("hôte « {nom} »"))?;
    }
    Ok(())
}
