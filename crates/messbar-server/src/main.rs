use std::io::Write;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::{bail, Context};
use clap::{Parser, Subcommand};
use messbar_core::{AcquisitionConfig, CsvOptions, Recording};

/// Messbar – offene Messwerterfassung für den naturwissenschaftlichen Unterricht.
#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// Simuliertes Demo-Gerät anbieten (Unterricht ohne Hardware).
    #[arg(long, global = true)]
    demo: bool,

    /// Diagnose: Rohdaten der Geräteverbindung in diese Datei schreiben
    /// (zum Einschicken, wenn ein Gerät nicht wie erwartet funktioniert).
    #[arg(long, global = true, value_name = "DATEI")]
    trace: Option<PathBuf>,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Messstation starten und die Oberfläche im Browser öffnen (Standard).
    Serve {
        /// Adresse und Port. `0.0.0.0:8080` macht die Station im lokalen Netz erreichbar.
        #[arg(long, default_value = "127.0.0.1:8080")]
        listen: SocketAddr,
        /// Oberfläche aus diesem Ordner statt der eingebauten liefern.
        #[arg(long)]
        web: Option<PathBuf>,
        /// Ordner für gespeicherte Messungen und Kataloge (Standard: Datenordner des Benutzers).
        #[arg(long, value_name = "ORDNER")]
        daten: Option<PathBuf>,
        /// Name dieser Station im Verbund (Standard: Name des Rechners).
        #[arg(long, value_name = "NAME")]
        station: Option<String>,
        /// Port für andere Stationen; nur offen, solange die Station zu einem Verbund gehört.
        #[arg(long, value_name = "PORT", default_value_t = messbar_server::mesh::PORT)]
        verbund_port: u16,
        /// Den Verbund auch von anderen Rechnern im Netz aus verwalten lassen
        /// (für Stationen ohne Bildschirm, z. B. Raspberry Pi).
        #[arg(long)]
        fernverwaltung: bool,
        /// Code, den andere Geräte im Netz eingeben müssen, mindestens sechs
        /// Zeichen (Standard: bei jedem Start ein neuer).
        #[arg(long, value_name = "CODE", conflicts_with = "ohne_zugangscode")]
        zugangscode: Option<String>,
        /// Jeden im Netz ohne Code zulassen.
        #[arg(long)]
        ohne_zugangscode: bool,
        /// Keinen Browser öffnen.
        #[arg(long)]
        no_browser: bool,
    },
    /// Angeschlossene Geräte auflisten.
    List {
        /// Wartezeit für Funkgeräte in Sekunden.
        #[arg(long, default_value_t = 4.0)]
        timeout: f64,
    },
    /// Messen und als CSV ausgeben.
    Record {
        /// Geräte-ID aus `messbar list`.
        id: String,
        /// Messintervall in Millisekunden (Standard: vom Gerät empfohlen).
        #[arg(long)]
        period_ms: Option<u64>,
        /// Kanalnummern, z. B. `1,2` (Standard: Standardkanäle des Geräts).
        #[arg(long, value_delimiter = ',')]
        channels: Vec<u8>,
        /// Messdauer in Sekunden; ohne Angabe bis Strg+C.
        #[arg(long)]
        duration: Option<f64>,
        /// Datei für die CSV-Ausgabe (Standard: Standardausgabe).
        #[arg(long, short)]
        out: Option<PathBuf>,
        /// Deutsches CSV (Semikolon, Dezimalkomma).
        #[arg(long)]
        de: bool,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    use tracing_subscriber::prelude::*;
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| "info,messbar=info".into());
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::fmt::layer()
                .with_writer(std::io::stderr)
                .with_filter(filter),
        )
        .with(messbar_server::TraceLayer)
        .init();

    let cli = Cli::parse();
    if let Some(path) = &cli.trace {
        messbar_drivers::trace::start(Some(path))
            .with_context(|| format!("Diagnosedatei {} anlegen", path.display()))?;
        eprintln!(
            "Diagnose: Rohdaten werden in {} geschrieben.",
            path.display()
        );
    }
    let registry = messbar_drivers::default_registry(cli.demo);

    let result = run(cli.command, registry).await;
    if let Err(e) = &result {
        messbar_drivers::trace::note(&format!("Fehler: {e:#}"));
    }
    messbar_drivers::trace::stop();
    result
}

async fn run(command: Option<Command>, registry: messbar_core::Registry) -> anyhow::Result<()> {
    match command.unwrap_or(Command::Serve {
        listen: "127.0.0.1:8080".parse().unwrap(),
        web: None,
        daten: None,
        station: None,
        verbund_port: messbar_server::mesh::PORT,
        fernverwaltung: false,
        zugangscode: None,
        ohne_zugangscode: false,
        no_browser: false,
    }) {
        Command::Serve {
            listen,
            web,
            daten,
            station,
            verbund_port,
            fernverwaltung,
            zugangscode,
            ohne_zugangscode,
            no_browser,
        } => {
            let running = messbar_server::serve(
                registry,
                messbar_server::Options {
                    listen,
                    web_dir: web,
                    data_dir: daten,
                    remote_admin: fernverwaltung,
                    code: match zugangscode {
                        _ if ohne_zugangscode => messbar_server::Code::Off,
                        Some(c) => messbar_server::Code::Fixed(c),
                        None => messbar_server::Code::Random,
                    },
                    mesh: messbar_server::mesh::Options {
                        port: verbund_port,
                        name: station,
                        ..Default::default()
                    },
                },
            )
            .await?;
            let addr = running.addr;
            let url = if addr.ip().is_unspecified() {
                format!("http://localhost:{}", addr.port())
            } else {
                format!("http://{addr}")
            };
            eprintln!("Messbar läuft auf {url}  (Beenden mit Strg+C)");
            if !addr.ip().is_loopback() {
                for a in &running.addresses {
                    eprintln!("Für andere Geräte im Netz: {a}");
                }
                match &running.code {
                    Some(c) => eprintln!("Zugangscode für andere Geräte: {c}"),
                    None => eprintln!("Achtung: Jeder im Netz hat ohne Code Zugriff."),
                }
            }
            if !no_browser {
                let _ = open::that_detached(&url);
            }
            tokio::signal::ctrl_c().await?;
            // give the server a moment to close connections
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        Command::List { timeout } => {
            let list = registry
                .scan(Duration::from_secs_f64(timeout.clamp(0.0, 60.0)))
                .await;
            if list.is_empty() {
                eprintln!("Keine Geräte gefunden. Angesteckt bzw. eingeschaltet? Unter Linux: udev-Regel installiert?");
            }
            for d in list {
                let rssi = d.rssi.map(|r| format!("  {r} dBm")).unwrap_or_default();
                println!(
                    "{:<40}  {:<10}  {}{}",
                    d.id,
                    d.transport.to_string(),
                    d.name,
                    rssi
                );
            }
        }
        Command::Record {
            id,
            period_ms,
            channels,
            duration,
            out,
            de,
        } => {
            let mut dev = registry
                .open_id(&id, Duration::from_secs(4))
                .await
                .with_context(|| format!("Gerät {id} öffnen"))?;
            let info = dev.info().clone();
            eprintln!(
                "Verbunden: {} {} {}",
                info.name,
                info.model.unwrap_or_default(),
                info.serial.map(|s| format!("(SN {s})")).unwrap_or_default()
            );
            for c in dev.channels() {
                eprintln!(
                    "  Kanal {:>2}: {:<30} {}{}",
                    c.number,
                    c.label(),
                    if c.default_enabled { "[Standard]" } else { "" },
                    if c.exclusive_with.is_empty() {
                        String::new()
                    } else {
                        format!(" (nicht zusammen mit {:?})", c.exclusive_with)
                    }
                );
            }
            let config = AcquisitionConfig {
                period: period_ms.map(Duration::from_millis),
                channels,
            };
            let selected = dev.resolve_channels(&config)?;
            let infos: Vec<_> = dev
                .channels()
                .iter()
                .filter(|c| selected.contains(&c.number))
                .cloned()
                .collect();
            if infos.is_empty() {
                bail!("keine Kanäle ausgewählt");
            }
            let mut rec = Recording::new(infos.clone());
            let mut rx = dev.start(&config).await?;
            eprintln!("Messung läuft … (Strg+C beendet)");

            let deadline =
                duration.map(|s| tokio::time::Instant::now() + Duration::from_secs_f64(s));
            let sleep_until = async {
                match deadline {
                    Some(d) => tokio::time::sleep_until(d).await,
                    None => std::future::pending().await,
                }
            };
            tokio::pin!(sleep_until);
            let last = infos.last().map(|c| c.number);
            loop {
                tokio::select! {
                    s = rx.recv() => match s {
                        Some(s) => {
                            rec.push(s);
                            if Some(s.channel) == last {
                                let line: Vec<String> = infos
                                    .iter()
                                    .map(|c| rec.latest(c.number).map(|(_, v)| format!("{v:>10.4} {}", c.unit)).unwrap_or_default())
                                    .collect();
                                eprint!("\r t = {:>8.2} s  {}   ", s.time, line.join("   "));
                            }
                        }
                        None => break,
                    },
                    _ = &mut sleep_until => break,
                    _ = tokio::signal::ctrl_c() => break,
                }
            }
            eprintln!();
            dev.stop().await.ok();
            dev.close().await.ok();

            let opt = if de {
                CsvOptions::GERMAN
            } else {
                CsvOptions::INTERNATIONAL
            };
            match out {
                Some(path) => {
                    let f = std::fs::File::create(&path)
                        .with_context(|| format!("{}", path.display()))?;
                    rec.write_csv(std::io::BufWriter::new(f), opt)?;
                    eprintln!("{} Zeilen gespeichert in {}", rec.len(), path.display());
                }
                None => {
                    let stdout = std::io::stdout();
                    let mut lock = stdout.lock();
                    rec.write_csv(&mut lock, opt)?;
                    lock.flush()?;
                }
            }
        }
    }
    Ok(())
}
