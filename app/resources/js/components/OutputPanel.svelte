<script lang="ts">
    import { describe, failureMessage, tone, type RunState, type Tone } from '../lib/run.svelte';

    interface Props {
        run: RunState;
        onclear: () => void;
    }

    let { run, onclear }: Props = $props();

    const colours: Record<Tone, string> = {
        neutral: 'text-fg-soft',
        progress: 'text-accent',
        success: 'text-success',
        danger: 'text-danger',
    };

    let output = $state<HTMLPreElement>();
    const status = $derived(describe(run));
    const colour = $derived(colours[tone(run)]);

    // Keep the newest output in view while a run streams.
    $effect(() => {
        void run.chunks;
        if (output) output.scrollTop = output.scrollHeight;
    });
</script>

<div class="flex h-full flex-col bg-panel">
    <div class="flex h-[38px] shrink-0 items-center gap-3.5 border-b border-line px-4">
        <span class="text-[11px] font-semibold tracking-[0.08em] text-muted">OUTPUT</span>
        {#if status}
            <span class="flex items-center gap-2 text-[13px] font-medium {colour}" role="status">
                <span class={['size-2 rounded-full bg-current', tone(run) === 'progress' && 'animate-pulse']}></span>
                {status}
            </span>
        {/if}
        {#if run.phase === 'finished'}
            <button type="button" class="ml-auto rounded px-2 py-1 text-xs text-muted hover:bg-hover hover:text-fg" onclick={onclear}>
                Clear
            </button>
        {/if}
    </div>
    <pre
        bind:this={output}
        class="min-h-0 flex-1 overflow-auto px-4 py-3 font-mono text-[13px] leading-[21px] whitespace-pre-wrap"
        aria-live="polite">{#if run.phase === 'idle'}<span class="font-sans text-muted"
                >Run your project to see its output here. <kbd class="font-sans text-fg-soft">Ctrl/⌘ + Enter</kbd> runs from anywhere.</span
            >{:else}{#each run.chunks as chunk, index (index)}<span class={chunk.stream === 'stderr' ? 'text-fg-soft' : 'text-fg'}
                    >{chunk.data}</span
                >{/each}{#if run.failure}<span class="text-danger">{failureMessage(run.failure)}</span>{/if}{#if run.exit?.truncated}<span class="text-warning"
                    >{'\n'}[output truncated at 64 KiB per stream]</span
                >{/if}{/if}</pre>
</div>
