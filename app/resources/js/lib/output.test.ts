import { describe as group, expect, it } from 'vite-plus/test';

import { Transcript, warningCount, type LineKind } from './output';
import { idle, reduce, type Chunk, type RunState } from './run.svelte';

const stderr = (data: string): Chunk => ({ stream: 'stderr', data });
const stdout = (data: string): Chunk => ({ stream: 'stdout', data });

function kinds(chunks: Chunk[]): [LineKind, string][] {
    return new Transcript().update(chunks).map((line) => [line.kind, line.text]);
}

group('Transcript', () => {
    it('colours a build failure as the design does', () => {
        const failure = [
            '   Compiling playground v0.1.0 (/playground)',
            'error[E0308]: mismatched types',
            ' --> src/main.rs:4:22',
            '  |',
            '4 |     let count: u32 = "three";',
            '  |                ---   ^^^^^^^ expected `u32`, found `&str`',
            '  |                |',
            '  |                expected due to this',
            '',
            'For more information about this error, try `rustc --explain E0308`.',
            'error: could not compile `playground` (bin "playground") due to 1 previous error',
            '',
        ].join('\n');
        expect(kinds([stderr(failure)])).toEqual([
            ['progress', '   Compiling playground v0.1.0 (/playground)'],
            ['error', 'error[E0308]: mismatched types'],
            ['context', ' --> src/main.rs:4:22'],
            ['context', '  |'],
            ['source', '4 |     let count: u32 = "three";'],
            ['error', '  |                ---   ^^^^^^^ expected `u32`, found `&str`'],
            ['context', '  |                |'],
            ['context', '  |                expected due to this'],
            ['stderr', ''],
            ['context', 'For more information about this error, try `rustc --explain E0308`.'],
            ['error', 'error: could not compile `playground` (bin "playground") due to 1 previous error'],
        ]);
    });

    it('marks a warning in the warning colour, its notes as context', () => {
        const warning = [
            'warning: equality checks against true are unnecessary',
            ' --> src/main.rs:3:8',
            '3 |     if ready == true {',
            '  |        ^^^^^^^^^^^^^ help: try simplifying it as shown: `ready`',
            '  = note: `#[warn(clippy::bool_comparison)]` on by default',
            '',
        ].join('\n');
        expect(kinds([stderr(warning)]).map(([kind]) => kind)).toEqual([
            'warning',
            'context',
            'source',
            'warning',
            'context',
        ]);
    });

    it("keeps the program's own output plain, and shows panics as errors", () => {
        expect(
            kinds([
                stderr('    Finished `dev` profile in 0.31s\n     Running `target/debug/playground`\n'),
                stdout('Hello, Codebox!\n'),
                stderr('  | not a diagnostic\n'),
                stderr("thread 'main' panicked at src/main.rs:2:5:\n"),
            ]),
        ).toEqual([
            ['progress', '    Finished `dev` profile in 0.31s'],
            ['progress', '     Running `target/debug/playground`'],
            ['stdout', 'Hello, Codebox!'],
            ['stderr', '  | not a diagnostic'],
            ['error', "thread 'main' panicked at src/main.rs:2:5:"],
        ]);
    });

    it('joins lines split across chunks, per stream', () => {
        expect(kinds([stdout('tick'), stderr('err'), stdout(' 1\ntick 2'), stderr('or: boom\n')])).toEqual([
            ['stdout', 'tick 1'],
            ['error', 'error: boom'],
            ['stdout', 'tick 2'],
        ]);
    });

    it('follows output as the run reducer merges it, and starts over for a new run', () => {
        const transcript = new Transcript();
        let state: RunState = { ...idle, phase: 'running', mode: 'run' };
        const write = (stream: Chunk['stream'], data: string) => {
            state = reduce(state, { type: 'output', stream, data });
            return transcript.update(state.chunks);
        };
        expect(write('stdout', 'tick 1\ntick')).toEqual([
            { stream: 'stdout', text: 'tick 1', kind: 'stdout', partial: false },
            { stream: 'stdout', text: 'tick', kind: 'stdout', partial: true },
        ]);
        write('stdout', ' 2\n');
        write('stderr', 'warning: unused\n');
        expect(write('stdout', 'tick 3\n').map((line) => line.text)).toEqual([
            'tick 1',
            'tick 2',
            'warning: unused',
            'tick 3',
        ]);
        expect(transcript.update([])).toEqual([]);
        expect(transcript.update([{ stream: 'stdout', data: 'again\n' }]).map((line) => line.text)).toEqual(['again']);
    });

    it("counts warnings, not cargo's summary of them", () => {
        const lines = new Transcript().update([
            stderr('warning: unused variable: `x`\nwarning: `playground` (bin "playground") generated 1 warning\n'),
        ]);
        expect(warningCount(lines)).toBe(1);
    });
});
