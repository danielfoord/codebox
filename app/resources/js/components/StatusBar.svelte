<script lang="ts">
    import { getEditor } from '../lib/editor.svelte';

    const editor = getEditor();
</script>

<footer class="flex h-7 shrink-0 items-center gap-5 border-t border-line bg-panel px-4 text-xs text-muted">
    <span>Rust {editor.channel}{#if editor.edition}{` · edition ${editor.edition}`}{/if}</span>
    {#if editor.analyzerStatus}
        <span aria-live="polite" class:text-danger={editor.analyzer.phase === 'ended'}>{editor.analyzerStatus}</span>
    {/if}
    {#if editor.analyzer.stuck}
        <button type="button" class="cursor-pointer text-fg-soft underline hover:text-fg" onclick={() => editor.analyzer.restart()}>
            Restart
        </button>
    {/if}
    <span class="ml-auto">Sandboxed · no network</span>
    <span class="tabular-nums">Ln {editor.cursor.line}, Col {editor.cursor.column}</span>
</footer>
