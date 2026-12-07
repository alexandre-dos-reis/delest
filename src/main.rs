mod description;
mod podman;
mod ssh;

use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(version, about = "Délestez vos déploiements.")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Prépare un hôte : connexion en root, installation ou mise à jour de Podman
    Init {
        /// [root@]host[:port] (port 22 ou celui de ~/.ssh/config par défaut)
        adresse: String,
    },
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
            let version = podman::installer(&session).await;
            session.close().await?;
            println!("{host} : Podman {}", version?);
        }
        Command::Generate { dossier } => {
            let yaml = std::fs::read_to_string("delest.yaml").context("lecture de ./delest.yaml")?;
            let d = description::Description::parse(&yaml)?;
            for s in d.sans_healthcheck() {
                eprintln!("attention : le service « {s} » n'a pas de healthcheck");
            }
            std::fs::create_dir_all(&dossier)?;
            for u in d.unites(|v| std::env::var(v).ok())?.into_iter().chain(d.sites()?) {
                std::fs::write(dossier.join(&u.fichier), u.contenu)?;
                println!("{}", u.fichier);
            }
        }
    }
    Ok(())
}
