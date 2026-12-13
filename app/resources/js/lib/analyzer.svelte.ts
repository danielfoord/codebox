import {
    Connection,
    closeReason,
    isAnalyzed,
    method,
    projectPath,
    serverUri,
    socketUrl,
    type AnalyzerFailure,
    type Diagnostic,
    type InitializeResult,
    type MessageSocket,
    type PublishDiagnosticsParams,
    type ServerStatus,
} from './analyzer';
import type { Channel } from './run.svelte';
import type { ProjectFile } from './workspace.svelte';

export type AnalyzerPhase = 'off' | 'starting' | 'indexing' | 'ready' | 'ended';

/** How long after the last edit the editor saves, which has rust-analyzer run clippy over the project. */
export const SAVE_DELAY_MS = 1500;
const RECONNECT_FIRST_MS = 2000;
const RECONNECT_MAX_MS = 60_000;
/** A busy service is asked again no sooner than this. */
export const CAPACITY_RETRY_MS = 60_000;
const NORMAL_CLOSURE = 1000;

/** What happens after a session ends, by reason (docs/architecture.md, *Failure modes*). */
export type Recovery = 'reconnect' | 'on-activity' | 'manual';

export function recovery(failure: AnalyzerFailure | null, crashes: number): Recovery {
    switch (failure) {
        // The socket dropped (network, deploy), the runner vanished, or NATS did.
        case null:
        case 'lost':
        case 'unavailable':
            return 'reconnect';
        case 'idle':
        case 'lifetime':
        case 'capacity':
            return 'on-activity';
        case 'crashed':
            return crashes <= 1 ? 'reconnect' : 'manual';
        case 'too_many_sessions':
        case 'over_limit':
            return 'manual';
    }
}

/** A socket as the session uses it: the browser's `WebSocket`, or a stand-in in tests. */
export interface SessionSocket extends MessageSocket {
    onopen: (() => void) | null;
    onmessage: ((event: { data: string }) => void) | null;
    onclose: ((event: { code: number; reason: string }) => void) | null;
    close(code?: number): void;
}

export type SocketFactory = (url: string) => SessionSocket;

interface Sent {
    version: number;
    text: string;
}

/**
 * One editor's analyzer session. It starts on the first sign of activity (focus or an edit), keeps
 * rust-analyzer's view of the project in step with the workspace, and recovers from failures as the
 * design says. Monaco's providers go through `request`.
 */
export class AnalyzerSession {
    phase = $state<AnalyzerPhase>('off');
    failure = $state<AnalyzerFailure | null>(null);
    /** Whether only the person can restart it (`restart`), after repeated or self-inflicted failures. */
    stuck = $state(false);

    ondiagnostics: ((path: string, diagnostics: Diagnostic[]) => void) | null = null;
    onended: (() => void) | null = null;

    readonly #files: () => ProjectFile[];
    readonly #socketFactory: SocketFactory;
    #channel: Channel;
    #socket: SessionSocket | null = null;
    #connection: Connection | null = null;
    #initialized = false;
    #indexed = false;
    #sent = new Map<string, Sent>();
    #saveTimer: ReturnType<typeof setTimeout> | null = null;
    #reconnectTimer: ReturnType<typeof setTimeout> | null = null;
    #lastEdited: string | null = null;
    #crashes = 0;
    #reconnects = 0;
    #notBefore = 0;

    constructor(
        files: () => ProjectFile[],
        channel: Channel,
        socketFactory: SocketFactory = (url) => new WebSocket(url) as SessionSocket,
    ) {
        this.#files = files;
        this.#channel = channel;
        this.#socketFactory = socketFactory;
    }

    /** Starts a session unless one is running or the last failure says to wait. */
    wake(): void {
        if (this.#socket || this.#reconnectTimer || this.stuck || Date.now() < this.#notBefore) return;
        this.#open();
    }

    restart(): void {
        this.stop();
        this.stuck = false;
        this.#crashes = 0;
        this.#notBefore = 0;
        this.#open();
    }

    /** Analyzes on another toolchain from now on: a running session is replaced. */
    setChannel(channel: Channel): void {
        if (channel === this.#channel) return;
        this.#channel = channel;
        if (this.#socket) this.restart();
    }

    stop(): void {
        const socket = this.#socket;
        this.#teardown();
        socket?.close(NORMAL_CLOSURE);
        this.phase = 'off';
        this.failure = null;
    }

    /** Sends a request once rust-analyzer can take one, with the project up to date; otherwise `null`. */
    async request<T>(name: string, params: object, signal?: AbortSignal): Promise<T | null> {
        if (!this.#connection || !this.#initialized) return null;
        this.sync();
        return this.#connection.request<T>(name, params, signal).catch(() => null);
    }

    /** Tells rust-analyzer about every file created, changed or deleted since it last heard. */
    sync(): void {
        // Read every file first, before the early return: an effect that calls this before the session is
        // up must still depend on the files, or it never runs again and edits stop reaching rust-analyzer.
        const files = this.#files()
            .filter((file) => isAnalyzed(file.path))
            .map((file) => ({ path: file.path, content: file.content }));
        const connection = this.#connection;
        if (!connection || !this.#initialized) return;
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
                this.#scheduleSave(file.path);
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
        const socket = this.#socketFactory(socketUrl(globalThis.location, this.#channel));
        const connection = new Connection(socket);
        this.#socket = socket;
        this.#connection = connection;

        connection.on<ServerStatus>(method.serverStatus, (status) => {
            this.#indexed = status.quiescent;
            this.#updatePhase();
        });
        connection.on<PublishDiagnosticsParams>(method.publishDiagnostics, ({ uri, version, diagnostics }) => {
            const path = projectPath(uri);
            if (!path) return;
            // Diagnostics for text that has since changed would mark the wrong places; rust-analyzer sends
            // fresh ones for the newer version.
            const sent = this.#sent.get(path);
            if (version !== undefined && sent && version < sent.version) return;
            this.ondiagnostics?.(path, diagnostics);
        });
        socket.onmessage = (event) => connection.receive(event.data);
        socket.onclose = (event) => this.#ended(socket, closeReason(event.code, event.reason));
        socket.onopen = () => {
            // The runner answers `initialize` itself and owns rust-analyzer's settings.
            void connection
                .request<InitializeResult>(method.initialize, { processId: null, rootUri: null, capabilities: {} })
                .then(() => {
                    if (this.#connection !== connection) return;
                    this.#initialized = true;
                    this.#updatePhase();
                    this.sync();
                    // `cargo check` reads the disk, which holds the image's placeholder until the first save.
                    const first = this.#sent.keys().next();
                    if (!first.done) this.#scheduleSave(first.value);
                })
                .catch(() => {});
        };
    }

    #updatePhase(): void {
        if (!this.#initialized) return;
        this.phase = this.#indexed ? 'ready' : 'indexing';
        if (this.#indexed) this.#reconnects = 0;
    }

    #scheduleSave(path: string): void {
        this.#lastEdited = path;
        if (this.#saveTimer) clearTimeout(this.#saveTimer);
        this.#saveTimer = setTimeout(() => {
            this.#saveTimer = null;
            const saved = this.#lastEdited;
            if (saved && this.#sent.has(saved)) {
                this.#connection?.notify(method.didSave, { textDocument: { uri: serverUri(saved) } });
            }
        }, SAVE_DELAY_MS);
    }

    #ended(socket: SessionSocket, failure: AnalyzerFailure | null): void {
        // A socket this session already let go of (stop, restart).
        if (socket !== this.#socket) return;
        this.#teardown();
        if (failure === 'crashed') this.#crashes++;
        const next = recovery(failure, this.#crashes);
        const silent = failure === 'idle' || failure === 'lifetime';
        this.phase = silent ? 'off' : 'ended';
        this.failure = silent ? null : failure;
        if (failure === 'capacity') this.#notBefore = Date.now() + CAPACITY_RETRY_MS;
        if (next === 'manual') this.stuck = true;
        if (next === 'reconnect') {
            const delay = Math.min(RECONNECT_FIRST_MS * 2 ** this.#reconnects, RECONNECT_MAX_MS);
            this.#reconnects++;
            this.#reconnectTimer = setTimeout(() => {
                this.#reconnectTimer = null;
                this.wake();
            }, delay);
        }
    }

    #teardown(): void {
        this.#connection?.close();
        this.#connection = null;
        this.#socket = null;
        this.#initialized = false;
        this.#indexed = false;
        this.#sent.clear();
        for (const timer of [this.#saveTimer, this.#reconnectTimer]) if (timer) clearTimeout(timer);
        this.#saveTimer = null;
        this.#reconnectTimer = null;
        this.onended?.();
    }
}
