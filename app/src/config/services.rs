use laravel::config::Section;

#[derive(Debug, Clone, Section)]
pub struct Sentry {
    #[env("SENTRY_DSN")]
    pub dsn: Option<String>,
}

/// The NATS server holding the run queue and run events (docs/architecture.md, *Run pipeline*).
#[derive(Debug, Clone, Section)]
pub struct Nats {
    #[env("NATS_URL", default = "nats://127.0.0.1:4222")]
    pub url: String,
}
