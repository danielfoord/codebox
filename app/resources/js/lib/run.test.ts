import { describe as group, expect, it } from 'vite-plus/test';

import { describe, idle, isFinal, reduce, tone, type RunEvent, type RunState } from './run.svelte';

const exited = (overrides: Partial<Extract<RunEvent, { type: 'exited' }>> = {}): RunEvent => ({
    type: 'exited',
    stage: 'running',
    code: 0,
    duration_ms: 412,
    timed_out: false,
    cancelled: false,
    truncated: false,
    ...overrides,
});

function play(events: RunEvent[], start: RunState = { ...idle, phase: 'submitting', mode: 'run' }): RunState {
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
        const state = play([{ type: 'queued' }, { type: 'failed', message: 'the sandbox failed to start' }]);
        expect(state.phase).toBe('finished');
        expect(state.error).toBe('the sandbox failed to start');
        expect(state.exit).toBeNull();
    });

    it('knows which events end a run', () => {
        expect(isFinal(exited())).toBe(true);
        expect(isFinal({ type: 'failed', message: '' })).toBe(true);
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
        expect(describe(play([exited({ code: null, cancelled: true, duration_ms: 1_500 })]))).toBe(
            'Stopped after 1.5s',
        );
        expect(describe(play([{ type: 'failed', message: 'x' }]))).toBe('Failed');
    });

    it('describes clippy and format runs', () => {
        const clippy: RunState = { ...idle, phase: 'submitting', mode: 'clippy' };
        const format: RunState = { ...idle, phase: 'submitting', mode: 'format' };
        const building: RunEvent = { type: 'stage', stage: 'building' };
        const formatted: RunEvent = { type: 'formatted', files: [{ path: 'src/main.rs', content: '' }] };

        expect(describe(play([building], clippy))).toBe('Running Clippy…');
        expect(describe(play([exited({ stage: 'building' })], clippy))).toBe('Clippy finished in 0.4s');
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
        expect(tone(play([exited({ code: null, cancelled: true })]))).toBe('neutral');
        expect(tone(play([{ type: 'failed', message: 'x' }]))).toBe('danger');
    });
});
