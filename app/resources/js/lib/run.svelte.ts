import { Transcript, warningCount } from './output';
import type { ProjectFile } from './workspace.svelte';

export type Mode = 'run' | 'build' | 'test' | 'clippy' | 'format';
export type Channel = 'stable' | 'nightly';
export type Stage = 'building' | 'running';
export type OutputStream = 'stdout' | 'stderr';

export interface Exited {
    type: 'exited';
    stage: Stage;
    code: number | null;
    duration_ms: number;
    timed_out: boolean;
    cancelled: boolean;
    truncated: boolean;
}

/** Why the platform couldn't finish a run: crates/protocol's `RunFailure`. */
export type ServerFailure =
    | 'sandbox_start'
    | 'sandbox_crashed'
    | 'unpack'
    | 'format_unreadable'
    | 'queue_full'
    | 'queue_unavailable'
    | 'no_report'
    | 'invalid_job';

/** Why a run failed, server or browser side. A refusal carries the server's reason when it gave one. */
export type Failure =
    | { reason: ServerFailure }
    | { reason: 'unreachable' }
    | { reason: 'refused'; detail: string | null };

/** Every failure's wording for people. A `Record`, so a new reason can't ship without it. */
const failureMessages: Record<Failure['reason'], string> = {
    sandbox_start: 'The sandbox failed to start. Try again.',
    sandbox_crashed: 'The sandbox failed while running your code. Try again.',
    unpack: 'Your project couldn’t be unpacked in the sandbox. Try again.',
    format_unreadable: 'rustfmt ran, but its output couldn’t be read back. Try again.',
    queue_full: 'Too many runs are waiting. Try again in a moment.',
    queue_unavailable: 'Runs are unavailable right now. Try again shortly.',
    no_report: 'The run didn’t report back in time.',
    invalid_job: 'The runner rejected this project. Try again.',
    unreachable: 'Couldn’t reach the server. Check your connection and try again.',
    refused: 'The run was refused.',
};

export function failureMessage(failure: Failure): string {
    return (failure.reason === 'refused' && failure.detail) || failureMessages[failure.reason];
}

/** The server-sent event name a run's events arrive under: `RUN_EVENT` in app/src/http/handlers/runs.rs. */
export const RUN_EVENT = 'run';

/** Events from `GET /runs/{id}/events`, as defined in crates/protocol. */
export type RunEvent =
    | { type: 'queued' }
    | { type: 'stage'; stage: Stage }
    | { type: 'output'; stream: OutputStream; data: string }
    | { type: 'formatted'; files: ProjectFile[] }
    | Exited
    | { type: 'failed'; reason: ServerFailure };

/** A failure the browser records itself, alongside the server's events. */
type LocalFailure = { type: 'failed' } & Failure;

export interface Chunk {
    stream: OutputStream;
    data: string;
}

export type Phase = 'idle' | 'submitting' | 'queued' | Stage | 'finished';

export interface RunState {
    phase: Phase;
    mode: Mode | null;
    /** Output in arrival order; consecutive writes to the same stream are merged. */
    chunks: Chunk[];
    exit: Exited | null;
    /** Format mode: how many files rustfmt changed. */
    formatted: number | null;
    /** Why the run couldn't start or didn't finish (validation, queue full, platform failure). */
    failure: Failure | null;
}

export const idle: RunState = { phase: 'idle', mode: null, chunks: [], exit: null, formatted: null, failure: null };

export function isFinal(event: RunEvent | LocalFailure): boolean {
    return event.type === 'exited' || event.type === 'failed';
}

/** Applies one event to a run's state. Pure, so the panel's behaviour is unit-tested without a server. */
export function reduce(state: RunState, event: RunEvent | LocalFailure): RunState {
    switch (event.type) {
        case 'queued':
            return { ...state, phase: 'queued' };
        case 'stage':
            return { ...state, phase: event.stage };
        case 'output': {
            const last = state.chunks.at(-1);
            const chunks =
                last?.stream === event.stream
                    ? [...state.chunks.slice(0, -1), { stream: event.stream, data: last.data + event.data }]
                    : [...state.chunks, { stream: event.stream, data: event.data }];
            return { ...state, chunks };
        }
        case 'formatted':
            return { ...state, formatted: event.files.length };
        case 'exited':
            return { ...state, phase: 'finished', exit: event };
        case 'failed': {
            const { type: _, ...failure } = event;
            return { ...state, phase: 'finished', failure };
        }
    }
}

/** A one-line summary of how the run ended, or what it's doing. */
export function describe(state: RunState): string {
    switch (state.phase) {
        case 'idle':
            return '';
        case 'submitting':
        case 'queued':
            return 'Queued…';
        case 'building':
            if (state.mode === 'clippy') return 'Running Clippy…';
            if (state.mode === 'format') return 'Formatting…';
            return 'Building…';
        case 'running':
            return state.mode === 'test' ? 'Testing…' : 'Running…';
        case 'finished': {
            const exit = state.exit;
            if (!exit) return 'Failed';
            const seconds = `${(exit.duration_ms / 1000).toFixed(1)}s`;
            if (exit.cancelled) return `Stopped after ${seconds}`;
            if (exit.timed_out)
                return `Timed out ${exit.stage === 'building' ? 'building' : 'running'} after ${seconds}`;
            if (state.mode === 'clippy') {
                if (exit.code !== 0) return `Clippy found errors in ${seconds}`;
                const warnings = clippyWarnings(state);
                if (warnings === 0) return `Clippy: no warnings in ${seconds}`;
                return `Clippy: ${warnings} ${warnings === 1 ? 'warning' : 'warnings'} in ${seconds}`;
            }
            if (state.mode === 'format') {
                if (exit.code !== 0) return `rustfmt failed in ${seconds}`;
                const changed = state.formatted ?? 0;
                if (changed === 0) return 'Already formatted';
                return `Formatted ${changed} ${changed === 1 ? 'file' : 'files'} in ${seconds}`;
            }
            if (exit.stage === 'building' && exit.code !== 0) return `Build failed in ${seconds}`;
            return `Exited with code ${exit.code ?? '?'} in ${seconds}`;
        }
    }
}

export type Tone = 'neutral' | 'progress' | 'success' | 'warning' | 'danger';

/** How the status line is coloured: always alongside describe()'s words, never instead of them. */
export function tone(state: RunState): Tone {
    if (state.phase === 'idle') return 'neutral';
    if (state.phase !== 'finished') return 'progress';
    const exit = state.exit;
    if (!exit) return 'danger';
    if (exit.cancelled) return 'neutral';
    if (exit.timed_out || exit.code !== 0) return 'danger';
    return state.mode === 'clippy' && clippyWarnings(state) > 0 ? 'warning' : 'success';
}

function clippyWarnings(state: RunState): number {
    return warningCount(new Transcript().update(state.chunks));
}

/** Laravel puts the CSRF token in the XSRF-TOKEN cookie; `fetch` has to send it back itself. */
function csrfToken(): string {
    const cookie = document.cookie.split('; ').find((entry) => entry.startsWith('XSRF-TOKEN='));
    return cookie ? decodeURIComponent(cookie.slice('XSRF-TOKEN='.length)) : '';
}

/** Body of `POST /runs`. */
export interface NewRun {
    mode: Mode;
    channel: Channel;
    files: ProjectFile[];
}

/** `POST /runs` responses: 202 with the run's id, or an error with the reason. */
interface Queued {
    run_id: string;
}

/** The body of a refused `POST /runs`: StoreError's message, from app/src/http/handlers/runs.rs. */
interface Refusal {
    message?: string;
}

async function post(url: string, body?: NewRun): Promise<Response> {
    return fetch(url, {
        method: 'POST',
        headers: {
            Accept: 'application/json',
            'Content-Type': 'application/json',
            'X-XSRF-TOKEN': csrfToken(),
        },
        body: body === undefined ? undefined : JSON.stringify(body),
    });
}

/** One run at a time: queues it, follows its events, and can stop it. */
export class RunSession {
    state = $state<RunState>(idle);

    #id: string | null = null;
    #source: EventSource | null = null;

    get busy(): boolean {
        return this.state.phase !== 'idle' && this.state.phase !== 'finished';
    }

    /** `onformatted` receives rustfmt's changed files in format mode. */
    async start(run: NewRun, onformatted?: (files: ProjectFile[]) => void): Promise<void> {
        if (this.busy) return;
        this.#close();
        this.state = { ...idle, phase: 'submitting', mode: run.mode };

        let response: Response;
        try {
            response = await post('/runs', run);
        } catch {
            this.state = reduce(this.state, { type: 'failed', reason: 'unreachable' });
            return;
        }
        if (!response.ok) {
            const detail = await response
                .json()
                .then((body: Refusal) => body.message ?? null)
                .catch(() => null);
            this.state = reduce(this.state, { type: 'failed', reason: 'refused', detail });
            return;
        }

        const queued: Queued = await response.json();
        const id = queued.run_id;
        this.#id = id;
        // EventSource reconnects on its own after a dropped connection, sending Last-Event-ID so the
        // server resumes where it left off.
        const source = new EventSource(`/runs/${id}/events`);
        this.#source = source;
        source.addEventListener(RUN_EVENT, (message: MessageEvent<string>) => {
            if (this.#id !== id) return;
            const event: RunEvent = JSON.parse(message.data);
            this.state = reduce(this.state, event);
            if (event.type === 'formatted') onformatted?.(event.files);
            if (isFinal(event)) this.#close();
        });
    }

    async stop(): Promise<void> {
        if (!this.busy || !this.#id) return;
        await post(`/runs/${this.#id}/cancel`).catch(() => undefined);
    }

    clear(): void {
        if (!this.busy) this.state = idle;
    }

    #close(): void {
        this.#source?.close();
        this.#source = null;
    }
}
