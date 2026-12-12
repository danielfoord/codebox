<script lang="ts">
    import Icon from './Icon.svelte';
    import type { Workspace } from '../lib/workspace.svelte';

    interface Props {
        workspace: Workspace;
        /** On a phone there's no explorer, so every file gets a tab and none can be closed. */
        everyFile?: boolean;
    }

    let { workspace, everyFile = false }: Props = $props();

    const paths = $derived(everyFile ? workspace.paths : workspace.tabs);
</script>

<div class="flex h-[38px] shrink-0 overflow-x-auto border-b border-zinc-800 bg-panel" role="tablist">
    {#each paths as path (path)}
        {@const active = workspace.active === path}
        {@const dirty = workspace.isDirty(path)}
        <div
            class={[
                'group flex items-center gap-2 border-r border-zinc-800 pr-2 pl-4 text-sm whitespace-nowrap',
                active ? 'bg-ink text-zinc-50 shadow-[inset_0_2px_0_var(--color-ember)]' : 'text-zinc-400 hover:text-zinc-100',
                everyFile && 'pr-4',
            ]}
        >
            <button
                type="button"
                role="tab"
                class="h-full"
                aria-selected={active}
                title={path}
                onclick={() => workspace.open(path)}
                onauxclick={(event) => !everyFile && event.button === 1 && workspace.close(path)}
                >{path.split('/').pop()}{#if dirty}<span class="sr-only"> (unsaved)</span>{/if}</button
            >
            {#if everyFile}
                {#if dirty}<span class="size-[7px] rounded-full bg-ember" aria-hidden="true"></span>{/if}
            {:else}
                <button
                    type="button"
                    class="grid size-6 place-items-center rounded text-zinc-400 hover:bg-zinc-800 hover:text-zinc-100"
                    aria-label="Close {path}"
                    onclick={() => workspace.close(path)}
                >
                    {#if dirty}
                        <span class="size-[7px] rounded-full bg-ember group-hover:hidden" aria-hidden="true"></span>
                        <span class="hidden group-hover:block"><Icon name="close" size={12} /></span>
                    {:else}
                        <Icon name="close" size={12} />
                    {/if}
                </button>
            {/if}
        </div>
    {/each}
</div>
