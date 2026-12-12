//! Runs Codebox jobs: pulls them from NATS JetStream, executes them in gVisor sandbox containers, and
//! streams their events back. See docs/architecture.md, *Run pipeline*.

pub mod job;
pub mod output;
pub mod sandbox;
pub mod worker;

/// gVisor (`runsc`) is the isolation boundary. Any other runtime runs user code on the host kernel,
/// so it needs an explicit opt-in, meant for local development where gVisor isn't available.
pub fn ensure_isolated_runtime(runtime: &str, allow_insecure: bool) -> Result<(), String> {
    if runtime == "runsc" || allow_insecure {
        Ok(())
    } else {
        Err(format!(
            "refusing to run user code with runtime `{runtime}`: only `runsc` (gVisor) isolates it from the host kernel. \
             Set RUNNER_ALLOW_INSECURE_RUNTIME=true to allow it in local development."
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::ensure_isolated_runtime;

    #[test]
    fn only_gvisor_is_allowed_without_opting_in() {
        assert!(ensure_isolated_runtime("runsc", false).is_ok());
        assert!(
            ensure_isolated_runtime("runc", false)
                .unwrap_err()
                .contains("RUNNER_ALLOW_INSECURE_RUNTIME")
        );
        assert!(ensure_isolated_runtime("runc", true).is_ok());
    }
}
