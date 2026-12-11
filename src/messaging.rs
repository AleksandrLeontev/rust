use std::{sync::Arc, time::Duration};

use anyhow::{Context, Result, anyhow};
use futures_util::StreamExt;
use lapin::{
    BasicProperties, Channel, Connection, ConnectionProperties, ExchangeKind,
    options::{
        BasicAckOptions, BasicConsumeOptions, BasicNackOptions, BasicPublishOptions, BasicQosOptions,
        ConfirmSelectOptions, ExchangeDeclareOptions, QueueBindOptions, QueueDeclareOptions,
    },
    types::FieldTable,
};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;

use crate::{pdf_generator::PdfGenerator, tasks::TaskError};

const TASKS_EXCHANGE: &str = "tasks";
const TASK_CREATED_KEY: &str = "task.created";
const TASK_PDF_QUEUE: &str = "task.pdf.generation";

#[derive(Debug, Deserialize, Serialize)]
struct TaskCreatedMessage {
    task_id: i64,
}

struct PublisherResources {
    _connection: Connection,
    channel: Channel,
}

pub struct TaskPublisher {
    url: String,
    resources: Mutex<Option<PublisherResources>>,
}

impl TaskPublisher {
    pub async fn new(url: String) -> Result<Self> {
        let publisher = Self {
            url,
            resources: Mutex::new(None),
        };
        let resources = publisher.connect().await?;
        *publisher.resources.lock().await = Some(resources);
        Ok(publisher)
    }

    pub async fn publish_task_created(&self, task_id: i64) -> Result<()> {
        let body = serde_json::to_vec(&TaskCreatedMessage { task_id })?;
        let mut resources = self.resources.lock().await;
        let mut last_error = None;
        for _ in 0..2 {
            if resources.is_none() {
                match self.connect().await {
                    Ok(connected) => *resources = Some(connected),
                    Err(error) => {
                        last_error = Some(error);
                        continue;
                    }
                }
            }
            let channel = &resources.as_ref().expect("publisher resources exist").channel;
            match publish(channel, task_id, &body).await {
                Ok(()) => return Ok(()),
                Err(error) => {
                    last_error = Some(error);
                    *resources = None;
                }
            }
        }
        Err(last_error.unwrap_or_else(|| anyhow!("publish task created event failed")))
            .with_context(|| format!("publish task {task_id} created event"))
    }

    async fn connect(&self) -> Result<PublisherResources> {
        let connection = tokio::time::timeout(
            Duration::from_secs(10),
            Connection::connect(&self.url, ConnectionProperties::default()),
        )
        .await
        .context("RabbitMQ connection timed out")??;
        let channel = connection.create_channel().await.context("open AMQP channel")?;
        declare_topology(&channel).await?;
        channel.confirm_select(ConfirmSelectOptions::default()).await?;
        Ok(PublisherResources {
            _connection: connection,
            channel,
        })
    }
}

async fn publish(channel: &Channel, task_id: i64, body: &[u8]) -> Result<()> {
    let confirmation = channel
        .basic_publish(
            TASKS_EXCHANGE.into(),
            TASK_CREATED_KEY.into(),
            BasicPublishOptions {
                mandatory: true,
                ..Default::default()
            },
            body,
            BasicProperties::default()
                .with_content_type("application/json".into())
                .with_delivery_mode(2)
                .with_message_id(task_id.to_string().into())
                .with_timestamp(chrono::Utc::now().timestamp() as u64),
        )
        .await?
        .await?;
    if !confirmation.is_ack() {
        return Err(anyhow!("broker rejected task created event"));
    }
    Ok(())
}

async fn declare_topology(channel: &Channel) -> Result<()> {
    channel
        .exchange_declare(
            TASKS_EXCHANGE.into(),
            ExchangeKind::Direct,
            ExchangeDeclareOptions {
                durable: true,
                ..Default::default()
            },
            FieldTable::default(),
        )
        .await
        .context("declare tasks exchange")?;
    channel
        .queue_declare(
            TASK_PDF_QUEUE.into(),
            QueueDeclareOptions::durable(),
            FieldTable::default(),
        )
        .await
        .context("declare task PDF queue")?;
    channel
        .queue_bind(
            TASK_PDF_QUEUE.into(),
            TASKS_EXCHANGE.into(),
            TASK_CREATED_KEY.into(),
            QueueBindOptions::default(),
            FieldTable::default(),
        )
        .await
        .context("bind task PDF queue")?;
    Ok(())
}

pub async fn run_pdf_consumer(
    url: String,
    generator: Arc<PdfGenerator>,
    cancellation: CancellationToken,
) -> Result<()> {
    loop {
        if cancellation.is_cancelled() {
            return Ok(());
        }
        if let Err(error) = consume(&url, &generator, &cancellation).await {
            if cancellation.is_cancelled() {
                return Ok(());
            }
            tracing::error!(%error, "AMQP consumer stopped");
            tokio::select! {
                () = cancellation.cancelled() => return Ok(()),
                () = tokio::time::sleep(Duration::from_secs(5)) => {}
            }
        }
    }
}

async fn consume(url: &str, generator: &PdfGenerator, cancellation: &CancellationToken) -> Result<()> {
    let connection = tokio::time::timeout(
        Duration::from_secs(10),
        Connection::connect(url, ConnectionProperties::default()),
    )
    .await
    .context("RabbitMQ connection timed out")??;
    let channel = connection.create_channel().await?;
    declare_topology(&channel).await?;
    channel.basic_qos(1, BasicQosOptions::default()).await?;
    let mut consumer = channel
        .basic_consume(
            TASK_PDF_QUEUE.into(),
            "pdf-generator".into(),
            BasicConsumeOptions::default(),
            FieldTable::default(),
        )
        .await?;
    tracing::info!(queue = TASK_PDF_QUEUE, "PDF generator is waiting for tasks");
    loop {
        tokio::select! {
            () = cancellation.cancelled() => return Ok(()),
            delivery = consumer.next() => {
                match delivery {
                    Some(Ok(delivery)) => handle_delivery(delivery, generator, cancellation).await?,
                    Some(Err(error)) => return Err(error.into()),
                    None => return Err(anyhow!("AMQP delivery stream closed")),
                }
            }
        }
    }
}

async fn handle_delivery(
    delivery: lapin::message::Delivery,
    generator: &PdfGenerator,
    cancellation: &CancellationToken,
) -> Result<()> {
    let message = serde_json::from_slice::<TaskCreatedMessage>(&delivery.data);
    let task_id = match message {
        Ok(message) if message.task_id > 0 => message.task_id,
        _ => {
            tracing::error!(body = ?delivery.data, "discard invalid task created message");
            delivery.ack(BasicAckOptions::default()).await?;
            return Ok(());
        }
    };
    let result = tokio::time::timeout(Duration::from_secs(30), generator.generate(task_id)).await;
    match result {
        Ok(Ok(())) => {}
        Ok(Err(TaskError::NotFound)) => {
            tracing::info!(task_id, "skip PDF generation for missing task");
            delivery.ack(BasicAckOptions::default()).await?;
            return Ok(());
        }
        Ok(Err(error)) => {
            tracing::error!(%error, task_id, "generate task PDF");
            delivery
                .nack(BasicNackOptions {
                    requeue: true,
                    ..Default::default()
                })
                .await?;
            tokio::select! {
                () = cancellation.cancelled() => return Ok(()),
                () = tokio::time::sleep(Duration::from_secs(2)) => return Ok(()),
            }
        }
        Err(_) => {
            tracing::error!(task_id, "task PDF generation timed out");
            delivery
                .nack(BasicNackOptions {
                    requeue: true,
                    ..Default::default()
                })
                .await?;
            return Ok(());
        }
    }
    delivery.ack(BasicAckOptions::default()).await?;
    tracing::info!(task_id, "task PDF generated");
    Ok(())
}
