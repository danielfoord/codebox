<script lang="ts">
    import { untrack } from 'svelte';
    import { MediaQuery } from 'svelte/reactivity';

    import EditorTabs from '../components/EditorTabs.svelte';
    import FileTree from '../components/FileTree.svelte';
    import Icon from '../components/Icon.svelte';
    import Logo from '../components/Logo.svelte';
    import ThemeToggle from '../components/ThemeToggle.svelte';
    import MonacoEditor from '../components/MonacoEditor.svelte';
    import OutputPanel from '../components/OutputPanel.svelte';
    import Splitter from '../components/Splitter.svelte';
    import { analyzerMessages } from '../lib/analyzer';
    import { AnalyzerSession } from '../lib/analyzer.svelte';
    import { RunSession, type Channel, type Mode } from '../lib/run.svelte';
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
    let panelHeight = $state(260);
    let cursor = $state({ line: 1, column: 1 });

    // Below the md breakpoint the editor becomes the phone layout: Code and Output views, no explorer.
    const phone = new MediaQuery('max-width: 767px');
    let view = $state<'code' | 'output'>('code');
    let moreMenu = $state<HTMLElement>();
    let filesSheet = $state<HTMLElement>();

    const edition = $derived(workspace.file('Cargo.toml')?.content.match(/^edition\s*=\s*"(\d+)"/m)?.[1]);
    const saveLabel = $derived(
        workspace.hasChanges ? 'Unsaved changes' : project.id ? `Snapshot ${project.id}` : 'New project',
    );

    // Debounce draft writes; pagehide below flushes the last edits.
    $effect(() => {
        const current = workspace;
        const draft = current.snapshotDraft();
        const timer = setTimeout(() => current.writeDraft(draft), 300);
        return () => clearTimeout(timer);
    });

    const run = new RunSession();

    // The toolchain is a browser preference until snapshots can store it.
    const CHANNEL_KEY = 'codebox.channel';
    let channel = $state<Channel>(globalThis.localStorage?.getItem(CHANNEL_KEY) === 'nightly' ? 'nightly' : 'stable');
    $effect(() => globalThis.localStorage?.setItem(CHANNEL_KEY, channel));

    // Starts on the first focus or edit in the editor (see MonacoEditor), not on page load.
    const analyzer = new AnalyzerSession(() => workspace.files, untrack(() => channel));
    $effect(() => analyzer.setChannel(channel));
    $effect(() => analyzer.sync());
    $effect(() => () => analyzer.stop());
    const analyzerStatus = $derived(
        {
            off: null,
            starting: 'rust-analyzer starting…',
            indexing: 'rust-analyzer indexing…',
            ready: 'rust-analyzer ready',
            ended: analyzer.failure ? analyzerMessages[analyzer.failure] : null,
        }[analyzer.phase],
    );

    function start(mode: Mode) {
        const files = $state.snapshot(workspace.files);
        view = 'output';
        void run.start({ mode, channel, files }, (formatted) => workspace.applyEdits(formatted, files));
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
        moreMenu?.hidePopover();
        if (confirm('Discard all unsaved changes?')) workspace.discardDraft();
    }

    const tools: { mode: Mode; label: string; title?: string }[] = [
        { mode: 'build', label: 'Build' },
        { mode: 'test', label: 'Test' },
        { mode: 'clippy', label: 'Clippy' },
        { mode: 'format', label: 'Format', title: 'Format with rustfmt (Shift+Alt+F)' },
    ];

    const control =
        'flex items-center gap-2 rounded-lg font-medium transition-colors disabled:cursor-not-allowed disabled:opacity-40';
    const primary = `${control} bg-ember-deep px-3.5 font-semibold text-white hover:bg-orange-600`;
    const stop = `${control} bg-red-700 px-3.5 font-semibold text-white hover:bg-red-600`;
    const secondary = `${control} border border-line-strong bg-raised px-3 text-fg-soft enabled:hover:bg-hover`;
</script>

<svelte:head>
    <title>Codebox</title>
</svelte:head>

<svelte:window onpagehide={() => workspace.persist()} {onkeydowncapture} />

<div class="flex h-dvh flex-col bg-surface text-sm text-fg-soft">
    <header class="flex h-[60px] shrink-0 items-center gap-3 border-b border-line pr-3 pl-4 md:h-[52px] md:pr-4">
        <a href="/" class="rounded-md" aria-label="Codebox home"><Logo size={phone.current ? 28 : 26} /></a>

        <div class="flex items-center gap-2 max-md:ml-auto md:ml-4">
            {#if run.busy}
                <button type="button" class="{stop} h-11 md:h-[34px]" onclick={() => run.stop()}>
                    <Icon name="stop" size={12} />Stop
                </button>
            {:else}
                <button type="button" class="{primary} h-11 md:h-[34px]" title="Run (Ctrl/⌘+Enter)" onclick={() => start('run')}>
                    <Icon name="run" size={12} />Run
                </button>
            {/if}
            {@render channelPicker('h-[34px]', 'max-md:hidden')}
            {#each tools as tool (tool.mode)}
                <button
                    type="button"
                    class="{secondary} h-[34px] max-md:hidden"
                    disabled={run.busy}
                    title={tool.title}
                    onclick={() => start(tool.mode)}>{tool.label}</button
                >
            {/each}
            <button
                type="button"
                class="{secondary} size-11 justify-center px-0 md:hidden"
                aria-label="More actions"
                popovertarget="more-menu"><Icon name="more" size={18} /></button
            >
        </div>

        <ThemeToggle class="size-11 md:hidden" />
        <div class="ml-auto flex items-center gap-2 max-md:hidden">
            <span class="mr-1.5 text-[13px] text-muted">{saveLabel}</span>
            <ThemeToggle class="size-[34px]" />
            {#if workspace.hasChanges}
                <button type="button" class="{control} h-[34px] px-3 text-fg-soft hover:bg-hover hover:text-fg" onclick={reset}>
                    Reset
                </button>
            {/if}
            <button type="button" class="{control} h-[34px] border border-line-strong px-3 text-fg-soft" disabled title="Coming soon">
                <Icon name="fork" size={14} />Fork
            </button>
            <button type="button" class="{control} h-[34px] bg-inverse px-3.5 font-semibold text-on-inverse" disabled title="Coming soon">
                <Icon name="share" size={14} />Share
            </button>
        </div>
    </header>

    <div class="flex min-h-0 flex-1">
        <aside class="shrink-0 max-md:hidden" style:width="{sidebarWidth}px">
            <FileTree {workspace} />
        </aside>
        <div class="flex max-md:hidden">
            <Splitter orientation="vertical" bind:size={sidebarWidth} min={160} max={480} label="Resize explorer" />
        </div>

        <main class="flex min-w-0 flex-1 flex-col">
            <div class={['min-h-0 flex-1 flex-col', phone.current && view === 'output' ? 'hidden' : 'flex']}>
                <EditorTabs {workspace} everyFile={phone.current} />
                <div class="min-h-0 flex-1">
                    <MonacoEditor {workspace} {analyzer} bind:cursor />
                </div>
                <div class="flex shrink-0 gap-2 overflow-x-auto border-t border-line px-3 py-2.5 md:hidden">
                    {@render channelPicker('h-11', '')}
                    {#each tools as tool (tool.mode)}
                        <button type="button" class="{secondary} h-11 shrink-0 px-3.5" disabled={run.busy} onclick={() => start(tool.mode)}
                            >{tool.label}</button
                        >
                    {/each}
                </div>
            </div>
            <!-- flex-col so the bar spans the full width; a row wrapper would collapse it to nothing. -->
            <div class="flex flex-col max-md:hidden">
                <Splitter
                    orientation="horizontal"
                    bind:size={panelHeight}
                    min={80}
                    max={600}
                    invert
                    label="Resize output panel"
                />
            </div>
            <section
                class={['shrink-0', phone.current && (view === 'output' ? 'min-h-0 flex-1' : 'hidden')]}
                style:height={phone.current ? null : `${panelHeight}px`}
                aria-label="Output"
            >
                <OutputPanel run={run.state} onclear={() => run.clear()} />
            </section>
        </main>
    </div>

    <footer class="flex h-7 shrink-0 items-center gap-5 border-t border-line bg-panel px-4 text-xs text-muted max-md:hidden">
        <span>Rust {channel}{#if edition}{` · edition ${edition}`}{/if}</span>
        {#if analyzerStatus}
            <span aria-live="polite" class:text-danger={analyzer.phase === 'ended'}>{analyzerStatus}</span>
        {/if}
        {#if analyzer.stuck}
            <button type="button" class="cursor-pointer text-fg-soft underline hover:text-fg" onclick={() => analyzer.restart()}>
                Restart
            </button>
        {/if}
        <span class="ml-auto">Sandboxed · no network</span>
        <span class="tabular-nums">Ln {cursor.line}, Col {cursor.column}</span>
    </footer>

    <nav aria-label="View" class="grid h-16 shrink-0 grid-cols-2 border-t border-line bg-panel md:hidden">
        {#each [{ id: 'code', label: 'Code', icon: 'code' }, { id: 'output', label: 'Output', icon: 'terminal' }] as const as tab (tab.id)}
            <button
                type="button"
                class={['flex flex-col items-center justify-center gap-1 text-xs font-semibold', view === tab.id ? 'text-accent' : 'text-muted']}
                aria-pressed={view === tab.id}
                onclick={() => (view = tab.id)}
            >
                <Icon name={tab.icon} size={20} />{tab.label}
            </button>
        {/each}
    </nav>
</div>

<div
    id="more-menu"
    popover
    bind:this={moreMenu}
    class="fixed inset-auto top-[64px] right-3 m-0 w-56 rounded-xl border border-line-strong bg-raised p-1.5 text-sm text-fg-soft shadow-2xl shadow-black/60"
>
    <button
        type="button"
        class="flex h-11 w-full items-center gap-3 rounded-lg px-3 hover:bg-hover"
        onclick={() => {
            moreMenu?.hidePopover();
            filesSheet?.showPopover();
        }}><Icon name="files" />Files</button
    >
    {#if workspace.hasChanges}
        <button type="button" class="flex h-11 w-full items-center gap-3 rounded-lg px-3 hover:bg-hover" onclick={reset}
            ><Icon name="close" />Discard changes</button
        >
    {/if}
    <button type="button" class="flex h-11 w-full items-center gap-3 rounded-lg px-3 opacity-40" disabled
        ><Icon name="share" />Share · coming soon</button
    >
</div>

<div
    id="files-sheet"
    popover
    bind:this={filesSheet}
    aria-label="Project files"
    class="fixed inset-x-0 top-auto bottom-0 m-0 h-[70dvh] w-full max-w-none rounded-t-2xl border-t border-line-strong bg-surface text-sm text-fg-soft"
>
    <div class="flex h-full flex-col">
        <div class="flex items-center justify-between border-b border-line px-4 py-2">
            <span class="text-[13px] text-muted">{saveLabel}</span>
            <button type="button" class="h-11 rounded-lg px-3 font-semibold text-accent" onclick={() => filesSheet?.hidePopover()}>Done</button>
        </div>
        <div class="min-h-0 flex-1"><FileTree {workspace} /></div>
    </div>
</div>

{#snippet channelPicker(height: string, visibility: string)}
    <span class="relative flex shrink-0 {visibility}">
        <select
            class="{secondary} {height} cursor-pointer appearance-none pr-8"
            aria-label="Rust toolchain"
            title="Rust toolchain: nightly allows #![feature(...)]"
            disabled={run.busy}
            bind:value={channel}
        >
            <option value="stable">Stable</option>
            <option value="nightly">Nightly</option>
        </select>
        <span class="pointer-events-none absolute top-1/2 right-2.5 -translate-y-1/2 text-muted"><Icon name="chevron" size={14} /></span>
    </span>
{/snippet}
