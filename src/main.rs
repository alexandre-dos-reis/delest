mod apply;
mod description;
mod host;
mod podman;
mod ssh;

use std::path::PathBuf;

use anyhow::{Context, Result, ensure};
use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(version, about = "Offload your deployments.")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Prepare a host: Podman, delest user, reverse proxy and 80/443 redirection
    Init {
        /// [root@]host[:port] (port 22 or the one from ~/.ssh/config by default)
        address: String,
    },
    /// Show what apply would change on each host of ./delest.yaml, without modifying anything
    Plan,
    /// Apply ./delest.yaml to each host, rolling back on failure
    Apply,
    /// Generate the Quadlet files and reverse proxy sites of ./delest.yaml into a local directory
    Generate {
        /// Output directory (created if needed)
        dir: PathBuf,
    },
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Init { address } => {
            let session = ssh::connect(&ssh::Address::parse(&address)?).await?;
            let hostname = ssh::run(&session, "hostname", &[]).await?;
            let res = async {
                let version = podman::install(&session).await?;
                println!("{hostname}: Podman {version}");
                host::prepare(&session).await?;
                println!("{hostname}: delest user, reverse proxy and 80/443 redirection in place");
                anyhow::Ok(())
            }
            .await;
            session.close().await?;
            res?;
        }
        Command::Plan => deploy(false).await?,
        Command::Apply => deploy(true).await?,
        Command::Generate { dir } => {
            let d = load()?;
            std::fs::create_dir_all(&dir)?;
            for u in d.units(|v| std::env::var(v).ok())?.into_iter().chain(d.sites()?) {
                std::fs::write(dir.join(&u.file), u.content)?;
                println!("{}", u.file);
            }
        }
    }
    Ok(())
}

fn load() -> Result<description::Description> {
    let yaml = std::fs::read_to_string("delest.yaml").context("reading ./delest.yaml")?;
    let d = description::Description::parse(&yaml)?;
    for s in d.without_healthcheck() {
        eprintln!("warning: service \"{s}\" has no healthcheck");
    }
    Ok(d)
}

/// `plan` (without modifying anything) or `apply`, host by host.
async fn deploy(apply: bool) -> Result<()> {
    let d = load()?;
    let units = d.units(|v| std::env::var(v).ok())?;
    let sites = d.sites()?;
    ensure!(!d.hosts.is_empty(), "no host in delest.yaml");
    for (name, h) in &d.hosts {
        println!("{name} ({}):", h.address);
        let session = ssh::connect(&ssh::Address::parse(&h.address)?).await?;
        let res = apply::deploy(&session, &d, &units, sites.as_ref(), apply).await;
        session.close().await?;
        res.with_context(|| format!("host \"{name}\""))?;
    }
    Ok(())
}
