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

/** Events from `GET /runs/{id}/events`, as defined in crates/protocol. */
export type RunEvent =
    | { type: 'queued' }
    | { type: 'stage'; stage: Stage }
    | { type: 'output'; stream: OutputStream; data: string }
    | { type: 'formatted'; files: ProjectFile[] }
    | Exited
    | { type: 'failed'; message: string };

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
    error: string | null;
}

export const idle: RunState = { phase: 'idle', mode: null, chunks: [], exit: null, formatted: null, error: null };

export function isFinal(event: RunEvent): boolean {
    return event.type === 'exited' || event.type === 'failed';
}

/** Applies one event to a run's state. Pure, so the panel's behaviour is unit-tested without a server. */
export function reduce(state: RunState, event: RunEvent): RunState {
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
        case 'failed':
            return { ...state, phase: 'finished', error: event.message };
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
            if (state.mode === 'clippy')
                return exit.code === 0 ? `Clippy finished in ${seconds}` : `Clippy found errors in ${seconds}`;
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

export type Tone = 'neutral' | 'progress' | 'success' | 'danger';

/** How the status line is coloured: always alongside describe()'s words, never instead of them. */
export function tone(state: RunState): Tone {
    if (state.phase === 'idle') return 'neutral';
    if (state.phase !== 'finished') return 'progress';
    const exit = state.exit;
    if (!exit) return 'danger';
    if (exit.cancelled) return 'neutral';
    return exit.timed_out || exit.code !== 0 ? 'danger' : 'success';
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
            this.state = reduce(this.state, { type: 'failed', message: "Couldn't reach the server." });
            return;
        }
        if (!response.ok) {
            const message = await response
                .json()
                .then((body: Refusal) => body.message)
                .catch(() => undefined);
            this.state = reduce(this.state, {
                type: 'failed',
                message: message ?? `The run was refused (${response.status}).`,
            });
            return;
        }

        const queued: Queued = await response.json();
        const id = queued.run_id;
        this.#id = id;
        // EventSource reconnects on its own after a dropped connection, sending Last-Event-ID so the
        // server resumes where it left off.
        const source = new EventSource(`/runs/${id}/events`);
        this.#source = source;
        source.addEventListener('run', (message: MessageEvent<string>) => {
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
