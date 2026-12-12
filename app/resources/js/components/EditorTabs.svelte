<script lang="ts">
    import type { Workspace } from '../lib/workspace.svelte';

    let { workspace }: { workspace: Workspace } = $props();
</script>

<div class="flex shrink-0 overflow-x-auto border-b border-zinc-800 bg-zinc-900" role="tablist">
    {#each workspace.tabs as path (path)}
        {@const active = workspace.active === path}
        <div
            class={[
                'group flex items-center gap-2 border-r border-zinc-800 px-3 py-1.5 text-sm whitespace-nowrap',
                active ? 'bg-zinc-950 text-zinc-100' : 'text-zinc-400 hover:text-zinc-200',
            ]}
        >
            <button
                type="button"
                role="tab"
                aria-selected={active}
                title={path}
                onclick={() => workspace.open(path)}
                onauxclick={(event) => event.button === 1 && workspace.close(path)}>{path.split('/').pop()}</button
            >
            <button
                type="button"
                class="w-4 text-zinc-500 hover:text-zinc-100"
                aria-label="Close {path}"
                onclick={() => workspace.close(path)}
            >
                {#if workspace.isDirty(path)}<span class="text-orange-400 group-hover:hidden">●</span><span
                        class="hidden group-hover:inline">×</span
                    >{:else}×{/if}
            </button>
        </div>
    {/each}
</div>
