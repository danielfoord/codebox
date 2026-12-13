import type { Chunk, OutputStream } from './run.svelte';

/**
 * How the output panel colours a line, as in the design's build-failed and Clippy screens: the program's
 * own output stands out, cargo's progress recedes, and rustc's diagnostics read like they do in a terminal.
 */
export type LineKind =
    /** The program's standard output. */
    | 'stdout'
    /** Anything else on standard error: the program's own `eprintln!`. */
    | 'stderr'
    /** cargo's `Compiling`, `Finished`, `Running` lines. */
    | 'progress'
    /** An error's headline, its `^^^` markers, and panics. */
    | 'error'
    /** A warning's headline and its `^^^` markers. */
    | 'warning'
    /** A diagnostic's quoted source line. */
    | 'source'
    /** The rest of a diagnostic: `-->` locations, bare `|` gutters, notes and help. */
    | 'context';

export interface Line {
    stream: OutputStream;
    text: string;
    kind: LineKind;
    /** Still waiting for its newline: the last line of a stream that's still writing. */
    partial: boolean;
}

type Level = 'error' | 'warning' | null;

const ERROR_HEADLINE = /^error(\[\w+\])?:/;
const WARNING_HEADLINE = /^warning(\[\w+\])?:/;
const PANIC = /^thread '.*' panicked at /;
// cargo right-aligns its status verbs in a 12-column field.
const PROGRESS =
    /^\s*(Compiling|Checking|Finished|Running|Fresh|Blocking|Doc-tests|Documenting|Executable|Locking|Updating|Downloaded|Downloading)\s/;
const LOCATION = /^\s*(-->|:::)\s/;
const SOURCE = /^\s*\d+\s*\|/;
const GUTTER = /^\s*\|/;
const NOTE = /^(\s*= )?(note|help)(\[\w+\])?:|^For more information about /;
const ELLIPSIS = /^\.\.\.$/;
const SUMMARY = /generated \d+ warnings?/;

/** Classifies one complete or partial standard-error line, given the diagnostic it may belong to. */
export function classify(text: string, level: Level): { kind: LineKind; level: Level } {
    if (ERROR_HEADLINE.test(text)) return { kind: 'error', level: 'error' };
    if (WARNING_HEADLINE.test(text)) return { kind: 'warning', level: 'warning' };
    if (PANIC.test(text)) return { kind: 'error', level: null };
    if (PROGRESS.test(text)) return { kind: 'progress', level: null };
    if (NOTE.test(text)) return { kind: 'context', level };
    if (text.trim() === '') return { kind: 'stderr', level: null };
    if (level === null) return { kind: 'stderr', level };
    if (LOCATION.test(text) || ELLIPSIS.test(text.trim())) return { kind: 'context', level };
    if (SOURCE.test(text)) return { kind: 'source', level };
    if (GUTTER.test(text)) return { kind: text.includes('^') ? level : 'context', level };
    return { kind: 'stderr', level };
}

interface Open {
    index: number;
    /** The diagnostic in progress when the line started. */
    level: Level;
}

/**
 * Splits a run's output into classified lines. It is fed the run's growing chunk list and only reads what's
 * new, so streaming stays linear. The run's reducer appends to the last chunk while the stream is the same,
 * and keeps every earlier chunk as it was, so what's new is the rest of the chunk read last plus any after it.
 * Each run starts with no output, which starts the transcript over.
 */
export class Transcript {
    #lines: Line[] = [];
    /** The chunk read last, how much of it was read, and the chunk before it. */
    #index = 0;
    #offset = 0;
    #previous: Chunk | undefined;
    #open: Record<OutputStream, Open | null> = { stdout: null, stderr: null };
    #level: Level = null;

    update(chunks: Chunk[]): Line[] {
        const tail = chunks[this.#index];
        if (
            chunks.length === 0 ||
            (this.#offset > 0 && (!tail || tail.data.length < this.#offset)) ||
            (this.#index > 0 && chunks[this.#index - 1] !== this.#previous)
        ) {
            this.#reset();
        }
        for (let index = this.#index; index < chunks.length; index++) {
            const { stream, data, notice } = chunks[index];
            const unread = index === this.#index ? data.slice(this.#offset) : data;
            if (notice) this.#note(unread);
            else this.#add(stream, unread);
        }
        if (chunks.length > 0) {
            this.#index = chunks.length - 1;
            this.#offset = chunks[this.#index].data.length;
            this.#previous = chunks[this.#index - 1];
        }
        return [...this.#lines];
    }

    #reset(): void {
        this.#lines = [];
        this.#index = 0;
        this.#offset = 0;
        this.#previous = undefined;
        this.#open = { stdout: null, stderr: null };
        this.#level = null;
    }

    /** The editor's own line, such as where output resumed: muted, and apart from the program's lines. */
    #note(text: string): void {
        if (text === '') return;
        this.#lines.push({ stream: 'stdout', text: text.trimEnd(), kind: 'context', partial: false });
    }

    #add(stream: OutputStream, data: string): void {
        if (data === '') return;
        const pieces = data.split('\n');
        pieces.forEach((piece, index) => {
            const last = index === pieces.length - 1;
            const open = this.#open[stream];
            if (index === 0 && open) {
                this.#write(open, this.#lines[open.index].text + piece, stream, last);
            } else if (!last || piece !== '') {
                // A trailing newline completes the line before it without starting an empty one.
                const started = { index: this.#lines.length, level: this.#level };
                this.#lines.push({ stream, text: '', kind: 'stdout', partial: true });
                this.#write(started, piece, stream, last);
                this.#open[stream] = started;
            }
            if (!last) this.#open[stream] = null;
        });
    }

    #write(open: Open, text: string, stream: OutputStream, last: boolean): void {
        // Only the last piece of a chunk can still be waiting for its newline.
        const partial = last;
        if (stream === 'stdout') {
            this.#lines[open.index] = { stream, text, kind: 'stdout', partial };
            return;
        }
        const { kind, level } = classify(text, open.level);
        this.#lines[open.index] = { stream, text, kind, partial };
        this.#level = level;
    }
}

/** Clippy's and rustc's warnings, not counting cargo's `generated N warnings` summary. */
export function warningCount(lines: Line[]): number {
    return lines.filter(
        (line) => line.kind === 'warning' && WARNING_HEADLINE.test(line.text) && !SUMMARY.test(line.text),
    ).length;
}
