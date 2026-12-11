use anyhow::Result;
use clap::{Parser, Subcommand};
use rust_task_queue::{
    configuration::{Configuration, DatabaseConfiguration},
    database, logging,
};

#[derive(Parser)]
#[command(name = "database", about = "Manage the Task Queue PostgreSQL database")]
struct Arguments {
    #[command(subcommand)]
    command: Command,
}

#[derive(Clone, Copy, Subcommand)]
enum Command {
    Setup,
    Create,
    Migrate,
    Seed,
    Drop,
    Reset,
}

#[tokio::main]
async fn main() -> Result<()> {
    let arguments = Arguments::parse();
    let configuration = Configuration::load()?;
    logging::initialize(&configuration);
    let database_configuration = DatabaseConfiguration::load()?;
    match arguments.command {
        Command::Create => create(&database_configuration).await,
        Command::Migrate => migrate(&configuration).await,
        Command::Seed => seed(&configuration).await,
        Command::Setup => setup(&configuration, &database_configuration).await,
        Command::Drop => drop_database(&database_configuration).await,
        Command::Reset => {
            drop_database(&database_configuration).await?;
            setup(&configuration, &database_configuration).await
        }
    }
}

async fn create(configuration: &DatabaseConfiguration) -> Result<()> {
    if database::ensure_database(configuration).await? {
        tracing::info!(database = configuration.name, "database created");
    } else {
        tracing::info!(database = configuration.name, "database already exists");
    }
    Ok(())
}

async fn migrate(configuration: &Configuration) -> Result<()> {
    let pool = database::connect(&configuration.database_url).await?;
    database::migrate(&pool).await?;
    tracing::info!("migrations applied");
    Ok(())
}

async fn seed(configuration: &Configuration) -> Result<()> {
    let pool = database::connect(&configuration.database_url).await?;
    database::seed(&pool).await
}

async fn setup(configuration: &Configuration, database_configuration: &DatabaseConfiguration) -> Result<()> {
    create(database_configuration).await?;
    migrate(configuration).await?;
    seed(configuration).await
}

async fn drop_database(configuration: &DatabaseConfiguration) -> Result<()> {
    database::drop_database(configuration).await?;
    tracing::info!(database = configuration.name, "database dropped");
    Ok(())
}
