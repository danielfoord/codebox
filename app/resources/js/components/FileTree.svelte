<script lang="ts">
    import Icon from './Icon.svelte';
    import { buildTree, type TreeNode } from '../lib/tree';
    import { MAX_FILES, MAX_TOTAL_BYTES, REQUIRED_FILES, type Workspace } from '../lib/workspace.svelte';

    let { workspace }: { workspace: Workspace } = $props();

    const tree = $derived(buildTree(workspace.paths));
    const size = $derived(`${(workspace.bytes / 1024).toFixed(1)} KiB of ${MAX_TOTAL_BYTES / 1024} KiB`);

    const extension = (path: string) => path.split('.').pop() ?? '';

    // `from` is null while naming a new file.
    let editing = $state<{ from: string | null; value: string } | null>(null);
    let error = $state<string | null>(null);

    function startCreate() {
        editing = { from: null, value: 'src/' };
        error = null;
    }

    function startRename(path: string) {
        editing = { from: path, value: path };
        error = null;
    }

    function commit(event: SubmitEvent) {
        event.preventDefault();
        if (!editing) return;
        const value = editing.value.trim();
        error = editing.from ? workspace.rename(editing.from, value) : workspace.create(value);
        if (!error) editing = null;
    }

    function cancel() {
        editing = null;
        error = null;
    }

    function remove(path: string) {
        if (confirm(`Delete ${path}?`)) error = workspace.remove(path);
    }

    const focus = (element: HTMLInputElement) => {
        element.focus();
        element.setSelectionRange(element.value.length, element.value.length);
    };
</script>

<div class="flex h-full flex-col px-2 pt-3 text-sm">
    <div class="flex items-center justify-between px-2 pb-2">
        <span class="text-[11px] font-semibold tracking-[0.08em] text-zinc-400">EXPLORER</span>
        <button
            type="button"
            class="grid size-7 place-items-center rounded-md text-zinc-400 hover:bg-zinc-800 hover:text-zinc-100"
            title="New file"
            aria-label="New file"
            onclick={startCreate}><Icon name="plus" size={14} /></button
        >
    </div>

    {#if editing}
        <form class="px-1 pb-2" onsubmit={commit}>
            <input
                class="h-9 w-full rounded-lg border border-ember bg-ink px-2.5 font-mono text-[13px] text-zinc-50 outline-3 outline-ember/25"
                aria-label={editing.from ? `Rename ${editing.from}` : 'New file path'}
                bind:value={editing.value}
                onkeydown={(event) => event.key === 'Escape' && cancel()}
                {@attach focus}
            />
        </form>
    {/if}
    {#if error}
        <p class="px-2 pb-2 text-[13px] text-red-300" role="alert">{error}</p>
    {/if}

    <ul class="min-h-0 flex-1 overflow-y-auto pb-2" role="tree" aria-label="Project files">
        {@render nodes(tree, 0)}
    </ul>

    <p class="border-t border-zinc-800 px-2 py-3 text-xs text-zinc-400">
        {workspace.paths.length} of {MAX_FILES} files · {size}
    </p>
</div>

{#snippet nodes(list: TreeNode[], depth: number)}
    {#each list as node (node.path)}
        {#if node.children}
            <li role="treeitem" aria-expanded="true" aria-selected="false">
                <div class="flex items-center gap-1.5 py-1 text-zinc-300" style:padding-left="{depth * 12 + 6}px">
                    <span class="text-zinc-400"><Icon name="chevron" size={12} /></span>{node.name}
                </div>
                <ul role="group">{@render nodes(node.children, depth + 1)}</ul>
            </li>
        {:else}
            {@const active = workspace.active === node.path}
            <li
                role="treeitem"
                aria-selected={active}
                class={[
                    'group flex items-center rounded-md pr-1',
                    active ? 'bg-zinc-800 text-zinc-50' : 'text-zinc-300 hover:bg-zinc-900',
                ]}
            >
                <button
                    type="button"
                    class="flex min-w-0 flex-1 items-center gap-2 py-1 text-left"
                    style:padding-left="{depth * 12 + 8}px"
                    title={node.path}
                    onclick={() => workspace.open(node.path)}
                    ondblclick={() => !REQUIRED_FILES.includes(node.path) && startRename(node.path)}
                >
                    <span
                        class={[
                            'w-6 shrink-0 font-mono text-[10px] font-medium',
                            extension(node.path) === 'rs' ? 'text-orange-400' : 'text-zinc-400',
                        ]}>{extension(node.path)}</span
                    >
                    <span class="truncate">{node.name}</span>
                    {#if workspace.isDirty(node.path)}
                        <span class="size-[7px] shrink-0 rounded-full bg-ember" aria-hidden="true"></span><span class="sr-only">(unsaved)</span>
                    {/if}
                </button>
                {#if !REQUIRED_FILES.includes(node.path)}
                    <span class="hidden text-zinc-400 group-hover:flex group-focus-within:flex">
                        <button
                            type="button"
                            class="grid size-6 place-items-center rounded hover:bg-zinc-700 hover:text-zinc-100"
                            aria-label="Rename {node.path}"
                            onclick={() => startRename(node.path)}><Icon name="rename" size={12} /></button
                        >
                        <button
                            type="button"
                            class="grid size-6 place-items-center rounded hover:bg-zinc-700 hover:text-red-300"
                            aria-label="Delete {node.path}"
                            onclick={() => remove(node.path)}><Icon name="trash" size={12} /></button
                        >
                    </span>
                {/if}
            </li>
        {/if}
    {/each}
{/snippet}
