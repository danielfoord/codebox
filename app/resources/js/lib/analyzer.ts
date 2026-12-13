/**
 * The editor's side of an analyzer session: LSP (JSON-RPC) over a WebSocket to `GET /analyzer/{channel}`,
 * which web relays to a rust-analyzer in a sandbox. See docs/architecture.md, *Code intelligence*.
 *
 * Only the slice of LSP the editor uses is typed here. The runner sends `initialize` on the editor's
 * behalf, so what the editor supports is declared in runner/src/analyzer/session.rs.
 */

/** Every reason a session ends or doesn't start: crates/protocol's `AnalyzerFailure`. */
export type AnalyzerFailure =
    | 'capacity'
    | 'idle'
    | 'lifetime'
    | 'crashed'
    | 'lost'
    | 'unavailable'
    | 'too_many_sessions'
    | 'over_limit';

/** Each failure's wording for the status bar. A `Record`, so a new reason can't ship without it. */
export const analyzerMessages: Record<AnalyzerFailure, string> = {
    capacity: 'rust-analyzer is busy right now',
    idle: 'rust-analyzer paused while you were away',
    lifetime: 'rust-analyzer is restarting',
    crashed: 'rust-analyzer stopped',
    lost: 'Lost touch with rust-analyzer',
    unavailable: 'rust-analyzer is unavailable',
    too_many_sessions: 'rust-analyzer is open in too many tabs',
    over_limit: 'rust-analyzer stopped: too much at once',
};

const failures = new Set<string>(Object.keys(analyzerMessages));

/** The close code web ends a session with, its reason an `AnalyzerFailure`: `SESSION_ENDED_CLOSE_CODE`. */
export const SESSION_ENDED_CLOSE_CODE = 4000;

/** Why a socket closed: a catalogued failure, or `null` when it simply dropped (network, deploy). */
export function closeReason(code: number, reason: string): AnalyzerFailure | null {
    return code === SESSION_ENDED_CLOSE_CODE && failures.has(reason) ? (reason as AnalyzerFailure) : null;
}

/** Where the sandbox keeps the project: runner/src/analyzer/session.rs's `WORKSPACE_URI`. */
const WORKSPACE_URI = 'file:///playground/';

export function serverUri(path: string): string {
    return WORKSPACE_URI + path;
}

/** A project path for a URI in the workspace, or `null` for anything else (the standard library, crates). */
export function projectPath(uri: string): string | null {
    return uri.startsWith(WORKSPACE_URI) ? uri.slice(WORKSPACE_URI.length) : null;
}

/** rust-analyzer only reads Rust sources: the image owns `Cargo.toml`. */
export function isAnalyzed(path: string): boolean {
    return path.startsWith('src/') && path.endsWith('.rs');
}

export function socketUrl(location: { protocol: string; host: string }, channel: string): string {
    const scheme = location.protocol === 'https:' ? 'wss' : 'ws';
    return `${scheme}://${location.host}/analyzer/${channel}`;
}

// The slice of LSP the editor uses. Positions are 0-based, in UTF-16 code units, as in Monaco.

export interface Position {
    line: number;
    character: number;
}

export interface Range {
    start: Position;
    end: Position;
}

export interface Location {
    uri: string;
    range: Range;
}

export interface MarkupContent {
    kind: 'plaintext' | 'markdown';
    value: string;
}

export interface TextEdit {
    range: Range;
    newText: string;
}

export interface CompletionItem {
    label: string;
    kind?: number;
    detail?: string;
    documentation?: string | MarkupContent;
    sortText?: string;
    filterText?: string;
    insertText?: string;
    /** 2 is a snippet (`$0` placeholders). */
    insertTextFormat?: number;
    textEdit?: TextEdit;
    additionalTextEdits?: TextEdit[];
    preselect?: boolean;
}

export interface CompletionList {
    isIncomplete: boolean;
    items: CompletionItem[];
}

export interface Hover {
    contents: MarkupContent | string;
    range?: Range;
}

export interface ParameterInformation {
    label: string | [number, number];
    documentation?: string | MarkupContent;
}

export interface SignatureInformation {
    label: string;
    documentation?: string | MarkupContent;
    parameters?: ParameterInformation[];
    activeParameter?: number;
}

export interface SignatureHelp {
    signatures: SignatureInformation[];
    activeSignature?: number;
    activeParameter?: number;
}

export interface Diagnostic {
    range: Range;
    /** 1 error, 2 warning, 3 information, 4 hint. */
    severity?: number;
    code?: string | number;
    source?: string;
    message: string;
}

export interface PublishDiagnosticsParams {
    uri: string;
    /** The document version the diagnostics describe, when rust-analyzer knows it. */
    version?: number;
    diagnostics: Diagnostic[];
}

/** rust-analyzer's `experimental/serverStatus`: `quiescent` once it has loaded and indexed the workspace. */
export interface ServerStatus {
    health: 'ok' | 'warning' | 'error';
    quiescent: boolean;
    message?: string;
}

export interface InitializeResult {
    capabilities: {
        completionProvider?: { triggerCharacters?: string[] };
        signatureHelpProvider?: { triggerCharacters?: string[]; retriggerCharacters?: string[] };
    };
}

export const method = {
    initialize: 'initialize',
    didOpen: 'textDocument/didOpen',
    didChange: 'textDocument/didChange',
    didClose: 'textDocument/didClose',
    didSave: 'textDocument/didSave',
    completion: 'textDocument/completion',
    resolveCompletion: 'completionItem/resolve',
    hover: 'textDocument/hover',
    signatureHelp: 'textDocument/signatureHelp',
    definition: 'textDocument/definition',
    publishDiagnostics: 'textDocument/publishDiagnostics',
    serverStatus: 'experimental/serverStatus',
    cancelRequest: '$/cancelRequest',
} as const;

/** The parts of a JSON-RPC message the connection routes by; the payload is read by whoever asked. */
interface Envelope {
    id?: number | string;
    method?: string;
    error?: { code: number; message: string };
}

/** What a socket must offer: a browser `WebSocket`, or a stand-in in tests. */
export interface MessageSocket {
    send(data: string): void;
}

export class RequestError extends Error {}

type Waiting = { resolve: (text: string) => void; reject: (error: Error) => void };

/**
 * JSON-RPC over a socket: requests matched to responses by id, notifications dispatched by method.
 * Payloads are parsed where their type is known, so nothing here is untyped.
 */
export class Connection {
    #socket: MessageSocket;
    #nextId = 1;
    #waiting = new Map<number, Waiting>();
    #handlers = new Map<string, (text: string) => void>();

    constructor(socket: MessageSocket) {
        this.#socket = socket;
    }

    /** Sends a request; `signal` cancels it (`$/cancelRequest`) and rejects the promise. */
    request<T>(name: string, params: object, signal?: AbortSignal): Promise<T> {
        const id = this.#nextId++;
        this.#socket.send(JSON.stringify({ jsonrpc: '2.0', id, method: name, params }));
        return new Promise<T>((resolve, reject) => {
            this.#waiting.set(id, {
                resolve: (text) => {
                    const response: { result: T } = JSON.parse(text);
                    resolve(response.result);
                },
                reject,
            });
            signal?.addEventListener('abort', () => {
                if (!this.#waiting.delete(id)) return;
                this.notify(method.cancelRequest, { id });
                reject(new RequestError('cancelled'));
            });
        });
    }

    notify(name: string, params: object): void {
        this.#socket.send(JSON.stringify({ jsonrpc: '2.0', method: name, params }));
    }

    on<P>(name: string, handler: (params: P) => void): void {
        this.#handlers.set(name, (text) => {
            const notification: { params: P } = JSON.parse(text);
            handler(notification.params);
        });
    }

    /** Feeds a message from the socket in. */
    receive(text: string): void {
        const message: Envelope = JSON.parse(text);
        if (message.method === undefined && typeof message.id === 'number') {
            const waiting = this.#waiting.get(message.id);
            this.#waiting.delete(message.id);
            if (message.error) waiting?.reject(new RequestError(message.error.message));
            else waiting?.resolve(text);
        } else if (message.method !== undefined && message.id === undefined) {
            this.#handlers.get(message.method)?.(text);
        }
    }

    /** Rejects every request still waiting: the socket closed. */
    close(): void {
        for (const waiting of this.#waiting.values()) waiting.reject(new RequestError('closed'));
        this.#waiting.clear();
    }
}
