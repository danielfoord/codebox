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
    /** Went past the memory limit: the run was stopped, with no exit code. */
    out_of_memory: boolean;
    truncated: boolean;
}

/** Why the platform couldn't finish a run: crates/domain's `RunFailure`. */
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

/** The server-sent event name a run's events arrive under: `RUN_EVENT` in app/src/http/handlers/runs.rs. */
export const RUN_EVENT = 'run';

/** Events from `GET /runs/{id}/events`, as defined in crates/domain. */
export type RunEvent =
    | { type: 'queued' }
    | { type: 'stage'; stage: Stage }
    | { type: 'output'; stream: OutputStream; data: string }
    | { type: 'formatted'; files: ProjectFile[] }
    | Exited
    | { type: 'failed'; reason: ServerFailure };

/** What the browser records itself, alongside the server's events: its own failures, and its connection. */
export type LocalEvent =
    | ({ type: 'failed' } & Failure)
    | { type: 'reconnecting' }
    /** The event stream is back; `after` is the id of the last event before it dropped, empty if none came. */
    | { type: 'resumed'; after: string };

export interface Chunk {
    stream: OutputStream;
    data: string;
    /** A line from the editor itself, not the program: where the output resumed after a dropped connection. */
    notice?: true;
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
    /** The event stream dropped and the browser is reconnecting; the run carries on in the sandbox. */
    reconnecting: boolean;
}

export const idle: RunState = {
    phase: 'idle',
    mode: null,
    chunks: [],
    exit: null,
    formatted: null,
    failure: null,
    reconnecting: false,
};

export function isFinal(event: RunEvent | LocalEvent): boolean {
    return event.type === 'exited' || event.type === 'failed';
}

/** Applies one event to a run's state. Pure, so the panel's behaviour is unit-tested without a server. */
export function reduce(state: RunState, event: RunEvent | LocalEvent): RunState {
    switch (event.type) {
        case 'queued':
            return { ...state, phase: 'queued' };
        case 'stage':
            return { ...state, phase: event.stage };
        case 'output': {
            const last = state.chunks.at(-1);
            const chunks =
                last?.stream === event.stream && !last.notice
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
            return { ...state, phase: 'finished', failure, reconnecting: false };
        }
        case 'reconnecting':
            return { ...state, reconnecting: true };
        case 'resumed': {
            const where = event.after ? ` after event ${event.after}` : '';
            const notice: Chunk = { stream: 'stdout', data: `· · · resumed${where}\n`, notice: true };
            return { ...state, reconnecting: false, chunks: [...state.chunks, notice] };
        }
    }
}

/** The status word for a run that failed: whether the code ran at all, as the States board words it. */
const failureStatus: Record<Failure['reason'], string> = {
    queue_full: 'Busy',
    queue_unavailable: 'Not run',
    unreachable: 'Not run',
    refused: 'Not run',
    sandbox_start: 'Not run',
    invalid_job: 'Not run',
    unpack: 'Not run',
    sandbox_crashed: 'Failed',
    format_unreadable: 'Failed',
    no_report: 'Failed',
};

/** A one-line summary of how the run ended, or what it's doing. */
export function describe(state: RunState): string {
    if (state.reconnecting && state.phase !== 'finished') return 'Reconnecting…';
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
            if (!exit) return state.failure ? failureStatus[state.failure.reason] : 'Failed';
            const seconds = `${(exit.duration_ms / 1000).toFixed(1)}s`;
            if (exit.cancelled) return `Stopped after ${seconds}`;
            if (exit.timed_out)
                return `Timed out ${exit.stage === 'building' ? 'building' : 'running'} after ${seconds}`;
            if (exit.out_of_memory)
                return `Out of memory ${exit.stage === 'building' ? 'building' : 'running'} after ${seconds}`;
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
    if (state.phase === 'idle' || state.reconnecting) return 'neutral';
    if (state.phase !== 'finished') return 'progress';
    const exit = state.exit;
    // A busy queue isn't an error: nothing went wrong, and trying again soon works.
    if (!exit) return state.failure?.reason === 'queue_full' ? 'progress' : 'danger';
    if (exit.cancelled) return 'neutral';
    if (exit.timed_out || exit.out_of_memory || exit.code !== 0) return 'danger';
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

const TOO_MANY_REQUESTS = 429;
const SERVICE_UNAVAILABLE = 503;

/**
 * Why `POST /runs` turned a run down, by status: StoreError's in app/src/http/handlers/runs.rs. A full queue is
 * 429 and unavailable runs 503; anything else (422) is the project's own problem, with the server's reason.
 */
async function refused(response: Response): Promise<LocalEvent> {
    if (response.status === TOO_MANY_REQUESTS) return { type: 'failed', reason: 'queue_full' };
    if (response.status === SERVICE_UNAVAILABLE) return { type: 'failed', reason: 'queue_unavailable' };
    const detail = await response
        .json()
        .then((body: Refusal) => body.message ?? null)
        .catch(() => null);
    return { type: 'failed', reason: 'refused', detail };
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
    // Raw: `reduce` returns a new state for every event and never mutates one, so there's nothing to proxy.
    state = $state.raw<RunState>(idle);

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
            this.state = reduce(this.state, await refused(response));
            return;
        }

        const queued: Queued = await response.json();
        const id = queued.run_id;
        this.#id = id;
        // EventSource reconnects on its own after a dropped connection, sending Last-Event-ID so the
        // server resumes where it left off.
        const source = new EventSource(`/runs/${id}/events`);
        this.#source = source;
        let lastEvent = '';
        source.addEventListener('error', () => {
            if (this.#id !== id || !this.busy) return;
            if (source.readyState === EventSource.CONNECTING) {
                this.state = reduce(this.state, { type: 'reconnecting' });
            } else {
                // The server answered with an error rather than the stream: EventSource gives up for good.
                this.state = reduce(this.state, { type: 'failed', reason: 'unreachable' });
                this.#close();
            }
        });
        source.addEventListener(RUN_EVENT, (message: MessageEvent<string>) => {
            if (this.#id !== id) return;
            if (this.state.reconnecting) this.state = reduce(this.state, { type: 'resumed', after: lastEvent });
            lastEvent = message.lastEventId;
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
