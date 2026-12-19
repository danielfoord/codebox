//! Logging, and exporting traces over OpenTelemetry (docs/architecture.md, *Observability*). Log lines always go to
//! stderr. With `OTEL_EXPORTER_OTLP_ENDPOINT` set, spans also go there over OTLP/HTTP, each job's continuing the
//! trace of the web request that queued it, and log lines inside a span become its events.

use opentelemetry::trace::TracerProvider as _;
use opentelemetry_otlp::SpanExporter;
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::trace::SdkTracerProvider;
use tracing_subscriber::filter::filter_fn;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{EnvFilter, Layer};

/// Where to export traces. Unset or empty, nothing is exported.
const ENDPOINT: &str = "OTEL_EXPORTER_OTLP_ENDPOINT";
/// The service name traces are exported under.
const SERVICE_NAME: &str = "OTEL_SERVICE_NAME";
const DEFAULT_SERVICE_NAME: &str = "codebox-runner";
/// The log level when `RUST_LOG` isn't set.
const DEFAULT_LEVEL: &str = "info";
/// The SDK reports its own failures with `tracing`: exporting those would loop.
const SDK_TARGET: &str = "opentelemetry";

/// Installs the logger, and the exporter when an endpoint is set. Keep the provider, and shut it down at exit so
/// the last spans are sent.
pub fn init() -> Option<SdkTracerProvider> {
    let filter =
        || EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(DEFAULT_LEVEL));
    let (provider, export_error) = match exporter() {
        Ok(provider) => (provider, None),
        Err(error) => (None, Some(error)),
    };
    let otel = provider.as_ref().map(|provider| {
        tracing_opentelemetry::layer()
            .with_tracer(provider.tracer(DEFAULT_SERVICE_NAME))
            .with_filter(filter())
            .with_filter(filter_fn(|metadata| {
                !metadata.target().starts_with(SDK_TARGET)
            }))
    });
    tracing_subscriber::registry()
        .with(tracing_subscriber::fmt::layer().with_filter(filter()))
        .with(otel)
        .init();
    if let Some(error) = export_error {
        tracing::warn!(%error, "exporting traces is off: setting up the exporter failed");
    }
    provider
}

fn exporter() -> Result<Option<SdkTracerProvider>, opentelemetry_otlp::ExporterBuildError> {
    if std::env::var(ENDPOINT)
        .ok()
        .is_none_or(|endpoint| endpoint.is_empty())
    {
        return Ok(None);
    }
    // The exporter reads the endpoint, and its other `OTEL_EXPORTER_OTLP_*` settings, from the environment.
    let exporter = SpanExporter::builder().with_http().build()?;
    let service_name = std::env::var(SERVICE_NAME)
        .ok()
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| DEFAULT_SERVICE_NAME.to_owned());
    Ok(Some(
        SdkTracerProvider::builder()
            .with_batch_exporter(exporter)
            .with_resource(Resource::builder().with_service_name(service_name).build())
            .build(),
    ))
}
