use std::path::PathBuf;
use std::process::ExitCode;

use anyhow::{bail, Context, Result};
use clap::{Args, Parser, Subcommand};
use prism_cli::{api, backup, inspect, keys, scan, seal::KdfParams};

#[derive(Parser)]
#[command(name = "prism-cli", version, about = "Back up, restore and inspect a Prism worker")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Passphrase-sealed backups of the database, master key and artwork.
    #[command(subcommand)]
    Backup(BackupCmd),
    /// Escrow for the worker's master key (KEK).
    #[command(subcommand)]
    Keys(KeysCmd),
    /// Look inside a worker's database.
    #[command(subcommand)]
    Db(DbCmd),
    /// Show what the worker would make of a folder, without a worker. Never writes to it.
    Scan(ScanArgs),
    /// Worker status and job counts (needs a running worker).
    Status(ApiArgs),
    /// Recent background jobs (needs a running worker).
    Jobs(ApiArgs),
    /// Rescan every source, or one (needs a running worker).
    Rescan {
        #[command(flatten)]
        api: ApiArgs,
        /// Only this source (id or name).
        #[arg(long)]
        source: Option<String>,
    },
}

#[derive(Args)]
struct Target {
    /// The worker's data folder.
    #[arg(long, env = "PRISM_DATA_DIR", default_value = ".prism-data")]
    data_dir: PathBuf,
    /// An external PostgreSQL instead of the embedded one.
    #[arg(long, env = "DATABASE_URL")]
    database_url: Option<String>,
}

#[derive(Args)]
struct Secret {
    /// Read the passphrase from this file's first line.
    #[arg(long)]
    passphrase_file: Option<PathBuf>,
    /// Use cheap key derivation (tests only).
    #[arg(long, hide = true)]
    fast_kdf: bool,
}

#[derive(Subcommand)]
enum BackupCmd {
    /// Write a sealed backup. Works while the worker runs.
    Create {
        #[command(flatten)]
        target: Target,
        #[arg(long, env = "PRISM_MASTER_KEY_HEX", hide_env_values = true)]
        master_key_hex: Option<String>,
        /// Where to write the backup (.prismbak).
        #[arg(long, short)]
        out: PathBuf,
        /// Leave out artwork, pictures and trickplay.
        #[arg(long)]
        no_artifacts: bool,
        #[command(flatten)]
        secret: Secret,
    },
    /// Decrypt a backup and check every file in it.
    Verify {
        backup: PathBuf,
        #[command(flatten)]
        secret: Secret,
    },
    /// Restore into a new, empty data folder (and an empty database).
    Restore {
        backup: PathBuf,
        #[command(flatten)]
        target: Target,
        #[command(flatten)]
        secret: Secret,
    },
}

#[derive(Subcommand)]
enum KeysCmd {
    /// Seal the master key with a passphrase.
    Export {
        #[arg(long, env = "PRISM_DATA_DIR", default_value = ".prism-data")]
        data_dir: PathBuf,
        #[arg(long, env = "PRISM_MASTER_KEY_HEX", hide_env_values = true)]
        master_key_hex: Option<String>,
        #[arg(long, short)]
        out: PathBuf,
        #[command(flatten)]
        secret: Secret,
    },
    /// Write an escrowed key into a data folder.
    Import {
        file: PathBuf,
        #[arg(long, env = "PRISM_DATA_DIR", default_value = ".prism-data")]
        data_dir: PathBuf,
        /// Replace a different key that's already there.
        #[arg(long)]
        force: bool,
        #[command(flatten)]
        secret: Secret,
    },
    /// Print the master key's fingerprint.
    Show {
        #[arg(long, env = "PRISM_DATA_DIR", default_value = ".prism-data")]
        data_dir: PathBuf,
        #[arg(long, env = "PRISM_MASTER_KEY_HEX", hide_env_values = true)]
        master_key_hex: Option<String>,
    },
}

#[derive(Subcommand)]
enum DbCmd {
    /// Migrations applied and rows per table.
    Inspect {
        #[command(flatten)]
        target: Target,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Args)]
struct ScanArgs {
    /// Required: this command only works offline.
    #[arg(long, required = true)]
    offline: bool,
    dir: PathBuf,
    /// Treat the folder as this library type (movies, tv, music, audiobooks, podcasts, ebooks).
    #[arg(long)]
    content_type: Option<String>,
    /// Names only: don't open files for tags or ebook metadata.
    #[arg(long)]
    names_only: bool,
    #[arg(long)]
    json: bool,
}

#[derive(Args)]
struct ApiArgs {
    #[arg(long, env = "PRISM_URL", default_value = "http://127.0.0.1:8420")]
    url: String,
    #[arg(long, env = "PRISM_TOKEN", hide_env_values = true)]
    token: Option<String>,
    #[arg(long, env = "PRISM_USERNAME")]
    username: Option<String>,
    #[arg(long, env = "PRISM_PASSWORD", hide_env_values = true)]
    password: Option<String>,
}

impl Secret {
    fn kdf(&self) -> KdfParams {
        if self.fast_kdf {
            KdfParams::fast()
        } else {
            KdfParams::default()
        }
    }
    fn read(&self, confirm: bool) -> Result<String> {
        if let Some(f) = &self.passphrase_file {
            let s = std::fs::read_to_string(f)
                .with_context(|| format!("couldn't read {}", f.display()))?;
            return Ok(s.lines().next().unwrap_or("").to_string());
        }
        if let Ok(p) = std::env::var("PRISM_PASSPHRASE") {
            return Ok(p);
        }
        let p = rpassword::prompt_password("Passphrase: ")?;
        if confirm && rpassword::prompt_password("Again: ")? != p {
            bail!("the passphrases don't match");
        }
        Ok(p)
    }
}

#[tokio::main]
async fn main() -> ExitCode {
    match run(Cli::parse()).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(cli: Cli) -> Result<()> {
    match cli.cmd {
        Cmd::Backup(BackupCmd::Create {
            target,
            master_key_hex,
            out,
            no_artifacts,
            secret,
        }) => {
            let pass = secret.read(true)?;
            let r = backup::create(backup::CreateOptions {
                data_dir: &target.data_dir,
                database_url: target.database_url.as_deref(),
                master_key_hex: master_key_hex.as_deref(),
                out: &out,
                passphrase: &pass,
                artifacts: !no_artifacts,
                kdf: secret.kdf(),
            })
            .await?;
            println!("Wrote {} ({})", out.display(), human(r.bytes));
            println!("  worker   {}", r.manifest.worker_name.as_deref().unwrap_or("-"));
            println!("  database {} ({} files)", r.manifest.database, r.manifest.entries.len());
            println!("  key      {}", r.manifest.kek_fingerprint);
            println!("Keep the passphrase somewhere safe: without it the backup can't be opened.");
        }
        Cmd::Backup(BackupCmd::Verify { backup: path, secret }) => {
            let r = backup::verify(&path, &secret.read(false)?)?;
            let m = &r.manifest;
            println!("OK: {} files match, database dump has {} entries", m.entries.len(), r.dump_entries);
            println!("  made     {}", m.created_at.format("%Y-%m-%d %H:%M UTC"));
            println!("  worker   {}", m.worker_name.as_deref().unwrap_or("-"));
            println!("  key      {}", m.kek_fingerprint);
        }
        Cmd::Backup(BackupCmd::Restore {
            backup: path,
            target,
            secret,
        }) => {
            let m = backup::restore(backup::RestoreOptions {
                backup: &path,
                passphrase: &secret.read(false)?,
                data_dir: &target.data_dir,
                database_url: target.database_url.as_deref(),
            })
            .await?;
            println!("Restored {} into {}", m.worker_name.as_deref().unwrap_or("the backup"), target.data_dir.display());
            println!("Start the worker with --data-dir {}", target.data_dir.display());
        }
        Cmd::Keys(KeysCmd::Export {
            data_dir,
            master_key_hex,
            out,
            secret,
        }) => {
            let pass = secret.read(true)?;
            let fp = keys::export(&data_dir, master_key_hex.as_deref(), &out, &pass, secret.kdf())?;
            println!("Wrote {} (key {fp})", out.display());
        }
        Cmd::Keys(KeysCmd::Import {
            file,
            data_dir,
            force,
            secret,
        }) => match keys::import(&file, &secret.read(false)?, &data_dir, force)? {
            keys::Imported::Written(fp) => println!("Wrote {} (key {fp})", data_dir.join("master.key").display()),
            keys::Imported::AlreadyPresent(fp) => println!("{} already holds this key ({fp})", data_dir.display()),
        },
        Cmd::Keys(KeysCmd::Show {
            data_dir,
            master_key_hex,
        }) => {
            let hex = keys::read_master_key(&data_dir, master_key_hex.as_deref())?;
            println!("{}", keys::fingerprint(&hex)?);
        }
        Cmd::Db(DbCmd::Inspect { target, json }) => {
            let r = inspect::inspect(&target.data_dir, target.database_url.as_deref()).await?;
            if json {
                println!("{}", serde_json::to_string_pretty(&r)?);
            } else {
                println!("PostgreSQL {} ({})", r.server_version, r.database);
                println!("Migrations:");
                for m in &r.migrations {
                    println!("  {:04} {}{}", m.version, m.description, if m.success { "" } else { "  (failed)" });
                }
                println!("Tables:");
                for t in r.tables.iter().filter(|t| t.rows > 0) {
                    println!("  {:<34} {:>9}", t.table, t.rows);
                }
                let empty = r.tables.iter().filter(|t| t.rows == 0).count();
                if empty > 0 {
                    println!("  ({empty} empty tables)");
                }
            }
        }
        Cmd::Scan(a) => {
            let _ = a.offline;
            let guesses = scan::scan(scan::Options {
                dir: &a.dir,
                content_type: a.content_type.as_deref(),
                read_files: !a.names_only,
            })?;
            if a.json {
                println!("{}", serde_json::to_string_pretty(&guesses)?);
            } else {
                for g in &guesses {
                    println!(
                        "{:<13} {:<40} {:<24} {}{}",
                        g.kind,
                        g.title.as_deref().unwrap_or("-"),
                        g.detail.as_deref().unwrap_or(""),
                        g.path,
                        g.note.as_deref().map(|n| format!("  ({n})")).unwrap_or_default()
                    );
                }
                println!("{} file{}", guesses.len(), if guesses.len() == 1 { "" } else { "s" });
            }
        }
        Cmd::Status(a) => {
            let c = connect(&a).await?;
            let info = c.info().await?;
            let act = c.activity().await?;
            let s = act.summary;
            println!("{} (Prism {})", info.display_name, info.version);
            println!(
                "Jobs: {} running, {} queued, {} waiting, {} failed in the last hour{}",
                s.running,
                s.queued,
                s.waiting,
                s.failed,
                if s.paused { " (paused)" } else { "" }
            );
        }
        Cmd::Jobs(a) => {
            let c = connect(&a).await?;
            for j in c.jobs().await? {
                println!(
                    "{}  {:<22} {:<10} {:>5.1}%  {}",
                    j.created_at.format("%m-%d %H:%M"),
                    serde_json::to_value(j.job_type)?.as_str().unwrap_or("?"),
                    serde_json::to_value(j.state)?.as_str().unwrap_or("?"),
                    j.progress_pct,
                    j.error_message.unwrap_or_default()
                );
            }
        }
        Cmd::Rescan { api, source } => {
            let c = connect(&api).await?;
            let sources = c.sources().await?;
            let picked: Vec<_> = sources
                .iter()
                .filter(|s| source.as_ref().is_none_or(|q| s.id.to_string() == *q || s.name == *q))
                .collect();
            if picked.is_empty() {
                match &source {
                    Some(q) => bail!("no source named or with id {q}"),
                    None => {
                        println!("This worker has no sources yet.");
                        return Ok(());
                    }
                }
            }
            let mut scanned = 0;
            for location in &picked {
                match c.scan_source(location.id).await {
                    Ok(()) => {
                        scanned += 1;
                        println!("Scanned {}", location.name);
                    }
                    Err(err) => eprintln!("{}: {err}", location.name),
                }
            }
            if scanned != picked.len() {
                bail!("Scanned {scanned} of {} storage locations", picked.len());
            }
        }
    }
    Ok(())
}

async fn connect(a: &ApiArgs) -> Result<api::Client> {
    api::Client::connect(&a.url, a.token.as_deref(), a.username.as_deref(), a.password.as_deref()).await
}

fn human(bytes: u64) -> String {
    let units = ["B", "KB", "MB", "GB", "TB"];
    let mut v = bytes as f64;
    let mut i = 0;
    while v >= 1000.0 && i < units.len() - 1 {
        v /= 1000.0;
        i += 1;
    }
    if i == 0 {
        format!("{bytes} B")
    } else {
        format!("{v:.1} {}", units[i])
    }
}
