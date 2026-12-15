//! `GET /`, `GET /p/{project}` and `POST /p`.

use codebox_application::projects::{self, ShareError};
use codebox_domain::{Channel, File, Snapshot};
use codebox_postgres::{PgSharers, PgSnapshots};
use laravel::inertia::{self, Page};
use laravel::prelude::*;
use laravel::validation::invalid;
use serde::{Deserialize, Serialize};

#[derive(Serialize)]
struct EditorProps {
    project: ProjectProps,
}

#[derive(Serialize)]
struct ProjectProps {
    id: Option<String>,
    /// A snapshot's toolchain; a new project uses the visitor's last choice.
    channel: Option<Channel>,
    files: Vec<File>,
}

fn editor(project: ProjectProps) -> Page {
    inertia::render("Editor", EditorProps { project })
}

/// `GET /`: a new project, from the starter files.
pub async fn create() -> Page {
    editor(ProjectProps {
        id: None,
        channel: None,
        files: projects::start(),
    })
}

/// `GET /p/{project}`: a shared snapshot in the editor.
pub async fn show(
    snapshots: Inject<PgSnapshots>,
    Params(id): Params<String>,
) -> laravel::Result<Page> {
    let Some(shared) = projects::open(&*snapshots, &id).await? else {
        return Err(laravel::abort(StatusCode::NOT_FOUND));
    };
    Ok(editor(ProjectProps {
        id: Some(shared.id.to_string()),
        channel: Some(shared.snapshot.channel),
        files: shared.snapshot.files,
    }))
}

/// The body of `POST /p`, from resources/js/lib/editor.svelte.ts.
#[derive(Deserialize)]
pub struct NewSnapshot {
    #[serde(default)]
    pub channel: Channel,
    pub files: Vec<File>,
    /// The snapshot the editor opened, when it opened one.
    pub parent: Option<String>,
}

/// `POST /p`: saves the project as a snapshot (or finds the identical one) and opens it at its link. A refusal,
/// whatever the reason, comes back as the `share` error on the editor, and the edits stay where they are.
pub async fn store(
    snapshots: Inject<PgSnapshots>,
    sharers: Inject<PgSharers>,
    request: Request,
) -> laravel::Result<Redirect> {
    // Decoded with serde rather than Laravel's input parsing: the shapes are the domain's.
    let body = request
        .content()
        .map(|bytes| bytes.as_ref())
        .unwrap_or_default();
    let Ok(input) = serde_json::from_slice::<NewSnapshot>(body) else {
        invalid!(share => "That isn’t a project Codebox can share.");
    };
    let snapshot = Snapshot {
        channel: input.channel,
        files: input.files,
    };
    match projects::share(
        &*snapshots,
        &*sharers,
        snapshot,
        input.parent.as_deref(),
        request.ip(),
    )
    .await
    {
        Ok(shared) => Ok(Redirect::to(format!("/p/{}", shared.id))),
        Err(ShareError::Unavailable(error)) => Err(error.into()),
        Err(refused) => {
            let message = refused.to_string();
            invalid!(share => message);
        }
    }
}
