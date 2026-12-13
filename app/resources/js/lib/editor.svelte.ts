import { createContext } from 'svelte';
import { MediaQuery } from 'svelte/reactivity';

import { analyzerMessages } from './analyzer';
import { AnalyzerSession } from './analyzer.svelte';
import { RunSession, type Channel, type Mode } from './run.svelte';
import { Workspace, type ProjectFile } from './workspace.svelte';

/** The project the server sends to the editor page. */
export interface Project {
    id: string | null;
    files: ProjectFile[];
}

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
        this.#channel = storage?.getItem(CHANNEL_KEY) === 'nightly' ? 'nightly' : 'stable';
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

    dispose(): void {
        this.analyzer.dispose();
    }
}

export const [getEditor, setEditor] = createContext<EditorSession>();
