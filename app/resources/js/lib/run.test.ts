import { describe as group, expect, it } from 'vite-plus/test';

import { describe, idle, isFinal, reduce, tone, type LocalEvent, type RunEvent, type RunState } from './run.svelte';

const exited = (overrides: Partial<Extract<RunEvent, { type: 'exited' }>> = {}): RunEvent => ({
    type: 'exited',
    stage: 'running',
    code: 0,
    duration_ms: 412,
    timed_out: false,
    cancelled: false,
    out_of_memory: false,
    truncated: false,
    ...overrides,
});

function play(
    events: (RunEvent | LocalEvent)[],
    start: RunState = { ...idle, phase: 'submitting', mode: 'run' },
): RunState {
    return events.reduce(reduce, start);
}

group('reduce', () => {
    it('follows a run through its stages', () => {
        expect(play([{ type: 'queued' }]).phase).toBe('queued');
        expect(play([{ type: 'queued' }, { type: 'stage', stage: 'building' }]).phase).toBe('building');
        expect(play([{ type: 'stage', stage: 'running' }]).phase).toBe('running');

        const done = play([{ type: 'queued' }, { type: 'stage', stage: 'running' }, exited()]);
        expect(done.phase).toBe('finished');
        expect(done.exit?.code).toBe(0);
    });

    it('merges consecutive output on the same stream and keeps the interleaving', () => {
        const state = play([
            { type: 'output', stream: 'stderr', data: '   Compiling…\n' },
            { type: 'output', stream: 'stdout', data: 'one\n' },
            { type: 'output', stream: 'stdout', data: 'two\n' },
            { type: 'output', stream: 'stderr', data: 'warn\n' },
        ]);
        expect(state.chunks).toEqual([
            { stream: 'stderr', data: '   Compiling…\n' },
            { stream: 'stdout', data: 'one\ntwo\n' },
            { stream: 'stderr', data: 'warn\n' },
        ]);
    });

    it('records platform failures as errors', () => {
        const state = play([{ type: 'queued' }, { type: 'failed', reason: 'sandbox_start' }]);
        expect(state.phase).toBe('finished');
        expect(state.failure).toEqual({ reason: 'sandbox_start' });
        expect(state.exit).toBeNull();
    });

    it('knows which events end a run', () => {
        expect(isFinal(exited())).toBe(true);
        expect(isFinal({ type: 'failed', reason: 'no_report' })).toBe(true);
        expect(isFinal({ type: 'queued' })).toBe(false);
        expect(isFinal({ type: 'output', stream: 'stdout', data: '' })).toBe(false);
    });
});

group('describe', () => {
    it('summarises progress and outcomes', () => {
        expect(describe(idle)).toBe('');
        expect(describe(play([{ type: 'queued' }]))).toBe('Queued…');
        expect(describe(play([{ type: 'stage', stage: 'building' }]))).toBe('Building…');
        expect(describe(play([{ type: 'stage', stage: 'running' }], { ...idle, mode: 'test' }))).toBe('Testing…');
        expect(describe(play([exited()]))).toBe('Exited with code 0 in 0.4s');
        expect(describe(play([exited({ stage: 'building', code: 101 })]))).toBe('Build failed in 0.4s');
        expect(describe(play([exited({ code: null, timed_out: true, duration_ms: 10_200 })]))).toBe(
            'Timed out running after 10.2s',
        );
        expect(describe(play([exited({ code: null, out_of_memory: true, duration_ms: 2_300 })]))).toBe(
            'Out of memory running after 2.3s',
        );
        expect(describe(play([exited({ code: null, cancelled: true, duration_ms: 1_500 })]))).toBe(
            'Stopped after 1.5s',
        );
        expect(describe(play([{ type: 'failed', reason: 'queue_full' }]))).toBe('Busy');
    });

    it('describes clippy and format runs', () => {
        const clippy: RunState = { ...idle, phase: 'submitting', mode: 'clippy' };
        const format: RunState = { ...idle, phase: 'submitting', mode: 'format' };
        const building: RunEvent = { type: 'stage', stage: 'building' };
        const formatted: RunEvent = { type: 'formatted', files: [{ path: 'src/main.rs', content: '' }] };

        expect(describe(play([building], clippy))).toBe('Running Clippy…');
        expect(describe(play([exited({ stage: 'building' })], clippy))).toBe('Clippy: no warnings in 0.4s');
        const warned = play(
            [
                { type: 'output', stream: 'stderr', data: 'warning: equality checks against true are unnecessary\n' },
                {
                    type: 'output',
                    stream: 'stderr',
                    data: 'warning: `playground` (bin "playground") generated 1 warning\n',
                },
                exited({ stage: 'building' }),
            ],
            clippy,
        );
        expect(describe(warned)).toBe('Clippy: 1 warning in 0.4s');
        expect(tone(warned)).toBe('warning');
        expect(describe(play([exited({ stage: 'building', code: 101 })], clippy))).toBe('Clippy found errors in 0.4s');

        expect(describe(play([building], format))).toBe('Formatting…');
        expect(describe(play([formatted, exited({ stage: 'building' })], format))).toBe('Formatted 1 file in 0.4s');
        expect(describe(play([{ type: 'formatted', files: [] }, exited({ stage: 'building' })], format))).toBe(
            'Already formatted',
        );
        expect(describe(play([exited({ stage: 'building', code: 1 })], format))).toBe('rustfmt failed in 0.4s');
    });
});

group('tone', () => {
    it('colours progress, success, failure and stops', () => {
        expect(tone(idle)).toBe('neutral');
        expect(tone(play([{ type: 'queued' }]))).toBe('progress');
        expect(tone(play([{ type: 'stage', stage: 'running' }]))).toBe('progress');
        expect(tone(play([exited()]))).toBe('success');
        expect(tone(play([exited({ stage: 'building', code: 101 })]))).toBe('danger');
        expect(tone(play([exited({ code: null, timed_out: true })]))).toBe('danger');
        expect(tone(play([exited({ code: null, out_of_memory: true })]))).toBe('danger');
        expect(tone(play([exited({ code: null, cancelled: true })]))).toBe('neutral');
        // A busy queue isn't an error.
        expect(tone(play([{ type: 'failed', reason: 'queue_full' }]))).toBe('progress');
        expect(tone(play([{ type: 'failed', reason: 'sandbox_crashed' }]))).toBe('danger');
    });
});

group('failures and the connection', () => {
    const running: RunEvent = { type: 'stage', stage: 'running' };

    it('words a failed run as the States board does', () => {
        expect(describe(play([{ type: 'failed', reason: 'queue_full' }]))).toBe('Busy');
        expect(describe(play([{ type: 'failed', reason: 'refused', detail: null }]))).toBe('Not run');
        expect(describe(play([running, { type: 'failed', reason: 'sandbox_crashed' }]))).toBe('Failed');
    });

    it('shows a dropped connection, then marks where the output resumed', () => {
        const dropped = play([
            running,
            { type: 'output', stream: 'stdout', data: 'tick 3\n' },
            { type: 'reconnecting' },
        ]);
        expect(describe(dropped)).toBe('Reconnecting…');
        expect(tone(dropped)).toBe('neutral');

        const resumed = play(
            [
                { type: 'resumed', after: '41' },
                { type: 'output', stream: 'stdout', data: 'tick 4\n' },
            ],
            dropped,
        );
        expect(resumed.reconnecting).toBe(false);
        expect(describe(resumed)).toBe('Running…');
        expect(resumed.chunks.map((chunk) => chunk.data)).toEqual([
            'tick 3\n',
            '· · · resumed after event 41\n',
            'tick 4\n',
        ]);
    });
});
