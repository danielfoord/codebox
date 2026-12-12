<script lang="ts">
    import { buildTree, type TreeNode } from '../lib/tree';
    import { REQUIRED_FILES, type Workspace } from '../lib/workspace.svelte';

    let { workspace }: { workspace: Workspace } = $props();

    const tree = $derived(buildTree(workspace.paths));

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

<div class="flex h-full flex-col text-sm">
    <div class="flex items-center justify-between px-3 py-2 text-xs font-medium tracking-wide text-zinc-500 uppercase">
        <span>Explorer</span>
        <button
            type="button"
            class="rounded px-1.5 text-base leading-none hover:bg-zinc-800 hover:text-zinc-200"
            title="New file"
            aria-label="New file"
            onclick={startCreate}>+</button
        >
    </div>

    {#if editing}
        <form class="px-2 pb-2" onsubmit={commit}>
            <input
                class="w-full rounded border border-zinc-700 bg-zinc-900 px-2 py-1 font-mono text-xs text-zinc-100 outline-none focus:border-orange-500"
                aria-label={editing.from ? `Rename ${editing.from}` : 'New file path'}
                bind:value={editing.value}
                onkeydown={(event) => event.key === 'Escape' && cancel()}
                {@attach focus}
            />
        </form>
    {/if}
    {#if error}
        <p class="px-3 pb-2 text-xs text-red-400" role="alert">{error}</p>
    {/if}

    <ul class="min-h-0 flex-1 overflow-y-auto pb-2" role="tree" aria-label="Project files">
        {@render nodes(tree, 0)}
    </ul>
</div>

{#snippet nodes(list: TreeNode[], depth: number)}
    {#each list as node (node.path)}
        {#if node.children}
            <li role="treeitem" aria-expanded="true" aria-selected="false">
                <div class="py-0.5 text-zinc-400" style:padding-left="{depth * 12 + 12}px">▾ {node.name}</div>
                <ul role="group">{@render nodes(node.children, depth + 1)}</ul>
            </li>
        {:else}
            <li
                role="treeitem"
                aria-selected={workspace.active === node.path}
                class={[
                    'group flex items-center pr-2',
                    workspace.active === node.path ? 'bg-zinc-800 text-zinc-100' : 'text-zinc-300 hover:bg-zinc-900',
                ]}
            >
                <button
                    type="button"
                    class="flex-1 truncate py-0.5 text-left"
                    style:padding-left="{depth * 12 + 24}px"
                    title={node.path}
                    onclick={() => workspace.open(node.path)}
                    ondblclick={() => !REQUIRED_FILES.includes(node.path) && startRename(node.path)}
                >
                    {node.name}{#if workspace.isDirty(node.path)}<span class="ml-1 text-orange-400">●</span>{/if}
                </button>
                {#if !REQUIRED_FILES.includes(node.path)}
                    <span class="hidden gap-1 text-zinc-500 group-hover:flex">
                        <button
                            type="button"
                            class="hover:text-zinc-200"
                            aria-label="Rename {node.path}"
                            onclick={() => startRename(node.path)}>✎</button
                        >
                        <button
                            type="button"
                            class="hover:text-red-400"
                            aria-label="Delete {node.path}"
                            onclick={() => remove(node.path)}>×</button
                        >
                    </span>
                {/if}
            </li>
        {/if}
    {/each}
{/snippet}
