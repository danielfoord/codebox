<script lang="ts">
    import ConfirmDialog from '../components/ConfirmDialog.svelte';
    import EditorTabs from '../components/EditorTabs.svelte';
    import FileTree from '../components/FileTree.svelte';
    import MonacoEditor from '../components/MonacoEditor.svelte';
    import Notice from '../components/Notice.svelte';
    import OutputPanel from '../components/OutputPanel.svelte';
    import PanelError from '../components/PanelError.svelte';
    import PhoneNav from '../components/PhoneNav.svelte';
    import RunTools from '../components/RunTools.svelte';
    import Splitter from '../components/Splitter.svelte';
    import StatusBar from '../components/StatusBar.svelte';
    import Toolbar from '../components/Toolbar.svelte';
    import { EditorSession, setEditor, type Project } from '../lib/editor.svelte';

    interface Props {
        project: Project;
    }

    let { project }: Props = $props();

    const editor = setEditor(new EditorSession(() => project));
    $effect(() => () => editor.dispose());
    const phone = $derived(editor.phone.current);

    let sidebarWidth = $state(240);
    let panelHeight = $state(260);
    let filesSheet = $state<HTMLElement>();
    let confirmReset = $state<ConfirmDialog>();

    // Debounce draft writes; pagehide below flushes the last edits.
    $effect(() => {
        const current = editor.workspace;
        const draft = current.snapshotDraft();
        const timer = setTimeout(() => current.writeDraft(draft), 300);
        return () => clearTimeout(timer);
    });

    // Ctrl/Cmd+Enter runs and Shift+Alt+F formats, from anywhere. Handled while capturing, before Monaco
    // (which binds both itself) sees them.
    function onkeydowncapture(event: KeyboardEvent) {
        const runKey = event.key === 'Enter' && (event.metaKey || event.ctrlKey);
        const formatKey = event.code === 'KeyF' && event.shiftKey && event.altKey;
        if (!runKey && !formatKey) return;
        event.preventDefault();
        event.stopPropagation();
        editor.start(runKey ? 'run' : 'format');
    }
</script>

<svelte:head>
    <title>Codebox</title>
</svelte:head>

<svelte:window onpagehide={() => editor.workspace.persist()} {onkeydowncapture} />

<div class="flex h-dvh flex-col bg-surface text-sm text-fg-soft">
    <Toolbar onreset={() => confirmReset?.show()} onfiles={() => filesSheet?.showPopover()} />

    <div class="flex min-h-0 flex-1">
        {#if !phone}
            <aside class="shrink-0" style:width="{sidebarWidth}px">
                <FileTree workspace={editor.workspace} />
            </aside>
            <div class="flex">
                <Splitter orientation="vertical" bind:size={sidebarWidth} min={160} max={480} label="Resize explorer" />
            </div>
        {/if}

        <main class="flex min-w-0 flex-1 flex-col">
            <div class={['min-h-0 flex-1 flex-col', phone && editor.view === 'output' ? 'hidden' : 'flex']}>
                <EditorTabs workspace={editor.workspace} everyFile={phone} />
                <div class="min-h-0 flex-1">
                    <svelte:boundary onerror={(error) => console.error(error)}>
                        <MonacoEditor workspace={editor.workspace} analyzer={editor.analyzer} bind:cursor={editor.cursor} />
                        {#snippet failed(_error, reset)}
                            <PanelError what="The editor" onretry={reset} />
                        {/snippet}
                    </svelte:boundary>
                </div>
                {#if phone}
                    <div class="flex shrink-0 gap-2 overflow-x-auto border-t border-line px-3 py-2.5">
                        <RunTools size="phone" />
                    </div>
                {/if}
            </div>
            {#if !phone}
                <!-- flex-col so the bar spans the full width; a row wrapper would collapse it to nothing. -->
                <div class="flex flex-col">
                    <Splitter
                        orientation="horizontal"
                        bind:size={panelHeight}
                        min={80}
                        max={600}
                        invert
                        label="Resize output panel"
                    />
                </div>
            {/if}
            <section
                class={['shrink-0', phone && (editor.view === 'output' ? 'min-h-0 flex-1' : 'hidden')]}
                style:height={phone ? null : `${panelHeight}px`}
                aria-label="Output"
            >
                <svelte:boundary onerror={(error) => console.error(error)}>
                    <OutputPanel
                        run={editor.run.state}
                        onclear={() => editor.run.clear()}
                        onretry={() => editor.run.state.mode && editor.start(editor.run.state.mode)}
                    />
                    {#snippet failed(_error, reset)}
                        <PanelError what="The output" onretry={reset} />
                    {/snippet}
                </svelte:boundary>
            </section>
        </main>
    </div>

    {#if phone}
        <PhoneNav />
    {:else}
        <StatusBar />
    {/if}
</div>

<Notice />

{#if phone}
    <div
        id="files-sheet"
        popover
        bind:this={filesSheet}
        aria-label="Project files"
        class="fixed inset-x-0 top-auto bottom-0 m-0 h-[70dvh] w-full max-w-none rounded-t-2xl border-t border-line-strong bg-surface text-sm text-fg-soft"
    >
        <div class="flex h-full flex-col">
            <div class="flex items-center justify-between border-b border-line px-4 py-2">
                <span class="text-[13px] text-muted">{editor.saveLabel}</span>
                <button type="button" class="h-11 rounded-lg px-3 font-semibold text-accent" onclick={() => filesSheet?.hidePopover()}
                    >Done</button
                >
            </div>
            <div class="min-h-0 flex-1"><FileTree workspace={editor.workspace} /></div>
        </div>
    </div>
{/if}

<ConfirmDialog
    bind:this={confirmReset}
    title="Discard your changes?"
    message={editor.projectId
        ? `The project goes back to snapshot ${editor.projectId}. Your unsaved edits are lost.`
        : 'The project goes back to the starter code. Your unsaved edits are lost.'}
    action="Discard changes"
    onconfirm={() => editor.workspace.discardDraft()}
/>
