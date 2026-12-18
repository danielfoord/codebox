import { describe as group, expect, it } from 'vite-plus/test';

import { explain } from './failures';
import { idle, type Exited, type Failure, type RunState } from './run.svelte';

const failed = (failure: Failure): RunState => ({ ...idle, phase: 'finished', mode: 'run', failure });
const stopped = (
    stage: Exited['stage'],
    mode: RunState['mode'],
    why: Pick<Exited, 'timed_out' | 'out_of_memory'>,
): RunState => ({
    ...idle,
    phase: 'finished',
    mode,
    exit: {
        type: 'exited',
        stage,
        code: null,
        duration_ms: 10_000,
        cancelled: false,
        truncated: false,
        ...why,
    },
});
const timedOut = (stage: Exited['stage'], mode: RunState['mode'] = 'run'): RunState =>
    stopped(stage, mode, { timed_out: true, out_of_memory: false });
const outOfMemory = (stage: Exited['stage'], mode: RunState['mode'] = 'run'): RunState =>
    stopped(stage, mode, { timed_out: false, out_of_memory: true });

group('explain', () => {
    it('offers to try again when the queue is full', () => {
        expect(explain(failed({ reason: 'queue_full' }))).toEqual({
            title: 'Every sandbox is busy',
            body: 'The run queue is full right now. Your code wasn’t run. Try again in a few seconds.',
            retry: true,
        });
    });

    it('names unavailable crates and lists the ones that work, without offering to try again', () => {
        const card = explain(
            failed({ reason: 'refused', detail: 'unavailable crates: evil_crate. Available: anyhow, rand' }),
        );
        expect(card).toMatchObject({
            title: 'That crate isn’t available',
            retry: false,
            detail: { lead: 'unavailable crates: evil_crate.', rest: 'Available: anyhow, rand' },
        });
        const many = explain(failed({ reason: 'refused', detail: 'unavailable crates: a, b. Available: rand' }));
        expect(many?.title).toBe('Those crates aren’t available');
    });

    it("shows any other refusal's reason as it came", () => {
        expect(explain(failed({ reason: 'refused', detail: 'src/main.rs is required' }))).toMatchObject({
            title: 'This project can’t run',
            retry: false,
            detail: { lead: 'src/main.rs is required', rest: '' },
        });
    });

    it('explains the time limit that stopped the run', () => {
        expect(explain(timedOut('running'))?.title).toBe('Programs get 10 seconds');
        expect(explain(timedOut('running', 'test'))?.title).toBe('Tests get 10 seconds');
        expect(explain(timedOut('building'))?.title).toBe('Builds get 45 seconds');
        expect(explain(timedOut('building', 'format'))?.title).toBe('rustfmt gets 10 seconds');
        expect(explain(timedOut('running'))?.body).toBe(
            'Builds get 45 seconds and programs 10, with 1 GiB of memory, then the sandbox is stopped. Output is capped at 64 KiB per stream.',
        );
    });

    it('explains the memory limit that stopped the run', () => {
        expect(explain(outOfMemory('running'))?.title).toBe('Programs get 1 GiB of memory');
        expect(explain(outOfMemory('running', 'test'))?.title).toBe('Tests get 1 GiB of memory');
        expect(explain(outOfMemory('building'))?.title).toBe('Builds get 1 GiB of memory');
        expect(explain(outOfMemory('running'))?.retry).toBe(false);
    });

    it('reassures while the connection is down, and says nothing when the output speaks for itself', () => {
        expect(explain({ ...idle, phase: 'running', mode: 'run', reconnecting: true })?.title).toBe(
            'Connection dropped mid-run',
        );
        expect(explain({ ...idle, phase: 'running', mode: 'run' })).toBeNull();
        expect(explain(idle)).toBeNull();
    });
});
