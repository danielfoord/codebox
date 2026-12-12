<script lang="ts">
    import EditorTabs from '../components/EditorTabs.svelte';
    import FileTree from '../components/FileTree.svelte';
    import MonacoEditor from '../components/MonacoEditor.svelte';
    import OutputPanel from '../components/OutputPanel.svelte';
    import Splitter from '../components/Splitter.svelte';
    import { RunSession, type Mode } from '../lib/run.svelte';
    import { Workspace, type ProjectFile } from '../lib/workspace.svelte';

    interface Props {
        project: {
            id: string | null;
            files: ProjectFile[];
        };
    }

    let { project }: Props = $props();

    const workspace = $derived(new Workspace(project.id, project.files));

    let sidebarWidth = $state(240);
    let panelHeight = $state(200);

    // Debounce draft writes; pagehide below flushes the last edits.
    $effect(() => {
        const current = workspace;
        const draft = current.snapshotDraft();
        const timer = setTimeout(() => current.writeDraft(draft), 300);
        return () => clearTimeout(timer);
    });

    const run = new RunSession();

    function start(mode: Mode) {
        const files = $state.snapshot(workspace.files);
        void run.start(mode, files, (formatted) => workspace.applyEdits(formatted, files));
    }

    // Ctrl/Cmd+Enter runs and Shift+Alt+F formats, from anywhere. Handled while capturing, before Monaco
    // (which binds both itself) sees them.
    function onkeydowncapture(event: KeyboardEvent) {
        const runKey = event.key === 'Enter' && (event.metaKey || event.ctrlKey);
        const formatKey = event.code === 'KeyF' && event.shiftKey && event.altKey;
        if (!runKey && !formatKey) return;
        event.preventDefault();
        event.stopPropagation();
        if (!run.busy) start(runKey ? 'run' : 'format');
    }

    function reset() {
        if (confirm('Discard all unsaved changes?')) workspace.discardDraft();
    }

    const button =
        'rounded px-3 py-1 text-sm font-medium transition-colors disabled:cursor-not-allowed disabled:opacity-40';
</script>

<svelte:head>
    <title>Codebox</title>
</svelte:head>

<svelte:window onpagehide={() => workspace.persist()} {onkeydowncapture} />

<div class="flex h-screen flex-col bg-zinc-950 text-zinc-200">
    <header class="flex shrink-0 items-center gap-3 border-b border-zinc-800 px-4 py-2">
        <span class="font-semibold tracking-tight">Codebox</span>
        <div class="ml-4 flex gap-2">
            {#if run.busy}
                <button type="button" class="{button} bg-red-700 text-white hover:bg-red-600" onclick={() => run.stop()}>
                    ■ Stop
                </button>
            {:else}
                <button
                    type="button"
                    class="{button} bg-orange-600 text-white hover:bg-orange-500"
                    title="Run (Ctrl/⌘+Enter)"
                    onclick={() => start('run')}
                >
                    ▶ Run
                </button>
            {/if}
            <button type="button" class="{button} bg-zinc-800 hover:bg-zinc-700" disabled={run.busy} onclick={() => start('build')}>
                Build
            </button>
            <button type="button" class="{button} bg-zinc-800 hover:bg-zinc-700" disabled={run.busy} onclick={() => start('test')}>
                Test
            </button>
            <button type="button" class="{button} bg-zinc-800 hover:bg-zinc-700" disabled={run.busy} onclick={() => start('clippy')}>
                Clippy
            </button>
            <button
                type="button"
                class="{button} bg-zinc-800 hover:bg-zinc-700"
                disabled={run.busy}
                title="Format with rustfmt (Shift+Alt+F)"
                onclick={() => start('format')}
            >
                Format
            </button>
        </div>
        <div class="ml-auto flex gap-2">
            {#if workspace.hasChanges}
                <button type="button" class="{button} text-zinc-400 hover:bg-zinc-800 hover:text-zinc-200" onclick={reset}>
                    Reset
                </button>
            {/if}
            <button type="button" class="{button} bg-zinc-800 hover:bg-zinc-700" disabled title="Coming soon">Share</button>
            <button type="button" class="{button} bg-zinc-800 hover:bg-zinc-700" disabled title="Coming soon">Fork</button>
        </div>
    </header>

    <div class="flex min-h-0 flex-1">
        <aside class="shrink-0 bg-zinc-950" style:width="{sidebarWidth}px">
            <FileTree {workspace} />
        </aside>
        <Splitter orientation="vertical" bind:size={sidebarWidth} min={160} max={480} label="Resize explorer" />

        <main class="flex min-w-0 flex-1 flex-col">
            <EditorTabs {workspace} />
            <div class="min-h-0 flex-1">
                <MonacoEditor {workspace} />
            </div>
            <Splitter
                orientation="horizontal"
                bind:size={panelHeight}
                min={80}
                max={600}
                invert
                label="Resize output panel"
            />
            <section class="shrink-0" style:height="{panelHeight}px" aria-label="Output">
                <OutputPanel run={run.state} onclear={() => run.clear()} />
            </section>
        </main>
    </div>
</div>
