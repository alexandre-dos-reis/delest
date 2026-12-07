mod ssh;

use anyhow::Result;
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(version, about = "Délestez vos déploiements.")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Vérifie la connexion SSH à un hôte
    Init {
        /// [user@]host[:port] (port 22 ou celui de ~/.ssh/config par défaut)
        adresse: String,
    },
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Init { adresse } => {
            let session = ssh::connect(&ssh::Adresse::parse(&adresse)?).await?;
            let user = ssh::run(&session, "id", &["-un"]).await?;
            let host = ssh::run(&session, "hostname", &[]).await?;
            session.close().await?;
            println!("connecté à {user}@{host}");
        }
    }
    Ok(())
}
