<script lang="ts">
    import { explain, OUTPUT_LIMIT_KIB } from '../lib/failures';
    import { Transcript, type LineKind } from '../lib/output';
    import { describe, tone, type RunState, type Tone } from '../lib/run.svelte';

    interface Props {
        run: RunState;
        onclear: () => void;
        /** Runs the same thing again, from a failure card. */
        onretry: () => void;
    }

    let { run, onclear, onretry }: Props = $props();

    const colours: Record<Tone, string> = {
        neutral: 'text-fg-soft',
        progress: 'text-accent',
        success: 'text-success',
        warning: 'text-warning',
        danger: 'text-danger',
    };

    // The design's build-failed and Clippy screens.
    const lineColours: Record<LineKind, string> = {
        stdout: 'text-fg',
        stderr: 'text-fg-soft',
        progress: 'text-muted',
        error: 'text-danger-text',
        warning: 'text-warning-text',
        source: 'text-fg-soft',
        context: 'text-muted',
    };

    const transcript = new Transcript();
    const lines = $derived(transcript.update(run.chunks));
    const streaming = $derived(run.phase === 'running');

    let output = $state<HTMLElement>();
    const card = $derived(explain(run));
    const status = $derived(describe(run));
    const colour = $derived(colours[tone(run)]);

    // Keep the newest output in view while a run streams.
    $effect(() => {
        void lines;
        if (output) output.scrollTop = output.scrollHeight;
    });
</script>

<div class="flex h-full flex-col bg-panel">
    <div class="flex h-[38px] shrink-0 items-center gap-3.5 border-b border-line px-4">
        <span class="text-[11px] font-semibold tracking-[0.08em] text-muted">OUTPUT</span>
        {#if status}
            <span class="flex items-center gap-2 text-[13px] font-medium {colour}" role="status">
                <span
                    class={[
                        'size-2 rounded-full',
                        // Reconnecting has a hollow dot: nothing is wrong with the run, only with the connection.
                        run.reconnecting ? 'border-2 border-muted' : 'bg-current',
                        tone(run) === 'progress' && run.phase !== 'finished' && 'animate-pulse',
                    ]}
                ></span>
                {status}
            </span>
        {/if}
        {#if streaming}
            <span class="ml-auto text-xs text-muted">{run.chunks.at(-1)?.stream ?? 'stdout'} · streaming</span>
        {:else if run.phase === 'finished'}
            <button type="button" class="ml-auto rounded px-2 py-1 text-xs text-muted hover:bg-hover hover:text-fg" onclick={onclear}>
                Clear
            </button>
        {/if}
    </div>
    <!-- The card stays in view; only the output under it scrolls, so following the newest output can't hide it. -->
    <div class="flex min-h-0 flex-1 flex-col gap-3 px-4 py-3" aria-live="polite">
        {#if card}
            <div class="flex max-w-[64ch] shrink-0 flex-col items-start gap-2">
                <h2 class="font-display text-[22px] leading-tight font-semibold text-fg">{card.title}</h2>
                <p class="text-sm leading-[1.55] text-muted">{card.body}</p>
                {#if card.detail}
                    <p
                        class="mt-1 w-full rounded-lg border border-line bg-surface p-3 font-mono text-[13px] leading-[21px] text-danger-text"
                    >
                        {card.detail.lead}{#if card.detail.rest}{' '}<span class="text-fg-soft">{card.detail.rest}</span>{/if}
                    </p>
                {/if}
                {#if card.retry}
                    <button
                        type="button"
                        class="mt-1 h-11 rounded-[10px] border border-line-strong bg-raised px-4 font-medium text-fg-soft hover:bg-hover md:h-[34px] md:rounded-lg md:px-3"
                        onclick={onretry}>Try again</button
                    >
                {/if}
            </div>
        {/if}
        {#if run.phase === 'idle'}
            <p class="text-muted">
                Run your project to see its output here. <kbd class="font-sans text-fg-soft">Ctrl/⌘ + Enter</kbd> runs from
                anywhere.
            </p>
        {:else if lines.length > 0 || streaming || run.exit?.truncated}
            <pre
                bind:this={output}
                class={[
                    'min-h-0 flex-1 overflow-auto font-mono text-[13px] leading-[21px] whitespace-pre-wrap [font-variant-ligatures:none]',
                    card && 'rounded-lg border border-line bg-surface p-3',
                ]}>{#each lines as line, index (index)}<span class={lineColours[line.kind]}>{line.text}</span
                    >{#if !line.partial || index < lines.length - 1}{'\n'}{/if}{/each}{#if streaming}<span
                        class="text-ember"
                        aria-hidden="true">▍</span
                    >{/if}{#if run.exit?.truncated}<span class="text-warning-text"
                        >{'\n'}[output truncated at {OUTPUT_LIMIT_KIB} KiB per stream]</span
                    >{/if}</pre>
        {/if}
    </div>
</div>
