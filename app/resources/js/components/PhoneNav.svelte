<script lang="ts">
    import Icon, { type IconName } from './Icon.svelte';
    import { getEditor, type View } from '../lib/editor.svelte';

    const editor = getEditor();

    const views: { id: View; label: string; icon: IconName }[] = [
        { id: 'code', label: 'Code', icon: 'code' },
        { id: 'output', label: 'Output', icon: 'terminal' },
    ];
</script>

<nav aria-label="View" class="grid h-16 shrink-0 grid-cols-2 border-t border-line bg-panel">
    {#each views as view (view.id)}
        <button
            type="button"
            class={[
                'flex flex-col items-center justify-center gap-1 text-xs font-semibold',
                editor.view === view.id ? 'text-accent' : 'text-muted',
            ]}
            aria-pressed={editor.view === view.id}
            onclick={() => (editor.view = view.id)}
        >
            <Icon name={view.icon} size={20} />{view.label}
        </button>
    {/each}
</nav>
