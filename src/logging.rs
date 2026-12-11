use tracing_subscriber::EnvFilter;

use crate::configuration::Configuration;

pub fn initialize(configuration: &Configuration) {
    let level = if configuration.log_level.is_empty() {
        if configuration.environment == "debug" {
            "debug"
        } else {
            "info"
        }
    } else {
        configuration.log_level.as_str()
    };
    let filter = EnvFilter::new(format!("{level},sqlx::query={level}"));
    if matches!(configuration.environment.as_str(), "release" | "test") {
        tracing_subscriber::fmt()
            .with_env_filter(filter)
            .json()
            .with_target(true)
            .init();
    } else {
        tracing_subscriber::fmt()
            .with_env_filter(filter)
            .with_target(false)
            .compact()
            .init();
    }
}
