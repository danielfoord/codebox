<script lang="ts">
    import type * as Monaco from 'monaco-editor/editor';
    import { onMount } from 'svelte';

    import type { AnalyzerSession } from '../lib/analyzer.svelte';
    import { theme } from '../lib/theme.svelte';
    import { languageFor, type ProjectFile, type Workspace } from '../lib/workspace.svelte';

    interface Props {
        workspace: Workspace;
        /** Code intelligence; the editor works without it. */
        analyzer?: AnalyzerSession;
        /** The cursor's 1-based line and column, for the status bar. */
        cursor?: { line: number; column: number };
    }

    let { workspace, analyzer, cursor = $bindable({ line: 1, column: 1 }) }: Props = $props();

    let container: HTMLDivElement;
    let monaco = $state<typeof Monaco | null>(null);
    let editor = $state<Monaco.editor.IStandaloneCodeEditor | null>(null);
    /** Why Monaco's code didn't load (offline, say, or a deploy replaced it). */
    let loadError = $state<Error | null>(null);

    // One model per file keeps undo history per tab; `synced` holds the content each model last agreed on.
    const models = new Map<string, Monaco.editor.ITextModel>();
    const synced = new Map<string, string>();
    const viewStates = new Map<string, Monaco.editor.ICodeEditorViewState | null>();
    let shown: string | null = null;

    // Thrown here, rather than in the import's promise, so the page's error boundary shows it and can retry.
    $effect(() => {
        if (loadError) throw loadError;
    });

    $effect(() => monaco?.editor.setTheme(theme.dark ? 'codebox-dark' : 'codebox-light'));

    $effect(() => {
        if (!monaco || !editor || !analyzer) return;
        const session = analyzer;
        const loaded = { monaco, editor };
        let binding: Monaco.IDisposable | null = null;
        let disposed = false;
        void import('../lib/analyzer-monaco').then(({ bindAnalyzer }) => {
            if (!disposed) binding = bindAnalyzer(loaded.monaco, loaded.editor, session, (path) => workspace.open(path));
        });
        return () => {
            disposed = true;
            binding?.dispose();
        };
    });

    onMount(() => {
        let destroyed = false;
        void import('../lib/monaco').then((module) => {
            if (destroyed) return;
            monaco = module.monaco;
            editor = monaco.editor.create(container, {
                model: null,
                theme: theme.dark ? 'codebox-dark' : 'codebox-light',
                automaticLayout: true,
                fontSize: 14,
                lineHeight: 24,
                fontFamily: "'JetBrains Mono Variable', ui-monospace, Menlo, monospace",
                fontLigatures: false,
                padding: { top: 14 },
                lineNumbersMinChars: 3,
                hideCursorInOverviewRuler: true,
                overviewRulerBorder: false,
                tabSize: 4,
                minimap: { enabled: false },
                scrollBeyondLastLine: false,
                fixedOverflowWidgets: true,
                // rust-analyzer's popups, as in the design: 13 px code font, 36 px rows, the detail on each row.
                suggestFontSize: 13,
                suggestLineHeight: 36,
                suggest: { showInlineDetails: true, showStatusBar: true },
                // Completions are rust-analyzer's; Monaco's guesses from words in the file would pose as its.
                wordBasedSuggestions: 'off',
            });
            editor.onDidChangeCursorPosition(({ position }) => {
                cursor = { line: position.lineNumber, column: position.column };
            });
            // Monaco measures glyphs once; remeasure when the self-hosted font finishes loading.
            void document.fonts
                .load("14px 'JetBrains Mono Variable'")
                .then(() => !destroyed && monaco?.editor.remeasureFonts());
        }, (error: Error) => {
            if (!destroyed) loadError = error;
        });
        return () => {
            destroyed = true;
            editor?.dispose();
            models.forEach((model) => model.dispose());
            models.clear();
        };
    });

    function ensureModel(file: ProjectFile): Monaco.editor.ITextModel {
        let model = models.get(file.path);
        if (!model) {
            const path = file.path;
            const created = monaco!.editor.createModel(file.content, languageFor(path), monaco!.Uri.file(path));
            created.onDidChangeContent(() => {
                const value = created.getValue();
                synced.set(path, value);
                workspace.update(path, value);
            });
            models.set(path, created);
            synced.set(path, file.content);
            model = created;
        }
        return model;
    }

    // Mirror workspace files into models: create new ones, drop removed ones, apply outside edits (reset, format).
    $effect(() => {
        if (!monaco) return;
        const paths = new Set(workspace.paths);
        for (const [path, model] of models) {
            if (paths.has(path)) continue;
            model.dispose();
            models.delete(path);
            synced.delete(path);
            viewStates.delete(path);
        }
        for (const file of workspace.files) {
            const model = ensureModel(file);
            if (synced.get(file.path) !== file.content) {
                synced.set(file.path, file.content);
                // An edit rather than setValue, so Ctrl/Cmd+Z can undo outside changes such as formatting. The
                // stack elements make it one undo step of its own, not merged with the typing before it.
                model.pushStackElement();
                model.pushEditOperations([], [{ range: model.getFullModelRange(), text: file.content }], () => null);
                model.pushStackElement();
            }
        }
    });

    $effect(() => {
        if (!editor) return;
        const active = workspace.active;
        const file = active ? workspace.file(active) : undefined;
        if (active === shown && editor.getModel()) return;
        if (shown) viewStates.set(shown, editor.saveViewState());
        shown = file ? file.path : null;
        editor.setModel(file ? ensureModel(file) : null);
        if (file) {
            const state = viewStates.get(file.path);
            if (state) editor.restoreViewState(state);
            editor.focus();
        }
    });
</script>

<div class="relative h-full w-full">
    <div bind:this={container} class="h-full w-full"></div>
    {#if !monaco}
        <p class="absolute inset-0 grid place-items-center text-sm text-muted">Loading editor…</p>
    {:else if !workspace.active}
        <p class="absolute inset-0 grid place-items-center text-sm text-muted">Open a file from the explorer</p>
    {/if}
</div>
