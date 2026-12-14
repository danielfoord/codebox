import { router } from '@inertiajs/svelte';
import { createContext } from 'svelte';
import { MediaQuery } from 'svelte/reactivity';

import { analyzerMessages } from './analyzer';
import { AnalyzerSession } from './analyzer.svelte';
import { RunSession, type Channel, type Mode } from './run.svelte';
import { Workspace, type ProjectFile } from './workspace.svelte';

/** The project the server sends to the editor page: app/src/http/handlers/projects.rs. */
export interface Project {
    id: string | null;
    /** A snapshot's toolchain; null for a new project, which uses the visitor's last choice. */
    channel: Channel | null;
    files: ProjectFile[];
}

/**
 * `POST /p`'s body: `NewSnapshot` in app/src/http/handlers/projects.rs. A type rather than an interface, and files
 * as plain objects, so it fits Inertia's request payload.
 */
type NewSnapshot = {
    channel: Channel;
    files: { path: string; content: string }[];
    /** The snapshot being changed, when the editor opened one. */
    parent: string | null;
};

/** A message about sharing, shown for a moment, or until dismissed when it's a problem. */
export interface Notice {
    tone: 'success' | 'danger';
    text: string;
}

/** The validation error `POST /p` refuses a share with. */
const SHARE_ERROR = 'share';
/** How long a success notice stays. */
export const NOTICE_MS = 4000;

export type View = 'code' | 'output';

export interface Tool {
    mode: Mode;
    label: string;
    title?: string;
}

/** Build, Test, Clippy and Format: the actions beside Run. */
export const tools: Tool[] = [
    { mode: 'build', label: 'Build' },
    { mode: 'test', label: 'Test' },
    { mode: 'clippy', label: 'Clippy' },
    { mode: 'format', label: 'Format', title: 'Format with rustfmt (Shift+Alt+F)' },
];

/** The toolchain is a browser preference until snapshots can store it. */
export const CHANNEL_KEY = 'codebox.channel';
/** Below the md breakpoint the editor is the phone layout: Code and Output views, no explorer. */
const PHONE = 'max-width: 767px';

/**
 * One editor page's state, shared with its parts through context (`getEditor`): the project's files, its runs,
 * rust-analyzer, and the choices around them. Reusable components take what they need as props instead.
 */
export class EditorSession {
    readonly #project: () => Project;
    readonly #storage: Storage | undefined;
    #channel = $state<Channel>('stable');

    /** A new workspace when the page shows another project. */
    readonly workspace = $derived.by(() => new Workspace(this.#project().id, this.#project().files));
    readonly run = new RunSession();
    /** Starts on the first focus or edit in the editor (MonacoEditor), not on page load. */
    readonly analyzer = new AnalyzerSession(() => this.workspace.files);
    readonly phone = new MediaQuery(PHONE);
    /** What a phone shows: the code or the output. */
    view = $state<View>('code');
    cursor = $state({ line: 1, column: 1 });
    sharing = $state(false);
    notice = $state<Notice | null>(null);
    #noticeTimer: ReturnType<typeof setTimeout> | null = null;

    readonly edition = $derived(
        this.workspace.file('Cargo.toml')?.content.match(/^edition\s*=\s*"(\d+)"/m)?.[1] ?? null,
    );
    readonly saveLabel = $derived.by(() => {
        if (this.workspace.hasChanges) return 'Unsaved changes';
        return this.projectId ? `Snapshot ${this.projectId}` : 'New project';
    });
    readonly analyzerStatus = $derived(
        {
            off: null,
            starting: 'rust-analyzer loading…',
            indexing: 'rust-analyzer indexing…',
            ready: 'rust-analyzer ready',
            ended: this.analyzer.failure ? analyzerMessages[this.analyzer.failure] : null,
        }[this.analyzer.phase],
    );

    constructor(project: () => Project, storage: Storage | undefined = globalThis.localStorage) {
        this.#project = project;
        this.#storage = storage;
        this.#channel = project().channel ?? (storage?.getItem(CHANNEL_KEY) === 'nightly' ? 'nightly' : 'stable');
    }

    get projectId(): string | null {
        return this.#project().id;
    }

    get channel(): Channel {
        return this.#channel;
    }

    set channel(channel: Channel) {
        this.#channel = channel;
        this.#storage?.setItem(CHANNEL_KEY, channel);
    }

    /** Runs the project in `mode` and shows the output; formatting writes rustfmt's changes back. */
    start(mode: Mode): void {
        if (this.run.busy) return;
        const files = $state.snapshot(this.workspace.files);
        this.view = 'output';
        void this.run.start({ mode, channel: this.channel, files }, (formatted) =>
            this.workspace.applyEdits(formatted, files),
        );
    }

    /**
     * Saves the project as a snapshot and opens it at its link (the same link when nothing changed), copying
     * the link. The page stays as it is: open tabs, the run, rust-analyzer, and edits made while it saved.
     */
    share(): void {
        if (this.sharing) return;
        const previous = this.workspace;
        const files = $state.snapshot(previous.files);
        const snapshot: NewSnapshot = {
            channel: this.channel,
            files: files.map(({ path, content }) => ({ path, content })),
            parent: this.projectId,
        };
        this.sharing = true;
        this.notice = null;
        router.post('/p', snapshot, {
            preserveState: true,
            preserveScroll: true,
            onSuccess: (page) => {
                // Saved: the draft it came from is now the snapshot itself.
                previous.writeDraft(null);
                this.workspace.continueFrom(previous, files);
                void this.#copy(new URL(page.url, location.origin).href);
            },
            onError: (errors) => {
                this.#show({ tone: 'danger', text: errors[SHARE_ERROR] ?? 'The project couldn’t be shared.' });
            },
            onFinish: () => {
                this.sharing = false;
            },
        });
    }

    dismissNotice(): void {
        this.#show(null);
    }

    async #copy(link: string): Promise<void> {
        const copied = await navigator.clipboard?.writeText(link).then(
            () => true,
            () => false,
        );
        this.#show({
            tone: 'success',
            text: copied ? 'Link copied' : 'Shared: the link is in the address bar',
        });
    }

    #show(notice: Notice | null): void {
        if (this.#noticeTimer) clearTimeout(this.#noticeTimer);
        this.#noticeTimer = null;
        this.notice = notice;
        if (notice?.tone === 'success') this.#noticeTimer = setTimeout(() => (this.notice = null), NOTICE_MS);
    }

    dispose(): void {
        if (this.#noticeTimer) clearTimeout(this.#noticeTimer);
        this.analyzer.dispose();
    }
}

export const [getEditor, setEditor] = createContext<EditorSession>();
