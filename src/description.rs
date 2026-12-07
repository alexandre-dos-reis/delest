//! Description `delest.yaml` et sa conversion en Unités Quadlet (voir docs/adr/0003).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::net::Ipv4Addr;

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
pub struct Hote {
    pub address: String,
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

/// Fichier généré (Unité Quadlet ou sites du Reverse proxy), à déposer sur un Hôte.
#[derive(Debug, PartialEq)]
pub struct Unite {
    pub fichier: String,
    pub contenu: String,
}

/// Première ligne de chaque fichier généré : `apply` ne touche qu'aux fichiers qui portent celle de son Projet.
pub fn en_tete(projet: &str) -> String {
    format!("# Généré par delest pour le projet {projet}, ne pas modifier.\n")
}

/// Domaines servis par un fichier de sites généré par `sites()`.
pub fn domaines(sites: &str) -> impl Iterator<Item = &str> {
    sites.lines().filter_map(|l| l.strip_suffix(" {")).map(|d| d.trim_start_matches("http://"))
}
const RESEAU_DEFAUT: &str = "default";
/// Réseau créé par `init`, partagé entre le Reverse proxy et les Services publiés sous un domaine.
const RESEAU_PROXY: &str = "delest-reverse-proxy";
/// Ports de l'Hôte où écoute le Reverse proxy (80 et 443 y sont redirigés).
const PORTS_PROXY: [u16; 2] = [8080, 8443];

/// Une entrée de `ports` : publiée sous un domaine via le Reverse proxy, ou sur un port de l'Hôte.
#[derive(Debug, PartialEq)]
enum Port<'a> {
    Web { domaine: &'a str, port: u16, https: bool },
    Hote(&'a str),
}

impl Description {
    pub fn parse(yaml: &str) -> Result<Self> {
        let d: Self = serde_saphyr::from_str(yaml).context("delest.yaml invalide")?;
        nom_valide("project", &d.project)?;
        ensure!(d.project != "delest", "project « delest » : nom réservé (reverse proxy)");
        for (nom, h) in &d.hosts {
            nom_valide("hôte", nom)?;
            Adresse::parse(&h.address).with_context(|| format!("hôte « {nom} »"))?;
        }
        let mut domaines = BTreeSet::new();
        for (nom, s) in &d.services {
            nom_valide("service", nom)?;
            for p in &s.ports {
                if let Port::Web { domaine, .. } = port(p).with_context(|| format!("service « {nom} »"))? {
                    ensure!(domaines.insert(domaine), "domaine « {domaine} » publié plusieurs fois");
                }
            }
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

    /// Dossiers relatifs montés par les Services, sous la forme `<projet>/<chemin>`.
    pub fn dossiers(&self) -> Vec<String> {
        let vols = self.services.values().flat_map(|s| &s.volumes);
        let rel = vols.filter_map(|v| v.split_once(':')?.0.strip_prefix("./"));
        rel.map(|r| format!("{}/{r}", self.project)).collect::<BTreeSet<_>>().into_iter().collect()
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
            let mut web = false;
            for p in &s.ports {
                match port(p)? {
                    Port::Hote(spec) => writeln!(c, "PublishPort={spec}")?,
                    Port::Web { .. } => web = true,
                }
            }
            for v in &s.volumes {
                let (src, dst) = v.split_once(':').with_context(|| format!("{} : volume « {v} » sans destination", ctx()))?;
                ensure!(dst.starts_with('/'), "{} : volume « {v} » : la destination doit être un chemin absolu", ctx());
                if let Some(rel) = src.strip_prefix("./") {
                    let ok = !rel.is_empty() && rel.split('/').all(|c| !c.is_empty() && c != "." && c != "..");
                    ensure!(ok, "{} : volume « {v} » : chemin relatif invalide", ctx());
                    // %h : dossier personnel de l'Utilisateur delest ; chaque Projet reste dans le sien.
                    writeln!(c, "Volume=%h/{p}/{}:{}", echapper(rel), echapper(dst))?;
                } else {
                    ensure!(
                        !src.starts_with('/'),
                        "{} : volume « {v} » : chemin absolu refusé, utiliser ./chemin (dossier du projet chez l'utilisateur delest)",
                        ctx()
                    );
                    ensure!(
                        self.volumes.contains_key(src),
                        "{} : volume « {src} » non déclaré sous `volumes:` (ou utiliser ./chemin)",
                        ctx()
                    );
                    writeln!(c, "Volume={p}-{src}.volume:{}", echapper(dst))?;
                }
            }
            let reseaux = s.networks.clone().unwrap_or_else(|| vec![RESEAU_DEFAUT.into()]);
            for r in &reseaux {
                ensure!(r == RESEAU_DEFAUT || self.networks.contains_key(r), "{} : réseau « {r} » non déclaré sous `networks:`", ctx());
                defaut_utilise |= r == RESEAU_DEFAUT;
                // Alias propre au réseau du Projet : le nom court ne fuit pas sur le réseau partagé.
                writeln!(c, "Network={p}-{r}.network:alias={nom}")?;
            }
            if web {
                writeln!(c, "Network={RESEAU_PROXY}.network")?;
            }
            c.push_str("NoNewPrivileges=true\n");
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

            let mut contenu = en_tete(p);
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
                contenu: format!("{}\n[Network]\nNetworkName={p}-{nom}\n", en_tete(p)),
            });
        }
        for nom in self.volumes.keys() {
            unites.push(Unite {
                fichier: format!("{p}-{nom}.volume"),
                contenu: format!("{}\n[Volume]\nVolumeName={p}-{nom}\n", en_tete(p)),
            });
        }
        Ok(unites)
    }

    /// Sites du Reverse proxy pour ce Projet (format Caddyfile), `None` si rien n'est publié sous un domaine.
    pub fn sites(&self) -> Result<Option<Unite>> {
        let p = &self.project;
        let mut contenu = en_tete(p);
        for (nom, s) in &self.services {
            for entree in &s.ports {
                if let Port::Web { domaine, port, https } = port(entree)? {
                    let schema = if https { "" } else { "http://" };
                    write!(contenu, "\n{schema}{domaine} {{\n\treverse_proxy {p}-{nom}:{port}\n}}\n")?;
                }
            }
        }
        Ok((contenu.len() > en_tete(p).len()).then(|| Unite { fichier: format!("{p}.caddy"), contenu }))
    }
}

/// `domaine:port[/http|/https]` (Reverse proxy) ou `[ip:]hôte:conteneur[/tcp|/udp]` (port de l'Hôte).
fn port(s: &str) -> Result<Port<'_>> {
    let (corps, proto) = match s.rsplit_once('/') {
        Some((c, p)) => (c, Some(p)),
        None => (s, None),
    };
    let parts: Vec<&str> = corps.split(':').collect();
    let num = |x: &str| x.parse::<u16>().ok().filter(|&n| n != 0).with_context(|| format!("port « {s} » : « {x} » n'est pas un port"));
    if parts[0].contains(|c: char| c.is_ascii_alphabetic()) {
        let [domaine, port] = parts[..] else { bail!("port « {s} » : écrire domaine:port[/http|/https]") };
        let ok = domaine.contains('.')
            && domaine.split('.').all(|l| {
                !l.is_empty() && !l.starts_with('-') && !l.ends_with('-') && l.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            });
        ensure!(ok, "port « {s} » : domaine « {domaine} » invalide (minuscules, chiffres, « - » et « . »)");
        let https = match proto {
            None | Some("https") => true,
            Some("http") => false,
            Some(x) => bail!("port « {s} » : protocole « {x} » inconnu (http ou https)"),
        };
        return Ok(Port::Web { domaine, port: num(port)?, https });
    }
    ensure!(matches!(proto, None | Some("tcp") | Some("udp")), "port « {s} » : protocole inconnu (tcp ou udp)");
    let (ip, hote, conteneur) = match parts[..] {
        [h, c] => (None, h, c),
        [i, h, c] => (Some(i), h, c),
        _ => bail!("port « {s} » : écrire [ip:]hôte:conteneur ou domaine:port"),
    };
    if let Some(ip) = ip {
        ensure!(ip.parse::<Ipv4Addr>().is_ok(), "port « {s} » : IP « {ip} » invalide");
    }
    let hote = num(hote)?;
    num(conteneur)?;
    ensure!(hote >= 1024, "port « {s} » : les ports de l'hôte sous 1024 sont refusés ; pour le web, publier domaine:port");
    ensure!(!PORTS_PROXY.contains(&hote), "port « {s} » : le port {hote} de l'hôte est réservé au Reverse proxy");
    Ok(Port::Hote(s))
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

    const EN_TETE: &str = "# Généré par delest pour le projet monapp, ne pas modifier.\n";

    const EXEMPLE: &str = r#"
project: monapp
hosts:
  prod-1: { address: root@203.0.113.10 }
volumes:
  app-db: {}
  cache:
services:
  app-db:
    image: docker.io/library/postgres:17
    volumes: ["app-db:/var/lib/postgresql/data", "./conf:/etc/conf:ro"]
    environment:
      POSTGRES_PASSWORD: ${DB_PASSWORD}
      PORT: 5432
      NOTE: "100% \"ok\" $$HOME"
  app:
    image: ghcr.io/moi/app:1.4.2
    command: sh -c 'echo $PORT' 
    ports: ["app.example.com:8000", "www.example.com:8000/https", "http.example.com:8001/http", "127.0.0.1:9000:9000/tcp"]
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
            "# Généré par delest pour le projet monapp, ne pas modifier.

[Unit]
Requires=monapp-app-db.service
After=monapp-app-db.service

[Container]
ContainerName=monapp-app
Image=ghcr.io/moi/app:1.4.2
Exec=sh -c 'echo $$PORT'
PublishPort=127.0.0.1:9000:9000/tcp
Network=monapp-default.network:alias=app
Network=delest-reverse-proxy.network
NoNewPrivileges=true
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
        assert!(db.contains("Volume=%h/monapp/conf:/etc/conf:ro\n"), "{db}");
        assert!(db.contains("Network=monapp-default.network:alias=app-db\nNoNewPrivileges=true\n"), "{db}");
        assert!(!db.contains("delest-reverse-proxy"), "{db}");
        assert!(!db.contains("[Unit]") && !db.contains("[Service]") && !db.contains("Notify"), "{db}");
        assert_eq!(u[2].contenu, format!("{EN_TETE}\n[Network]\nNetworkName=monapp-default\n"));
        assert_eq!(u[3].contenu, format!("{EN_TETE}\n[Volume]\nVolumeName=monapp-app-db\n"));
    }

    #[test]
    fn reseaux_declares() {
        let yaml = "project: p\nhosts: {}\nnetworks: { front: {} }\nservices:\n  a: { image: i, networks: [front] }\n  b: { image: i, networks: [] }\n";
        let u = unites(yaml).unwrap();
        assert!(u[0].contenu.contains("Network=p-front.network:alias=a\n"));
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
            ("services: { a: { image: i, volumes: [\"/srv:/d\"] } }", "chemin absolu refusé"),
            ("services: { a: { image: i, volumes: [\"./../x:/d\"] } }", "relatif invalide"),
            ("services: { a: { image: i, volumes: [\"./a//b:/d\"] } }", "relatif invalide"),
            ("services: { a: { image: i, volumes: [\"./:/d\"] } }", "relatif invalide"),
            ("services: { a: { image: i, ports: [\"80:80\"] } }", "sous 1024"),
            ("services: { a: { image: i, ports: [\"8443:443\"] } }", "Reverse proxy"),
            ("services: { a: { image: i, ports: [\"8000\"] } }", "écrire"),
            ("services: { a: { image: i, ports: [\"1.2.3:8000:80\"] } }", "IP"),
            ("services: { a: { image: i, ports: [\"a.fr:80/tcp\"] } }", "protocole"),
            ("services: { a: { image: i, ports: [\"App.fr:80\"] } }", "domaine"),
            ("services: { a: { image: i, ports: [\"localhost:80\"] } }", "domaine"),
            ("services: { a: { image: i, ports: [\"a.fr:80\"] }, b: { image: i, ports: [\"a.fr:81\"] } }", "plusieurs fois"),
            ("project: p\nhosts: { h: { address: x, mode: rootful } }\n", "unknown field `mode`"),
            ("services: { a: { image: i, volumes: [\"/d\"] } }", "sans destination"),
            ("services: { a: { image: i, networks: [x] } }", "non déclaré"),
            ("services: { a: { image: i, environment: { X: \"${NOPE}\" } } }", "NOPE"),
            ("services: { a: { image: i, environment: { X: \"${\" } } }", "sans"),
            ("services: { a: { image: i, environment: { 1X: v } } }", "invalide"),
            ("services: { a/b: { image: i } }", "service « a/b »"),
            ("networks: { default: {} }", "réservé"),
            ("project: delest\nhosts: {}\n", "réservé"),
        ] {
            let yaml = if yaml.starts_with("project") { yaml.to_string() } else { format!("{base}{yaml}") };
            let err = format!("{:#}", unites(&yaml).unwrap_err());
            assert!(err.contains(attendu), "{yaml}\n→ {err}");
        }
        let err = format!("{:#}", unites("project: p\nhosts: { h: { address: \"-x\" } }\n").unwrap_err());
        assert!(err.contains("hôte « h »"), "{err}");
    }

    #[test]
    fn sites() {
        let site = Description::parse(EXEMPLE).unwrap().sites().unwrap().unwrap();
        assert_eq!(site.fichier, "monapp.caddy");
        assert_eq!(
            site.contenu,
            format!(
                "{EN_TETE}\napp.example.com {{\n\treverse_proxy monapp-app:8000\n}}\n\
                 \nwww.example.com {{\n\treverse_proxy monapp-app:8000\n}}\n\
                 \nhttp://http.example.com {{\n\treverse_proxy monapp-app:8001\n}}\n"
            )
        );
        assert!(Description::parse("project: p\nhosts: {}\n").unwrap().sites().unwrap().is_none());
        assert_eq!(domaines(&site.contenu).collect::<Vec<_>>(), ["app.example.com", "www.example.com", "http.example.com"]);
    }

    #[test]
    fn dossiers() {
        assert_eq!(Description::parse(EXEMPLE).unwrap().dossiers(), ["monapp/conf"]);
    }

    #[test]
    fn exemples_valides() {
        let d = Description::parse(include_str!("../exemples/simple/delest.yaml")).unwrap();
        d.unites(|_| Some("x".into())).unwrap();
        assert!(d.sites().unwrap().is_some());
    }

    #[test]
    fn interpolation() {
        assert_eq!(interpoler("a${DB_PASSWORD}b$c$$d", env).unwrap(), "as3cr€tb$c$d");
        assert!(interpoler("${A-B}", env).is_err());
    }
}
