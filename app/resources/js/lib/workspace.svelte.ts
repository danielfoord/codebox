export interface ProjectFile {
    path: string;
    content: string;
}

interface Draft {
    files: ProjectFile[];
    tabs: string[];
    active: string | null;
}

export const MAX_FILES = 50;
/** Mirrors codebox-protocol's project limit, which the server enforces. */
export const MAX_TOTAL_BYTES = 256 * 1024;
export const REQUIRED_FILES = ['src/main.rs', 'Cargo.toml'];
const MODULE_NAME = /^[A-Za-z_][A-Za-z0-9_]*$/;

/** Returns why `path` can't be added to a project holding `existing`, or null when it can. */
export function validatePath(path: string, existing: string[]): string | null {
    if (existing.includes(path)) return `${path} already exists`;
    if (existing.length >= MAX_FILES) return `A project can hold at most ${MAX_FILES} files`;
    if (path === 'Cargo.toml') return null;
    if (!path.startsWith('src/') || !path.endsWith('.rs')) return 'Files must be .rs files under src/';
    const segments = path.slice('src/'.length, -'.rs'.length).split('/');
    if (segments.some((segment) => !MODULE_NAME.test(segment))) {
        return 'Use Rust module names: letters, digits and _';
    }
    return null;
}

export function languageFor(path: string): string {
    if (path.endsWith('.rs')) return 'rust';
    if (path.endsWith('.toml')) return 'toml';
    return 'plaintext';
}

/** Editor state for one project: files, open tabs and unsaved drafts (kept in storage). */
export class Workspace {
    files = $state<ProjectFile[]>([]);
    tabs = $state<string[]>([]);
    active = $state<string | null>(null);

    readonly paths = $derived(this.files.map((file) => file.path));

    /** The project's size as the server counts it: UTF-8 bytes of every file's content. */
    readonly bytes = $derived.by(() => {
        const encoder = new TextEncoder();
        return this.files.reduce((total, file) => total + encoder.encode(file.content).length, 0);
    });

    readonly hasChanges = $derived.by(() => {
        if (this.files.length !== this.#baseline.size) return true;
        return this.files.some((file) => this.#baseline.get(file.path) !== file.content);
    });

    readonly #baseline: ReadonlyMap<string, string>;
    readonly #storageKey: string;
    readonly #storage: Storage | undefined;

    constructor(
        projectId: string | null,
        files: ProjectFile[],
        storage: Storage | undefined = globalThis.localStorage,
    ) {
        this.#baseline = new Map(files.map((file) => [file.path, file.content]));
        this.#storageKey = `codebox:draft:${projectId ?? 'new'}`;
        this.#storage = storage;

        const draft = this.#readDraft();
        if (draft) {
            this.files = draft.files;
            this.tabs = draft.tabs.filter((path) => this.has(path));
            this.active = draft.active && this.has(draft.active) ? draft.active : (this.tabs[0] ?? null);
        } else {
            this.#reset(files);
        }
    }

    has(path: string): boolean {
        return this.files.some((file) => file.path === path);
    }

    file(path: string): ProjectFile | undefined {
        return this.files.find((file) => file.path === path);
    }

    isDirty(path: string): boolean {
        return this.#baseline.get(path) !== this.file(path)?.content;
    }

    open(path: string): void {
        if (!this.has(path)) return;
        if (!this.tabs.includes(path)) this.tabs.push(path);
        this.active = path;
    }

    close(path: string): void {
        const index = this.tabs.indexOf(path);
        if (index === -1) return;
        this.tabs.splice(index, 1);
        if (this.active === path) this.active = this.tabs[Math.min(index, this.tabs.length - 1)] ?? null;
    }

    update(path: string, content: string): void {
        const file = this.file(path);
        if (file && file.content !== content) file.content = content;
    }

    /**
     * Applies outside edits (e.g. rustfmt's output) made against `base`, skipping any file edited since.
     * Returns the paths that changed.
     */
    applyEdits(edits: ProjectFile[], base: ProjectFile[]): string[] {
        const applied: string[] = [];
        for (const edit of edits) {
            const sent = base.find((file) => file.path === edit.path);
            const current = this.file(edit.path);
            if (!sent || !current || current.content !== sent.content) continue;
            this.update(edit.path, edit.content);
            applied.push(edit.path);
        }
        return applied;
    }

    create(path: string): string | null {
        const error = validatePath(path, this.paths);
        if (error) return error;
        this.files.push({ path, content: '' });
        this.open(path);
        return null;
    }

    rename(from: string, to: string): string | null {
        if (from === to) return null;
        if (REQUIRED_FILES.includes(from)) return `${from} can't be renamed`;
        const error = validatePath(
            to,
            this.paths.filter((path) => path !== from),
        );
        if (error) return error;
        const file = this.file(from);
        if (!file) return `${from} doesn't exist`;
        file.path = to;
        this.tabs = this.tabs.map((path) => (path === from ? to : path));
        if (this.active === from) this.active = to;
        return null;
    }

    remove(path: string): string | null {
        if (REQUIRED_FILES.includes(path)) return `${path} can't be deleted`;
        this.close(path);
        this.files = this.files.filter((file) => file.path !== path);
        return null;
    }

    /**
     * Carries on from `previous`, the same project before it was shared: its open tabs, and its files if they
     * were edited after `sent` went to be saved.
     */
    continueFrom(previous: Workspace, sent: ProjectFile[]): void {
        const sentContent = new Map(sent.map((file) => [file.path, file.content]));
        const edited =
            previous.files.length !== sent.length ||
            previous.files.some((file) => sentContent.get(file.path) !== file.content);
        if (edited) this.files = $state.snapshot(previous.files);
        this.tabs = previous.tabs.filter((path) => this.has(path));
        this.active = previous.active && this.has(previous.active) ? previous.active : (this.tabs[0] ?? null);
    }

    /** Serialized draft, or null when nothing differs from the saved project. Reads all state, so effects track it. */
    snapshotDraft(): string | null {
        if (!this.hasChanges) return null;
        const draft: Draft = { files: $state.snapshot(this.files), tabs: [...this.tabs], active: this.active };
        return JSON.stringify(draft);
    }

    writeDraft(draft: string | null): void {
        if (draft === null) this.#storage?.removeItem(this.#storageKey);
        else this.#storage?.setItem(this.#storageKey, draft);
    }

    persist(): void {
        this.writeDraft(this.snapshotDraft());
    }

    discardDraft(): void {
        this.#storage?.removeItem(this.#storageKey);
        this.#reset([...this.#baseline].map(([path, content]) => ({ path, content })));
    }

    #reset(files: ProjectFile[]): void {
        this.files = files.map((file) => ({ ...file }));
        const first = this.has('src/main.rs') ? 'src/main.rs' : (this.files[0]?.path ?? null);
        this.tabs = first ? [first] : [];
        this.active = first;
    }

    #readDraft(): Draft | null {
        try {
            const raw = this.#storage?.getItem(this.#storageKey);
            if (!raw) return null;
            const draft = JSON.parse(raw) as Draft;
            return Array.isArray(draft.files) && Array.isArray(draft.tabs) ? draft : null;
        } catch {
            return null;
        }
    }
}
