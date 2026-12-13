//! Runs Codebox jobs: pulls them from NATS JetStream, executes them in gVisor sandbox containers, and
//! streams their events back. See docs/architecture.md, *Run pipeline*.

pub mod analyzer;
pub mod job;
pub mod output;
pub mod sandbox;
pub mod worker;

use sandbox::GVISOR_RUNTIME;

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
#[error(
    "refusing to run user code with runtime `{runtime}`: only `{GVISOR_RUNTIME}` (gVisor) isolates it from the host \
     kernel. Set {ALLOW_INSECURE_RUNTIME}=true to allow it in local development."
)]
pub struct InsecureRuntime {
    pub runtime: String,
}

/// The environment variable that opts in to a runtime other than gVisor.
pub const ALLOW_INSECURE_RUNTIME: &str = "RUNNER_ALLOW_INSECURE_RUNTIME";

/// gVisor (`runsc`) is the isolation boundary. Any other runtime runs user code on the host kernel,
/// so it needs an explicit opt-in, meant for local development where gVisor isn't available.
pub fn ensure_isolated_runtime(runtime: &str, allow_insecure: bool) -> Result<(), InsecureRuntime> {
    if runtime == GVISOR_RUNTIME || allow_insecure {
        Ok(())
    } else {
        Err(InsecureRuntime {
            runtime: runtime.to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{ALLOW_INSECURE_RUNTIME, InsecureRuntime, ensure_isolated_runtime};
    use crate::sandbox::GVISOR_RUNTIME;

    #[test]
    fn only_gvisor_is_allowed_without_opting_in() {
        assert!(ensure_isolated_runtime(GVISOR_RUNTIME, false).is_ok());
        let refused = ensure_isolated_runtime("runc", false).unwrap_err();
        assert_eq!(
            refused,
            InsecureRuntime {
                runtime: "runc".into()
            }
        );
        assert!(refused.to_string().contains(ALLOW_INSECURE_RUNTIME));
        assert!(ensure_isolated_runtime("runc", true).is_ok());
    }
}
