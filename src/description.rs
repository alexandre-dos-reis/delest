//! Description `delest.yaml` et sa conversion en Unités Quadlet (voir docs/adr/0003).

use std::collections::BTreeMap;
use std::fmt::Write;

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;

use crate::ssh::Adresse;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Description {
    pub project: String,
    pub hosts: BTreeMap<String, Hote>,
    #[serde(default)]
    pub services: BTreeMap<String, Service>,
    #[serde(default)]
    pub networks: BTreeMap<String, Option<Vide>>,
    #[serde(default)]
    pub volumes: BTreeMap<String, Option<Vide>>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
#[allow(dead_code)] // lus par `apply` (à venir)
pub struct Hote {
    pub address: String,
    pub mode: Mode,
}

#[derive(Debug, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Rootful,
    Rootless,
}

/// Réseau ou Volume sans option : `nom: {}` ou `nom:`.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Vide {}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Service {
    pub image: String,
    pub command: Option<String>,
    #[serde(default)]
    pub environment: BTreeMap<String, Scalaire>,
    #[serde(default)]
    pub ports: Vec<String>,
    #[serde(default)]
    pub volumes: Vec<String>,
    pub networks: Option<Vec<String>>,
    #[serde(default)]
    pub depends_on: Vec<String>,
    pub restart: Option<Restart>,
    pub healthcheck: Option<Healthcheck>,
}

/// Valeur d'environnement : `PORT: 8000` et `DEBUG: true` sont acceptés comme en Compose.
#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum Scalaire {
    Texte(String),
    Entier(i64),
    Booleen(bool),
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Restart {
    No,
    Always,
    OnFailure,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Healthcheck {
    pub test: String,
    pub interval: Option<String>,
    pub retries: Option<u32>,
    pub start_period: Option<String>,
}

/// Fichier Quadlet généré, à déposer sur un Hôte.
#[derive(Debug, PartialEq)]
pub struct Unite {
    pub fichier: String,
    pub contenu: String,
}

const EN_TETE: &str = "# Généré par delest à partir de delest.yaml, ne pas modifier.\n";
const RESEAU_DEFAUT: &str = "default";

impl Description {
    pub fn parse(yaml: &str) -> Result<Self> {
        let d: Self = serde_saphyr::from_str(yaml).context("delest.yaml invalide")?;
        nom_valide("project", &d.project)?;
        for (nom, h) in &d.hosts {
            nom_valide("hôte", nom)?;
            Adresse::parse(&h.address).with_context(|| format!("hôte « {nom} »"))?;
        }
        for nom in d.services.keys() {
            nom_valide("service", nom)?;
        }
        for nom in d.networks.keys() {
            nom_valide("réseau", nom)?;
            ensure!(nom != RESEAU_DEFAUT, "réseau « default » : nom réservé au réseau du projet");
        }
        for nom in d.volumes.keys() {
            nom_valide("volume", nom)?;
        }
        Ok(d)
    }

    /// Services sans `healthcheck`, à signaler à l'utilisateur.
    pub fn sans_healthcheck(&self) -> impl Iterator<Item = &str> {
        self.services.iter().filter(|(_, s)| s.healthcheck.is_none()).map(|(n, _)| n.as_str())
    }

    /// Génère les Unités ; `env` fournit les valeurs des `${VAR}`.
    pub fn unites(&self, env: impl Fn(&str) -> Option<String>) -> Result<Vec<Unite>> {
        let p = &self.project;
        let mut unites = Vec::new();
        let mut defaut_utilise = false;

        for (nom, s) in &self.services {
            let ctx = || format!("service « {nom} »");
            let mut unit = String::new();
            for dep in &s.depends_on {
                ensure!(self.services.contains_key(dep) && dep != nom, "{} : depends_on « {dep} » inconnu", ctx());
                writeln!(unit, "Requires={p}-{dep}.service\nAfter={p}-{dep}.service")?;
            }

            let mut c = format!("ContainerName={p}-{nom}\nImage={}\n", echapper(&s.image));
            if let Some(cmd) = &s.command {
                writeln!(c, "Exec={}", echapper(cmd))?;
            }
            for (cle, val) in &s.environment {
                ensure!(nom_variable(cle), "{} : variable d'environnement « {cle} » invalide", ctx());
                let val = match val {
                    Scalaire::Texte(t) => interpoler(t, &env).with_context(|| format!("{} : {cle}", ctx()))?,
                    Scalaire::Entier(n) => n.to_string(),
                    Scalaire::Booleen(b) => b.to_string(),
                };
                ensure!(!val.contains('\n'), "{} : {cle} contient un retour à la ligne", ctx());
                let val = echapper(&val).replace('\\', "\\\\").replace('"', "\\\"");
                writeln!(c, "Environment=\"{cle}={val}\"")?;
            }
            for port in &s.ports {
                writeln!(c, "PublishPort={}", echapper(port))?;
            }
            for v in &s.volumes {
                let (src, dst) = v.split_once(':').with_context(|| format!("{} : volume « {v} » sans destination", ctx()))?;
                ensure!(dst.starts_with('/'), "{} : volume « {v} » : la destination doit être un chemin absolu", ctx());
                if src.starts_with('/') {
                    writeln!(c, "Volume={}", echapper(v))?;
                } else {
                    ensure!(
                        self.volumes.contains_key(src),
                        "{} : volume « {src} » non déclaré sous `volumes:` (ou utiliser un chemin absolu)",
                        ctx()
                    );
                    writeln!(c, "Volume={p}-{src}.volume:{}", echapper(dst))?;
                }
            }
            let reseaux = s.networks.clone().unwrap_or_else(|| vec![RESEAU_DEFAUT.into()]);
            for r in &reseaux {
                ensure!(r == RESEAU_DEFAUT || self.networks.contains_key(r), "{} : réseau « {r} » non déclaré sous `networks:`", ctx());
                defaut_utilise |= r == RESEAU_DEFAUT;
                writeln!(c, "Network={p}-{r}.network")?;
            }
            if !reseaux.is_empty() {
                writeln!(c, "NetworkAlias={nom}")?;
            }
            if let Some(h) = &s.healthcheck {
                // `apply` attend l'état sain avant de considérer le démarrage réussi.
                writeln!(c, "Notify=healthy\nHealthCmd={}", echapper(&h.test))?;
                if let Some(i) = &h.interval {
                    writeln!(c, "HealthInterval={}", echapper(i))?;
                }
                if let Some(r) = h.retries {
                    writeln!(c, "HealthRetries={r}")?;
                }
                if let Some(sp) = &h.start_period {
                    writeln!(c, "HealthStartPeriod={}", echapper(sp))?;
                }
            }

            let mut contenu = EN_TETE.to_string();
            if !unit.is_empty() {
                write!(contenu, "\n[Unit]\n{unit}")?;
            }
            write!(contenu, "\n[Container]\n{c}")?;
            if let Some(r) = &s.restart {
                let r = match r {
                    Restart::No => "no",
                    Restart::Always => "always",
                    Restart::OnFailure => "on-failure",
                };
                write!(contenu, "\n[Service]\nRestart={r}\n")?;
            }
            contenu.push_str("\n[Install]\nWantedBy=default.target\n");
            unites.push(Unite { fichier: format!("{p}-{nom}.container"), contenu });
        }

        let defaut = defaut_utilise.then_some(RESEAU_DEFAUT);
        for nom in self.networks.keys().map(String::as_str).chain(defaut) {
            unites.push(Unite {
                fichier: format!("{p}-{nom}.network"),
                contenu: format!("{EN_TETE}\n[Network]\nNetworkName={p}-{nom}\n"),
            });
        }
        for nom in self.volumes.keys() {
            unites.push(Unite {
                fichier: format!("{p}-{nom}.volume"),
                contenu: format!("{EN_TETE}\n[Volume]\nVolumeName={p}-{nom}\n"),
            });
        }
        Ok(unites)
    }
}

/// Nom utilisable dans un nom de fichier, d'unité systemd et d'objet Podman.
fn nom_valide(quoi: &str, nom: &str) -> Result<()> {
    let ok = nom.starts_with(|c: char| c.is_ascii_alphanumeric())
        && nom.chars().all(|c| c.is_ascii_alphanumeric() || "_.-".contains(c));
    ensure!(ok, "{quoi} « {nom} » : seuls lettres, chiffres, « _ », « . » et « - » sont permis, en commençant par une lettre ou un chiffre");
    Ok(())
}

fn nom_variable(s: &str) -> bool {
    s.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Quadlet recopie les valeurs dans `ExecStart=`, où systemd interprète `%` (spécificateurs) et `$` (variables).
fn echapper(s: &str) -> String {
    s.replace('%', "%%").replace('$', "$$")
}

/// Remplace `${VAR}` par sa valeur et `$$` par `$` ; une variable absente est une erreur.
fn interpoler(s: &str, env: impl Fn(&str) -> Option<String>) -> Result<String> {
    let mut out = String::new();
    let mut reste = s;
    while let Some(i) = reste.find('$') {
        out.push_str(&reste[..i]);
        reste = &reste[i..];
        if let Some(r) = reste.strip_prefix("$$") {
            out.push('$');
            reste = r;
        } else if let Some(r) = reste.strip_prefix("${") {
            let fin = r.find('}').with_context(|| format!("« ${{ » sans « }} » dans « {s} »"))?;
            let var = &r[..fin];
            if !nom_variable(var) {
                bail!("nom de variable invalide « {var} »");
            }
            out.push_str(&env(var).with_context(|| format!("variable ${{{var}}} absente de l'environnement"))?);
            reste = &r[fin + 1..];
        } else {
            out.push('$');
            reste = &reste[1..];
        }
    }
    out.push_str(reste);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXEMPLE: &str = r#"
project: monapp
hosts:
  prod-1: { address: deploy@203.0.113.10, mode: rootful }
volumes:
  app-db: {}
  cache:
services:
  app-db:
    image: docker.io/library/postgres:17
    volumes: ["app-db:/var/lib/postgresql/data", "/srv/conf:/etc/conf:ro"]
    environment:
      POSTGRES_PASSWORD: ${DB_PASSWORD}
      PORT: 5432
      NOTE: "100% \"ok\" $$HOME"
  app:
    image: ghcr.io/moi/app:1.4.2
    command: sh -c 'echo $PORT' 
    ports: ["127.0.0.1:8000:8000"]
    depends_on: [app-db]
    restart: no
    healthcheck:
      test: curl -f http://localhost:8000/healthz
      interval: 5s
      retries: 3
      start_period: 30s
"#;

    fn env(v: &str) -> Option<String> {
        (v == "DB_PASSWORD").then(|| "s3cr€t".into())
    }

    fn unites(yaml: &str) -> Result<Vec<Unite>> {
        Description::parse(yaml)?.unites(env)
    }

    #[test]
    fn exemple_complet() {
        let u = unites(EXEMPLE).unwrap();
        let fichiers: Vec<_> = u.iter().map(|u| u.fichier.as_str()).collect();
        assert_eq!(
            fichiers,
            ["monapp-app.container", "monapp-app-db.container", "monapp-default.network", "monapp-app-db.volume", "monapp-cache.volume"]
        );
        assert_eq!(
            u[0].contenu,
            "# Généré par delest à partir de delest.yaml, ne pas modifier.

[Unit]
Requires=monapp-app-db.service
After=monapp-app-db.service

[Container]
ContainerName=monapp-app
Image=ghcr.io/moi/app:1.4.2
Exec=sh -c 'echo $$PORT'
PublishPort=127.0.0.1:8000:8000
Network=monapp-default.network
NetworkAlias=app
Notify=healthy
HealthCmd=curl -f http://localhost:8000/healthz
HealthInterval=5s
HealthRetries=3
HealthStartPeriod=30s

[Service]
Restart=no

[Install]
WantedBy=default.target
"
        );
        let db = &u[1].contenu;
        assert!(db.contains("Environment=\"POSTGRES_PASSWORD=s3cr€t\"\n"), "{db}");
        assert!(db.contains("Environment=\"PORT=5432\"\n"), "{db}");
        assert!(db.contains(r#"Environment="NOTE=100%% \"ok\" $$HOME""#), "{db}");
        assert!(db.contains("Volume=monapp-app-db.volume:/var/lib/postgresql/data\n"), "{db}");
        assert!(db.contains("Volume=/srv/conf:/etc/conf:ro\n"), "{db}");
        assert!(!db.contains("[Unit]") && !db.contains("[Service]") && !db.contains("Notify"), "{db}");
        assert_eq!(u[2].contenu, format!("{EN_TETE}\n[Network]\nNetworkName=monapp-default\n"));
        assert_eq!(u[3].contenu, format!("{EN_TETE}\n[Volume]\nVolumeName=monapp-app-db\n"));
    }

    #[test]
    fn reseaux_declares() {
        let yaml = "project: p\nhosts: {}\nnetworks: { front: {} }\nservices:\n  a: { image: i, networks: [front] }\n  b: { image: i, networks: [] }\n";
        let u = unites(yaml).unwrap();
        assert!(u[0].contenu.contains("Network=p-front.network\nNetworkAlias=a\n"));
        assert!(!u[1].contenu.contains("Network"));
        // Le réseau par défaut n'est généré que s'il sert.
        assert_eq!(u.iter().map(|u| u.fichier.as_str()).collect::<Vec<_>>(), ["p-a.container", "p-b.container", "p-front.network"]);
    }

    #[test]
    fn erreurs() {
        let base = "project: p\nhosts: {}\n";
        for (yaml, attendu) in [
            ("project: p\nhosts: {}\nfoo: 1\n", "invalide"),
            ("services: { a: { image: i, imagee: j } }", "invalide"),
            ("services: { a: { image: i, restart: unless-stopped } }", "invalide"),
            ("services: { a: { image: i, depends_on: [b] } }", "depends_on « b »"),
            ("services: { a: { image: i, depends_on: [a] } }", "depends_on « a »"),
            ("services: { a: { image: i, volumes: [\"data:/d\"] } }", "non déclaré"),
            ("services: { a: { image: i, volumes: [\"./data:/d\"] } }", "non déclaré"),
            ("services: { a: { image: i, volumes: [\"/d\"] } }", "sans destination"),
            ("services: { a: { image: i, networks: [x] } }", "non déclaré"),
            ("services: { a: { image: i, environment: { X: \"${NOPE}\" } } }", "NOPE"),
            ("services: { a: { image: i, environment: { X: \"${\" } } }", "sans"),
            ("services: { a: { image: i, environment: { 1X: v } } }", "invalide"),
            ("services: { a/b: { image: i } }", "service « a/b »"),
            ("networks: { default: {} }", "réservé"),
        ] {
            let yaml = if yaml.starts_with("project") { yaml.to_string() } else { format!("{base}{yaml}") };
            let err = format!("{:#}", unites(&yaml).unwrap_err());
            assert!(err.contains(attendu), "{yaml}\n→ {err}");
        }
        let err = format!("{:#}", unites("project: p\nhosts: { h: { address: \"-x\", mode: rootful } }\n").unwrap_err());
        assert!(err.contains("hôte « h »"), "{err}");
    }

    #[test]
    fn interpolation() {
        assert_eq!(interpoler("a${DB_PASSWORD}b$c$$d", env).unwrap(), "as3cr€tb$c$d");
        assert!(interpoler("${A-B}", env).is_err());
    }
}
