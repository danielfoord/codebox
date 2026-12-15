<script lang="ts">
    import Icon from './Icon.svelte';
    import { getEditor } from '../lib/editor.svelte';

    const editor = getEditor();
</script>

<!-- Sharing's outcome, over the bottom of the page: a success fades on its own, a problem waits to be read. -->
<div class="pointer-events-none fixed inset-x-0 bottom-20 z-40 flex justify-center px-4 md:bottom-12" aria-live="polite">
    {#if editor.notice}
        <div
            role={editor.notice.tone === 'danger' ? 'alert' : 'status'}
            class={[
                'pointer-events-auto flex max-w-[56ch] items-start gap-3 rounded-xl border bg-raised px-4 py-3 text-sm shadow-float',
                editor.notice.tone === 'danger' ? 'border-danger/40 text-danger-text' : 'border-line-strong text-fg',
            ]}
        >
            <span class="mt-0.5 shrink-0"><Icon name={editor.notice.tone === 'danger' ? 'alert' : 'check'} size={14} /></span>
            <span class="flex-1 leading-snug">{editor.notice.text}</span>
            <button
                type="button"
                class="-my-1 -mr-2 grid size-7 shrink-0 place-items-center rounded text-muted hover:bg-hover hover:text-fg"
                aria-label="Dismiss"
                onclick={() => editor.dismissNotice()}><Icon name="close" size={12} /></button
            >
        </div>
    {/if}
</div>
