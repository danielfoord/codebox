<script lang="ts">
    import { describe, type RunState } from '../lib/run.svelte';

    interface Props {
        run: RunState;
        onclear: () => void;
    }

    let { run, onclear }: Props = $props();

    let output = $state<HTMLPreElement>();
    const status = $derived(describe(run));
    const failed = $derived(
        run.error !== null ||
            (run.exit !== null && (run.exit.code !== 0 || run.exit.timed_out || run.exit.cancelled)),
    );

    // Keep the newest output in view while a run streams.
    $effect(() => {
        void run.chunks;
        if (output) output.scrollTop = output.scrollHeight;
    });
</script>

<div class="flex h-full flex-col bg-zinc-950">
    <div class="flex items-center gap-3 border-b border-zinc-800 px-3 py-1.5 text-xs">
        <span class="font-medium tracking-wide text-zinc-500 uppercase">Output</span>
        {#if status}
            <span class={failed ? 'text-red-400' : run.phase === 'finished' ? 'text-emerald-400' : 'text-zinc-400'} role="status">
                {status}
            </span>
        {/if}
        {#if run.phase === 'finished'}
            <button type="button" class="ml-auto text-zinc-500 hover:text-zinc-300" onclick={onclear}>Clear</button>
        {/if}
    </div>
    <pre bind:this={output} class="min-h-0 flex-1 overflow-auto p-3 font-mono text-sm whitespace-pre-wrap" aria-live="polite">{#if run.phase === 'idle'}<span class="text-zinc-500">Run your project to see its output here.</span>{:else}{#each run.chunks as chunk, index (index)}<span class={chunk.stream === 'stderr' ? 'text-zinc-400' : 'text-zinc-100'}>{chunk.data}</span>{/each}{#if run.error}<span class="text-red-400">{run.error}</span>{/if}{#if run.exit?.truncated}<span class="text-amber-400">{'\n'}[output truncated at 64 KiB per stream]</span>{/if}{/if}</pre>
</div>
