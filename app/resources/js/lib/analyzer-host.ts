import type { AnalyzerFailure, FromWorker, ToWorker } from './analyzer';

/** crates/analyzer's `Analyzer` (src/wasm.rs), once loaded: what the worker asks of it. */
export interface WasmAnalyzer {
    /** Handles a JSON-RPC message, returning the ones to send back. */
    handle(message: string): string[];
    /** Whether files changed since diagnostics were last published. */
    pending(): boolean;
    /** `publishDiagnostics` for every open file, then `serverStatus` the first time. */
    diagnostics(): string[];
}

/** Loads rust-analyzer with a project's crates. Rejects with a `LoadError`. */
export type Loader = (dependencies: string[]) => Promise<WasmAnalyzer>;

export class LoadError extends Error {
    constructor(readonly failure: AnalyzerFailure) {
        super(failure);
    }
}

/**
 * How long diagnostics wait after the last change. They run on the worker's one thread, so while typing they'd
 * hold up completions; once typing pauses they take a few milliseconds.
 */
export const DIAGNOSTICS_DELAY_MS = 200;

/**
 * The worker's side (analyzer.worker.ts), apart from loading: queues messages until rust-analyzer is loaded,
 * hands each to it, runs diagnostics once changes settle, and reports a crash (a panic, or running out of
 * memory) once, after which it stays silent.
 */
export class AnalyzerHost {
    #analyzer: WasmAnalyzer | null = null;
    #queue: string[] = [];
    #started = false;
    #failed = false;
    #timer: ReturnType<typeof setTimeout> | null = null;
    readonly #load: Loader;
    readonly #post: (message: FromWorker) => void;

    constructor(load: Loader, post: (message: FromWorker) => void) {
        this.#load = load;
        this.#post = post;
    }

    receive(message: ToWorker): void {
        if (message.kind === 'start') {
            void this.#start(message.dependencies);
        } else if (this.#failed) {
            return;
        } else if (this.#analyzer) {
            this.#handle(this.#analyzer, message.text);
        } else {
            this.#queue.push(message.text);
        }
    }

    async #start(dependencies: string[]): Promise<void> {
        if (this.#started) return;
        this.#started = true;
        try {
            this.#analyzer = await this.#load(dependencies);
        } catch (error) {
            this.#fail(error instanceof LoadError ? error.failure : 'crashed');
            return;
        }
        for (const text of this.#queue.splice(0)) {
            if (this.#analyzer) this.#handle(this.#analyzer, text);
        }
    }

    #handle(analyzer: WasmAnalyzer, text: string): void {
        this.#send(this.#guard(() => analyzer.handle(text)));
        if (this.#guard(() => analyzer.pending())) this.#scheduleDiagnostics(analyzer);
    }

    #scheduleDiagnostics(analyzer: WasmAnalyzer): void {
        if (this.#timer) clearTimeout(this.#timer);
        this.#timer = setTimeout(() => {
            this.#timer = null;
            this.#send(this.#guard(() => analyzer.diagnostics()));
        }, DIAGNOSTICS_DELAY_MS);
    }

    #send(messages: string[] | null): void {
        for (const text of messages ?? []) this.#post({ kind: 'message', text });
    }

    /** Runs a call into rust-analyzer; a throw means it panicked or ran out of memory, and is done. */
    #guard<T>(call: () => T): T | null {
        if (this.#failed) return null;
        try {
            return call();
        } catch {
            this.#fail('crashed');
            return null;
        }
    }

    #fail(failure: AnalyzerFailure): void {
        this.#failed = true;
        this.#analyzer = null;
        this.#queue = [];
        if (this.#timer) clearTimeout(this.#timer);
        this.#timer = null;
        this.#post({ kind: 'failed', failure });
    }
}
