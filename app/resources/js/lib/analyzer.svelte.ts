import { untrack } from 'svelte';

import {
    Connection,
    isAnalyzed,
    method,
    projectPath,
    serverUri,
    type AnalyzerFailure,
    type FromWorker,
    type InitializeResult,
    type Diagnostic,
    type PublishDiagnosticsParams,
    type ServerStatus,
    type ToWorker,
} from './analyzer';
import analyzerWorker from './analyzer.worker?worker&url';
import { dependencyNames } from './cargo';
import { moduleWorker } from './worker';
import type { ProjectFile } from './workspace.svelte';

export type AnalyzerPhase = 'off' | 'starting' | 'indexing' | 'ready' | 'ended';

/** A changed dependency list reloads rust-analyzer once `Cargo.toml` has been left alone this long. */
export const DEPENDENCIES_SETTLE_MS = 1500;
const RETRY_FIRST_MS = 2000;
const RETRY_MAX_MS = 60_000;
const MANIFEST = 'Cargo.toml';

/** What happens after rust-analyzer stops, by reason (docs/architecture.md, *Failure modes*). */
export type Recovery = 'retry' | 'manual';

export function recovery(failure: AnalyzerFailure, crashes: number): Recovery {
    switch (failure) {
        // The network, or a deploy that replaced the files mid-download.
        case 'download':
            return 'retry';
        // Once might be bad luck; twice is the project (too big for the tab's memory, say).
        case 'crashed':
            return crashes <= 1 ? 'retry' : 'manual';
        case 'unsupported':
            return 'manual';
    }
}

/** A worker as the session uses it: analyzer.worker.ts, or a stand-in in tests. */
export interface AnalyzerWorker {
    postMessage(message: ToWorker): void;
    onmessage: ((event: { data: FromWorker }) => void) | null;
    /** The worker failed outside rust-analyzer's own error handling (its script didn't load, say). */
    onerror: (() => void) | null;
    terminate(): void;
}

export type WorkerFactory = () => AnalyzerWorker;

const browserWorker: WorkerFactory = () => moduleWorker(new URL(analyzerWorker, import.meta.url)) as AnalyzerWorker;

function supported(): boolean {
    return typeof Worker !== 'undefined' && typeof WebAssembly !== 'undefined';
}

interface Sent {
    version: number;
    text: string;
}

/** The project as rust-analyzer sees it: its Rust sources, and the crates `Cargo.toml` lists. */
interface Project {
    files: ProjectFile[];
    dependencies: string[];
}

/**
 * The editor's rust-analyzer, in a Web Worker of this tab. It starts on the first sign of activity (focus or an
 * edit), keeps rust-analyzer's view of the project in step with the workspace, reloads it when the project's
 * crates change, and recovers from failures as the design says. Monaco's providers go through `request`.
 */
export class AnalyzerSession {
    phase = $state<AnalyzerPhase>('off');
    failure = $state<AnalyzerFailure | null>(null);
    /** Whether only the person can restart it (`restart`), after repeated failures. */
    stuck = $state(false);

    ondiagnostics: ((path: string, diagnostics: Diagnostic[]) => void) | null = null;
    onended: (() => void) | null = null;

    readonly #files: () => ProjectFile[];
    readonly #workerFactory: WorkerFactory;
    readonly #supported: () => boolean;
    #worker: AnalyzerWorker | null = null;
    #connection: Connection | null = null;
    #initialized = false;
    #indexed = false;
    /** The crates the running rust-analyzer loaded, and those `Cargo.toml` lists now. */
    #loaded = '';
    #dependencies: string[] = [];
    #sent = new Map<string, Sent>();
    #retryTimer: ReturnType<typeof setTimeout> | null = null;
    #reloadTimer: ReturnType<typeof setTimeout> | null = null;
    #crashes = 0;
    #retries = 0;
    readonly #unfollow: () => void;

    constructor(files: () => ProjectFile[], workerFactory: WorkerFactory = browserWorker, isSupported = supported) {
        this.#files = files;
        this.#workerFactory = workerFactory;
        this.#supported = isSupported;
        // Follows the project by itself: every edit, new file and deletion reaches rust-analyzer, and a changed
        // Cargo.toml reloads it. A root effect, so it lives as long as the session, wherever that's made.
        this.#unfollow = $effect.root(() => {
            $effect(() => {
                const project = this.#read();
                untrack(() => this.#send(project));
            });
        });
    }

    /** Stops rust-analyzer for good, and stops following the project. */
    dispose(): void {
        this.stop();
        this.#unfollow();
    }

    /** Starts rust-analyzer unless it's running, about to retry, or waiting for the person. */
    wake(): void {
        if (this.#worker || this.#retryTimer || this.stuck) return;
        this.#open();
    }

    restart(): void {
        this.stop();
        this.stuck = false;
        this.#crashes = 0;
        this.#open();
    }

    stop(): void {
        this.#teardown();
        this.phase = 'off';
        this.failure = null;
    }

    /** Sends a request once rust-analyzer can take one, with the project up to date; otherwise `null`. */
    async request<T>(name: string, params: object, signal?: AbortSignal): Promise<T | null> {
        if (!this.#connection || !this.#initialized) return null;
        // The effect sends edits after the current task; a request has to see the one just typed.
        this.#send(this.#read());
        return this.#connection.request<T>(name, params, signal).catch(() => null);
    }

    #read(): Project {
        const all = this.#files();
        return {
            files: all
                .filter((file) => isAnalyzed(file.path))
                .map((file) => ({ path: file.path, content: file.content })),
            dependencies: dependencyNames(all.find((file) => file.path === MANIFEST)?.content ?? ''),
        };
    }

    /** Tells rust-analyzer about every file created, changed or deleted since it last heard. */
    #send({ files, dependencies }: Project): void {
        this.#dependencies = dependencies;
        const connection = this.#connection;
        if (!connection) return;
        if (this.#dependencies.join() !== this.#loaded) this.#scheduleReload();
        if (!this.#initialized) return;
        for (const file of files) {
            const sent = this.#sent.get(file.path);
            const textDocument = { uri: serverUri(file.path) };
            if (!sent) {
                connection.notify(method.didOpen, {
                    textDocument: { ...textDocument, languageId: 'rust', version: 1, text: file.content },
                });
                this.#sent.set(file.path, { version: 1, text: file.content });
            } else if (sent.text !== file.content) {
                const version = sent.version + 1;
                connection.notify(method.didChange, {
                    textDocument: { ...textDocument, version },
                    contentChanges: [{ text: file.content }],
                });
                this.#sent.set(file.path, { version, text: file.content });
            }
        }
        const paths = new Set(files.map((file) => file.path));
        for (const path of this.#sent.keys()) {
            if (paths.has(path)) continue;
            connection.notify(method.didClose, { textDocument: { uri: serverUri(path) } });
            this.#sent.delete(path);
        }
    }

    #open(): void {
        this.phase = 'starting';
        this.failure = null;
        if (!this.#supported()) return this.#ended(null, 'unsupported');

        let worker: AnalyzerWorker;
        try {
            worker = this.#workerFactory();
        } catch {
            // The browser refused the worker (a security policy, say): say so, rather than load forever.
            return this.#ended(null, 'crashed');
        }
        const connection = new Connection({ send: (text) => worker.postMessage({ kind: 'message', text }) });
        this.#worker = worker;
        this.#connection = connection;

        connection.on<ServerStatus>(method.serverStatus, (status) => {
            this.#indexed = status.quiescent;
            this.#updatePhase();
        });
        connection.on<PublishDiagnosticsParams>(method.publishDiagnostics, ({ uri, version, diagnostics }) => {
            const path = projectPath(uri);
            if (!path) return;
            // Diagnostics for text that has since changed would mark the wrong places; fresh ones follow.
            const sent = this.#sent.get(path);
            if (version !== undefined && sent && version < sent.version) return;
            this.ondiagnostics?.(path, diagnostics);
        });
        worker.onmessage = ({ data }) => {
            if (data.kind === 'message') connection.receive(data.text);
            else this.#ended(worker, data.failure);
        };
        worker.onerror = () => this.#ended(worker, 'crashed');

        this.#send(this.#read());
        this.#loaded = this.#dependencies.join();
        worker.postMessage({ kind: 'start', dependencies: this.#dependencies });
        // The worker holds it until rust-analyzer has loaded.
        void connection
            .request<InitializeResult>(method.initialize, { processId: null, rootUri: null, capabilities: {} })
            .then(() => {
                if (this.#connection !== connection) return;
                this.#initialized = true;
                this.#updatePhase();
                this.#send(this.#read());
            })
            .catch(() => {});
    }

    #updatePhase(): void {
        if (!this.#initialized) return;
        this.phase = this.#indexed ? 'ready' : 'indexing';
        if (this.#indexed) this.#retries = 0;
    }

    /** Reloads rust-analyzer with the crates `Cargo.toml` now lists, once it stops changing. */
    #scheduleReload(): void {
        if (this.#reloadTimer) clearTimeout(this.#reloadTimer);
        this.#reloadTimer = setTimeout(() => {
            this.#reloadTimer = null;
            if (this.#worker && this.#dependencies.join() !== this.#loaded) this.restart();
        }, DEPENDENCIES_SETTLE_MS);
    }

    #ended(worker: AnalyzerWorker | null, failure: AnalyzerFailure): void {
        // A worker this session already let go of (stop, restart).
        if (worker !== this.#worker) return;
        this.#teardown();
        if (failure === 'crashed') this.#crashes++;
        this.phase = 'ended';
        this.failure = failure;
        if (recovery(failure, this.#crashes) === 'manual') {
            this.stuck = true;
            return;
        }
        const delay = Math.min(RETRY_FIRST_MS * 2 ** this.#retries, RETRY_MAX_MS);
        this.#retries++;
        this.#retryTimer = setTimeout(() => {
            this.#retryTimer = null;
            this.wake();
        }, delay);
    }

    #teardown(): void {
        this.#connection?.close();
        this.#worker?.terminate();
        this.#connection = null;
        this.#worker = null;
        this.#initialized = false;
        this.#indexed = false;
        this.#sent.clear();
        for (const timer of [this.#retryTimer, this.#reloadTimer]) if (timer) clearTimeout(timer);
        this.#retryTimer = null;
        this.#reloadTimer = null;
        this.onended?.();
    }
}
