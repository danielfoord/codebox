import type { Failure, RunState } from './run.svelte';

/**
 * The sandbox's limits, as crates/domain's `run::limits` (`BUILD`, `RUN`, `FORMAT`, `OUTPUT_BYTES`, `MEMORY_BYTES`)
 * sets them.
 */
export const BUILD_LIMIT_SECONDS = 45;
export const RUN_LIMIT_SECONDS = 10;
export const FORMAT_LIMIT_SECONDS = 10;
export const OUTPUT_LIMIT_KIB = 64;
export const MEMORY_LIMIT_GIB = 1;

/**
 * What the output panel says when a run couldn't start, couldn't finish, or lost its connection: the States
 * board's cards. A title, a sentence or two, and what can be done about it.
 */
export interface Card {
    title: string;
    body: string;
    /** Offers to run the same thing again, for failures that are worth retrying as they are. */
    retry: boolean;
    /** Text the server sent, shown in code: the part to notice first, then the rest. */
    detail?: { lead: string; rest: string };
}

const LIMITS = `Builds get ${BUILD_LIMIT_SECONDS} seconds and programs ${RUN_LIMIT_SECONDS}, with ${MEMORY_LIMIT_GIB} GiB of memory, then the sandbox is stopped. Output is capped at ${OUTPUT_LIMIT_KIB} KiB per stream.`;

/** Every failure's card. A `Record`, so a new reason can't ship without one. Refusals are worded separately. */
const cards: Record<Exclude<Failure['reason'], 'refused'>, Card> = {
    queue_full: {
        title: 'Every sandbox is busy',
        body: 'The run queue is full right now. Your code wasn’t run. Try again in a few seconds.',
        retry: true,
    },
    queue_unavailable: {
        title: 'Runs are unavailable',
        body: 'Codebox can’t reach its sandboxes right now. Your code wasn’t run. Try again shortly.',
        retry: true,
    },
    unreachable: {
        title: 'Couldn’t reach Codebox',
        body: 'Check your connection, then try again.',
        retry: true,
    },
    sandbox_start: {
        title: 'The sandbox didn’t start',
        body: 'Something went wrong on our side, not in your code. Your code wasn’t run.',
        retry: true,
    },
    sandbox_crashed: {
        title: 'The sandbox stopped unexpectedly',
        body: 'It failed while running your code, which isn’t necessarily your code’s fault.',
        retry: true,
    },
    unpack: {
        title: 'Your project couldn’t be unpacked',
        body: 'The sandbox couldn’t read the files it was sent.',
        retry: true,
    },
    format_unreadable: {
        title: 'rustfmt’s changes couldn’t be read',
        body: 'rustfmt ran, but what it sent back couldn’t be applied. Your files are unchanged.',
        retry: true,
    },
    no_report: {
        title: 'The run didn’t report back',
        body: 'It may have finished, but its result never arrived.',
        retry: true,
    },
    invalid_job: {
        title: 'The runner turned this project down',
        body: 'It couldn’t make sense of the run it was sent.',
        retry: true,
    },
};

const UNAVAILABLE_CRATES = 'unavailable crates: ';
const AVAILABLE = ' Available: ';

/** A refusal (422): the project itself can't run, so trying again as it is won't help. */
function refusal(detail: string | null): Card {
    if (detail?.startsWith(UNAVAILABLE_CRATES)) {
        const split = detail.indexOf(AVAILABLE);
        const lead = split === -1 ? detail : detail.slice(0, split);
        const rest = split === -1 ? '' : detail.slice(split + 1);
        const many = lead.slice(UNAVAILABLE_CRATES.length).includes(',');
        return {
            title: many ? 'Those crates aren’t available' : 'That crate isn’t available',
            body: 'Sandboxes have no network, so only pre-built crates work.',
            retry: false,
            detail: { lead, rest },
        };
    }
    return {
        title: 'This project can’t run',
        body: 'Fix what’s below, then run it again.',
        retry: false,
        detail: detail ? { lead: detail, rest: '' } : undefined,
    };
}

/** The card for a run's state, or `null` when its output speaks for itself. */
export function explain(state: RunState): Card | null {
    if (state.failure) {
        return state.failure.reason === 'refused' ? refusal(state.failure.detail) : cards[state.failure.reason];
    }
    if (state.reconnecting) {
        return {
            title: 'Connection dropped mid-run',
            body: 'Your run keeps going in the sandbox. When the connection is back, output picks up exactly where it stopped, with nothing missed.',
            retry: false,
        };
    }
    if (state.exit?.timed_out) {
        return { title: timeLimit(state), body: LIMITS, retry: false };
    }
    if (state.exit?.out_of_memory) {
        return { title: memoryLimit(state), body: LIMITS, retry: false };
    }
    return null;
}

function memoryLimit(state: RunState): string {
    const memory = `${MEMORY_LIMIT_GIB} GiB of memory`;
    if (state.exit?.stage === 'building') return `Builds get ${memory}`;
    return state.mode === 'test' ? `Tests get ${memory}` : `Programs get ${memory}`;
}

function timeLimit(state: RunState): string {
    if (state.mode === 'format') return `rustfmt gets ${FORMAT_LIMIT_SECONDS} seconds`;
    if (state.exit?.stage === 'building') return `Builds get ${BUILD_LIMIT_SECONDS} seconds`;
    return state.mode === 'test'
        ? `Tests get ${RUN_LIMIT_SECONDS} seconds`
        : `Programs get ${RUN_LIMIT_SECONDS} seconds`;
}
