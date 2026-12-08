use clap::{Parser, Subcommand};
use schema_installer::{
    Baseline, DirectoryMigrationSource, Migrator, SchemaInstaller, SchemaInstallerConfigBuilder,
    resolve_migrations_dir,
};
use schema_model::model::types::{BooleanMode, ForeignKeyMode};
use schema_sql_generator::common::generator_type::GeneratorType;
use std::path::PathBuf;

#[derive(Parser, Debug)]
#[command(name = "schema-installer")]
#[command(about = "Manage database schemas using migrations or XML definitions")]
struct Args {
    #[command(subcommand)]
    command: Commands,

    #[arg(
        long,
        global = true,
        help = "Database type (postgresql, sqlite, sqlserver)"
    )]
    database_type: Option<String>,

    #[arg(long, global = true, help = "Database connection string")]
    connection_string: Option<String>,

    #[arg(
        long,
        global = true,
        default_value = "native",
        help = "Boolean mode (native, yesno, yn)"
    )]
    boolean_mode: String,

    #[arg(
        long,
        global = true,
        default_value = "relations",
        help = "Foreign key mode (none, relations, triggers)"
    )]
    foreign_key_mode: String,

    #[arg(
        long,
        global = true,
        help = "SQL Server only: trust the server certificate without verification (for self-signed certs)"
    )]
    trust_server_certificate: bool,

    #[arg(
        long,
        global = true,
        help = "When installing a schema, also index the referencing columns of each foreign key"
    )]
    index_foreign_keys: bool,
}

#[derive(Subcommand, Debug)]
enum Commands {
    /// Apply pending migrations
    Migrate {
        #[arg(long, help = "Path to migrations directory")]
        migrations_dir: PathBuf,
        #[arg(long, help = "Only apply migrations up to and including this version")]
        target: Option<String>,
        #[arg(
            long,
            help = "Don't apply anything; write the pending migrations' SQL to this file instead"
        )]
        dry_run: Option<PathBuf>,
    },
    /// Show migration status
    Info {
        #[arg(long, help = "Path to migrations directory")]
        migrations_dir: PathBuf,
    },
    /// Verify migration checksums
    Validate {
        #[arg(long, help = "Path to migrations directory")]
        migrations_dir: PathBuf,
    },
    /// Fix failed or mismatched migrations
    Repair {
        #[arg(long, help = "Path to migrations directory")]
        migrations_dir: PathBuf,
    },
    /// Install schema from XML (legacy)
    Install {
        #[arg(long, help = "Path to XML schema file")]
        schema_file: PathBuf,
        #[arg(
            long,
            help = "Mark migrations up to this version as already applied, without running them (requires --migrations-dir)"
        )]
        baseline_version: Option<String>,
        #[arg(
            long,
            help = "Path to migrations directory (required with --baseline-version)"
        )]
        migrations_dir: Option<PathBuf>,
    },
    /// Install from XML if the database has no migration history, then migrate
    InstallOrMigrate {
        #[arg(long, help = "Path to XML schema file")]
        schema_file: PathBuf,
        #[arg(long, help = "Path to migrations directory")]
        migrations_dir: PathBuf,
        #[arg(long, help = "Only apply migrations up to and including this version")]
        target: Option<String>,
    },
    /// Check if there are pending migrations (exits 0 = none, 1 = pending)
    PendingCheck {
        #[arg(long, help = "Path to migrations directory")]
        migrations_dir: PathBuf,
    },
}

#[tokio::main]
async fn main() {
    if let Err(error) = run().await {
        eprintln!("Error: {}", error);
        std::process::exit(1);
    }
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args = Args::parse();

    let database_type_str = args
        .database_type
        .as_ref()
        .ok_or("--database-type is required")?;
    let connection_string = args
        .connection_string
        .as_ref()
        .ok_or("--connection-string is required")?;

    let database_type = parse_database_type(database_type_str)?;
    let boolean_mode = parse_boolean_mode(&args.boolean_mode)?;
    let foreign_key_mode = parse_foreign_key_mode(&args.foreign_key_mode)?;

    match args.command {
        Commands::Migrate {
            migrations_dir,
            target,
            dry_run,
        } => {
            let config = SchemaInstallerConfigBuilder::new()
                .database_type(database_type)
                .connection_string(connection_string.clone())
                .boolean_mode(boolean_mode)
                .foreign_key_mode(foreign_key_mode)
                .trust_server_certificate(args.trust_server_certificate)
                .index_foreign_keys(args.index_foreign_keys)
                .build()?;

            let source = Box::new(DirectoryMigrationSource {
                path: resolve_migrations_dir(&migrations_dir, &database_type)?,
            });
            match dry_run {
                Some(output_path) => {
                    Migrator::dry_run(&config, source, target.as_deref(), &output_path).await?;
                }
                None => {
                    Migrator::migrate_to_target(&config, source, target.as_deref()).await?;
                }
            }
        }
        Commands::Info { migrations_dir } => {
            let config = SchemaInstallerConfigBuilder::new()
                .database_type(database_type)
                .connection_string(connection_string.clone())
                .boolean_mode(boolean_mode)
                .foreign_key_mode(foreign_key_mode)
                .trust_server_certificate(args.trust_server_certificate)
                .index_foreign_keys(args.index_foreign_keys)
                .build()?;

            let source = Box::new(DirectoryMigrationSource {
                path: resolve_migrations_dir(&migrations_dir, &database_type)?,
            });
            Migrator::info(&config, source).await?;
        }
        Commands::Validate { migrations_dir } => {
            let config = SchemaInstallerConfigBuilder::new()
                .database_type(database_type)
                .connection_string(connection_string.clone())
                .boolean_mode(boolean_mode)
                .foreign_key_mode(foreign_key_mode)
                .trust_server_certificate(args.trust_server_certificate)
                .index_foreign_keys(args.index_foreign_keys)
                .build()?;

            let source = Box::new(DirectoryMigrationSource {
                path: resolve_migrations_dir(&migrations_dir, &database_type)?,
            });
            Migrator::validate(&config, source).await?;
        }
        Commands::Repair { migrations_dir } => {
            let config = SchemaInstallerConfigBuilder::new()
                .database_type(database_type)
                .connection_string(connection_string.clone())
                .boolean_mode(boolean_mode)
                .foreign_key_mode(foreign_key_mode)
                .trust_server_certificate(args.trust_server_certificate)
                .index_foreign_keys(args.index_foreign_keys)
                .build()?;

            let source = Box::new(DirectoryMigrationSource {
                path: resolve_migrations_dir(&migrations_dir, &database_type)?,
            });
            Migrator::repair(&config, source).await?;
        }
        Commands::PendingCheck { migrations_dir } => {
            let config = SchemaInstallerConfigBuilder::new()
                .database_type(database_type)
                .connection_string(connection_string.clone())
                .boolean_mode(boolean_mode)
                .foreign_key_mode(foreign_key_mode)
                .trust_server_certificate(args.trust_server_certificate)
                .index_foreign_keys(args.index_foreign_keys)
                .build()?;

            let source = Box::new(DirectoryMigrationSource {
                path: resolve_migrations_dir(&migrations_dir, &database_type)?,
            });
            let pending = Migrator::has_pending_migrations(&config, source).await?;
            if pending {
                println!("Pending migrations exist");
                std::process::exit(1);
            } else {
                println!("No pending migrations");
            }
        }
        Commands::InstallOrMigrate {
            schema_file,
            migrations_dir,
            target,
        } => {
            let config = SchemaInstallerConfigBuilder::new()
                .database_type(database_type)
                .connection_string(connection_string.clone())
                .schema_file(schema_file)
                .boolean_mode(boolean_mode)
                .foreign_key_mode(foreign_key_mode)
                .trust_server_certificate(args.trust_server_certificate)
                .index_foreign_keys(args.index_foreign_keys)
                .build()?;

            let source = Box::new(DirectoryMigrationSource {
                path: resolve_migrations_dir(&migrations_dir, &database_type)?,
            });
            SchemaInstaller::install_or_migrate(&config, source, target.as_deref()).await?;
        }
        Commands::Install {
            schema_file,
            baseline_version,
            migrations_dir,
        } => {
            let config = SchemaInstallerConfigBuilder::new()
                .database_type(database_type)
                .connection_string(connection_string.clone())
                .schema_file(schema_file)
                .boolean_mode(boolean_mode)
                .foreign_key_mode(foreign_key_mode)
                .trust_server_certificate(args.trust_server_certificate)
                .index_foreign_keys(args.index_foreign_keys)
                .build()?;

            match (&baseline_version, &migrations_dir) {
                (Some(_), None) => {
                    return Err("--baseline-version requires --migrations-dir".into());
                }
                (None, Some(_)) => {
                    return Err("--migrations-dir has no effect without --baseline-version".into());
                }
                (Some(version), Some(dir)) => {
                    let source = DirectoryMigrationSource {
                        path: resolve_migrations_dir(dir, &database_type)?,
                    };
                    let baseline = Baseline {
                        version,
                        source: &source,
                    };
                    SchemaInstaller::install_with_baseline(&config, Some(baseline)).await?;
                }
                (None, None) => {
                    SchemaInstaller::install(&config).await?;
                }
            }
        }
    }

    Ok(())
}

fn parse_database_type(db_type: &str) -> Result<GeneratorType, Box<dyn std::error::Error>> {
    match db_type.to_lowercase().as_str() {
        "postgresql" => Ok(GeneratorType::Postgresql),
        "sqlite" => Ok(GeneratorType::Sqlite),
        "sqlserver" | "mssql" => Ok(GeneratorType::SqlServer),
        _ => Err(format!(
            "Unknown database type '{}'. Supported: postgresql, sqlite, sqlserver",
            db_type
        )
        .into()),
    }
}

fn parse_boolean_mode(mode: &str) -> Result<BooleanMode, Box<dyn std::error::Error>> {
    match mode.to_lowercase().as_str() {
        "native" => Ok(BooleanMode::Native),
        "yesno" | "yes_no" => Ok(BooleanMode::YesNo),
        "yn" => Ok(BooleanMode::YN),
        _ => Err(format!(
            "Unknown boolean mode '{}'. Supported: native, yesno, yn",
            mode
        )
        .into()),
    }
}

fn parse_foreign_key_mode(mode: &str) -> Result<ForeignKeyMode, Box<dyn std::error::Error>> {
    match mode.to_lowercase().as_str() {
        "none" => Ok(ForeignKeyMode::None),
        "relations" => Ok(ForeignKeyMode::Relations),
        "triggers" => Ok(ForeignKeyMode::Triggers),
        _ => Err(format!(
            "Unknown foreign key mode '{}'. Supported: none, relations, triggers",
            mode
        )
        .into()),
    }
}
