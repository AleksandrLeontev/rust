use std::sync::Arc;

use anyhow::Result;
use rust_task_queue::{configuration::Configuration, database, http, logging, messaging::TaskPublisher};

#[tokio::main]
async fn main() -> Result<()> {
    let configuration = Configuration::load()?;
    logging::initialize(&configuration);
    let pool = database::connect(&configuration.database_url).await?;
    let publisher = Arc::new(TaskPublisher::new(configuration.amqp_url.clone()).await?);
    http::run(configuration, pool, publisher).await
}
