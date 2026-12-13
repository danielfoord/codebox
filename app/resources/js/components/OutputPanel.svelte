<script lang="ts">
    import { Transcript, type LineKind } from '../lib/output';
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

    let output = $state<HTMLPreElement>();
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
                <span class={['size-2 rounded-full bg-current', tone(run) === 'progress' && 'animate-pulse']}></span>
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
    <pre
        bind:this={output}
        class="min-h-0 flex-1 overflow-auto px-4 py-3 font-mono text-[13px] leading-[21px] whitespace-pre-wrap [font-variant-ligatures:none]"
        aria-live="polite">{#if run.phase === 'idle'}<span class="font-sans text-muted"
                >Run your project to see its output here. <kbd class="font-sans text-fg-soft">Ctrl/⌘ + Enter</kbd> runs from anywhere.</span
            >{:else}{#each lines as line, index (index)}<span class={lineColours[line.kind]}>{line.text}</span
                >{#if !line.partial || index < lines.length - 1}{'\n'}{/if}{/each}{#if streaming}<span class="text-ember" aria-hidden="true">▍</span
                >{/if}{#if run.failure}<span class="text-danger-text">{failureMessage(run.failure)}</span>{/if}{#if run.exit?.truncated}<span
                    class="text-warning-text">{'\n'}[output truncated at 64 KiB per stream]</span
                >{/if}{/if}</pre>
</div>
