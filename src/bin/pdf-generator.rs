use std::sync::Arc;

use anyhow::Result;
use rust_task_queue::{
    configuration::Configuration, database, logging, messaging, pdf_generator::PdfGenerator,
};
use tokio_util::sync::CancellationToken;

#[tokio::main]
async fn main() -> Result<()> {
    let configuration = Configuration::load()?;
    logging::initialize(&configuration);
    let pool = database::connect(&configuration.database_url).await?;
    let generator = Arc::new(PdfGenerator::new(pool, &configuration.pdf_directory));
    let cancellation = CancellationToken::new();
    let shutdown = cancellation.clone();
    tokio::spawn(async move {
        shutdown_signal().await;
        shutdown.cancel();
    });
    messaging::run_pdf_consumer(configuration.amqp_url, generator, cancellation).await
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        if let Ok(mut terminate) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = tokio::signal::ctrl_c() => {},
                _ = terminate.recv() => {},
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
}
