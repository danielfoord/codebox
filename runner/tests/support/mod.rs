use codebox_docker::DockerSandbox;
use codebox_domain::File;

/// SANDBOX_IMAGE and RUNNER_RUNTIME select the image and runtime (default: codebox-sandbox:dev, runc). Each gets an
/// owner of its own, so a test only ever finds, kills or removes its own containers, never those of the dev runner or
/// another test.
pub fn sandbox() -> DockerSandbox {
    DockerSandbox {
        image: std::env::var("SANDBOX_IMAGE").unwrap_or_else(|_| "codebox-sandbox:dev".into()),
        runtime: std::env::var("RUNNER_RUNTIME").unwrap_or_else(|_| "runc".into()),
        owner: format!("test-{}", uuid::Uuid::new_v4()),
    }
}

pub fn files(files: &[(&str, &str)]) -> Vec<File> {
    files
        .iter()
        .map(|(path, content)| File {
            path: (*path).into(),
            content: (*content).into(),
        })
        .collect()
}
