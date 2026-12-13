import type * as Monaco from 'monaco-editor/editor';

import {
    method,
    projectPath,
    serverUri,
    type CompletionItem,
    type CompletionList,
    type Diagnostic,
    type Hover,
    type Location,
    type MarkupContent,
    type Range,
    type SignatureHelp,
    type TextEdit,
} from './analyzer';
import type { AnalyzerSession } from './analyzer.svelte';

type MonacoApi = typeof Monaco;

const MARKER_OWNER = 'rust-analyzer';
/** rust-analyzer's completion and signature-help triggers. */
const COMPLETION_TRIGGERS = [':', '.', "'", '('];
const SIGNATURE_TRIGGERS = ['(', ','];
const SNIPPET_FORMAT = 2;
/** How long to wait for Monaco to show the suggestion list before opening its docs. */
const DOCS_WAIT_FRAMES = 10;

/** LSP's completion kinds (1-based) by the name Monaco gives the same kind. */
const COMPLETION_KINDS = [
    'Text',
    'Method',
    'Function',
    'Constructor',
    'Field',
    'Variable',
    'Class',
    'Interface',
    'Module',
    'Property',
    'Unit',
    'Value',
    'Enum',
    'Keyword',
    'Snippet',
    'Color',
    'File',
    'Reference',
    'Folder',
    'EnumMember',
    'Constant',
    'Struct',
    'Event',
    'Operator',
    'TypeParameter',
] as const;

/** A model's project path: models are named `Uri.file('src/main.rs')`. */
export function modelPath(uri: Monaco.Uri): string {
    return uri.path.replace(/^\//, '');
}

export function markdown(content: string | MarkupContent | undefined): Monaco.IMarkdownString | undefined {
    if (content === undefined) return undefined;
    if (typeof content === 'string') return { value: content };
    return { value: content.value };
}

/**
 * Wires a session into Monaco: completion, hover, signature help and go-to-definition for Rust,
 * diagnostics as markers, and `open` for definitions in another file. Activity in the editor starts the
 * session.
 */
export function bindAnalyzer(
    monaco: MonacoApi,
    editor: Monaco.editor.IStandaloneCodeEditor,
    session: AnalyzerSession,
    open: (path: string) => void,
): Monaco.IDisposable {
    const toRange = (range: Range): Monaco.IRange => ({
        startLineNumber: range.start.line + 1,
        startColumn: range.start.character + 1,
        endLineNumber: range.end.line + 1,
        endColumn: range.end.character + 1,
    });
    const at = (model: Monaco.editor.ITextModel, position: Monaco.Position) => ({
        textDocument: { uri: serverUri(modelPath(model.uri)) },
        position: { line: position.lineNumber - 1, character: position.column - 1 },
    });
    const cancellable = (token: Monaco.CancellationToken): AbortSignal => {
        const controller = new AbortController();
        token.onCancellationRequested(() => controller.abort());
        return controller.signal;
    };
    const edit = (textEdit: TextEdit): Monaco.languages.TextEdit => ({
        range: toRange(textEdit.range),
        text: textEdit.newText,
    });

    // What rust-analyzer sent for each suggestion, for `completionItem/resolve`.
    const originals = new WeakMap<Monaco.languages.CompletionItem, CompletionItem>();
    const suggestion = (item: CompletionItem, fallback: Monaco.IRange): Monaco.languages.CompletionItem => {
        const kind = COMPLETION_KINDS[(item.kind ?? 1) - 1] ?? 'Text';
        const converted: Monaco.languages.CompletionItem = {
            // The detail (a signature, a type) sits at the row's right, as in the design.
            label: { label: item.label, description: item.detail },
            kind: monaco.languages.CompletionItemKind[kind],
            detail: item.detail,
            documentation: markdown(item.documentation),
            sortText: item.sortText,
            filterText: item.filterText,
            preselect: item.preselect,
            insertText: item.textEdit?.newText ?? item.insertText ?? item.label,
            insertTextRules:
                item.insertTextFormat === SNIPPET_FORMAT
                    ? monaco.languages.CompletionItemInsertTextRule.InsertAsSnippet
                    : undefined,
            range: item.textEdit ? toRange(item.textEdit.range) : fallback,
            additionalTextEdits: item.additionalTextEdits?.map(edit),
        };
        originals.set(converted, item);
        return converted;
    };

    const severity = (diagnostic: Diagnostic): Monaco.MarkerSeverity =>
        [
            monaco.MarkerSeverity.Error,
            monaco.MarkerSeverity.Warning,
            monaco.MarkerSeverity.Info,
            monaco.MarkerSeverity.Hint,
        ][(diagnostic.severity ?? 1) - 1] ?? monaco.MarkerSeverity.Error;

    session.ondiagnostics = (path, diagnostics) => {
        const model = monaco.editor.getModel(monaco.Uri.file(path));
        if (!model) return;
        monaco.editor.setModelMarkers(
            model,
            MARKER_OWNER,
            diagnostics.map((diagnostic) => ({
                ...toRange(diagnostic.range),
                severity: severity(diagnostic),
                message: diagnostic.message,
                source: diagnostic.source,
                code: diagnostic.code === undefined ? undefined : String(diagnostic.code),
            })),
        );
    };
    session.onended = () => {
        for (const model of monaco.editor.getModels()) monaco.editor.setModelMarkers(model, MARKER_OWNER, []);
    };

    // The design shows a suggestion's docs under the list from the start; Monaco keeps them closed until asked
    // (Ctrl+Space). Open them once, the first time a suggestion has some; after that Monaco remembers the
    // person's choice.
    let docsOpened = false;
    const openDocs = (frames = DOCS_WAIT_FRAMES) => {
        if (docsOpened || frames === 0) return;
        // Monaco shows the list a frame or two after these suggestions are returned.
        requestAnimationFrame(() => {
            const widget = editor.getDomNode()?.querySelector('.suggest-widget.visible');
            if (!widget) return openDocs(frames - 1);
            if (widget.classList.contains('shows-details')) docsOpened = true;
            else editor.trigger(MARKER_OWNER, 'toggleSuggestionDetails', null);
        });
    };

    const disposables: Monaco.IDisposable[] = [
        editor.onDidFocusEditorText(() => session.wake()),
        editor.onDidChangeModelContent(() => session.wake()),

        monaco.languages.registerCompletionItemProvider('rust', {
            triggerCharacters: COMPLETION_TRIGGERS,
            async provideCompletionItems(model, position, _context, token) {
                const result = await session.request<CompletionList | CompletionItem[]>(
                    method.completion,
                    at(model, position),
                    cancellable(token),
                );
                if (!result) return { suggestions: [] };
                openDocs();
                const list = Array.isArray(result) ? { isIncomplete: false, items: result } : result;
                const word = model.getWordUntilPosition(position);
                const fallback = {
                    startLineNumber: position.lineNumber,
                    startColumn: word.startColumn,
                    endLineNumber: position.lineNumber,
                    endColumn: word.endColumn,
                };
                return {
                    suggestions: list.items.map((item) => suggestion(item, fallback)),
                    incomplete: list.isIncomplete,
                };
            },
            async resolveCompletionItem(item, token) {
                const original = originals.get(item);
                if (!original) return item;
                const resolved = await session.request<CompletionItem>(
                    method.resolveCompletion,
                    original,
                    cancellable(token),
                );
                if (!resolved) return item;
                return {
                    ...item,
                    detail: resolved.detail ?? item.detail,
                    documentation: markdown(resolved.documentation) ?? item.documentation,
                    additionalTextEdits: resolved.additionalTextEdits?.map(edit) ?? item.additionalTextEdits,
                };
            },
        }),

        monaco.languages.registerHoverProvider('rust', {
            async provideHover(model, position, token) {
                const hover = await session.request<Hover>(method.hover, at(model, position), cancellable(token));
                const contents = markdown(hover?.contents);
                if (!hover || !contents) return null;
                return { contents: [contents], range: hover.range ? toRange(hover.range) : undefined };
            },
        }),

        monaco.languages.registerSignatureHelpProvider('rust', {
            signatureHelpTriggerCharacters: SIGNATURE_TRIGGERS,
            async provideSignatureHelp(model, position, token) {
                const help = await session.request<SignatureHelp>(
                    method.signatureHelp,
                    at(model, position),
                    cancellable(token),
                );
                if (!help || help.signatures.length === 0) return null;
                return {
                    value: {
                        signatures: help.signatures.map((signature) => ({
                            label: signature.label,
                            documentation: markdown(signature.documentation),
                            parameters: (signature.parameters ?? []).map((parameter) => ({
                                label: parameter.label,
                                documentation: markdown(parameter.documentation),
                            })),
                            activeParameter: signature.activeParameter,
                        })),
                        activeSignature: help.activeSignature ?? 0,
                        activeParameter: help.activeParameter ?? 0,
                    },
                    dispose() {},
                };
            },
        }),

        monaco.languages.registerDefinitionProvider('rust', {
            async provideDefinition(model, position, token) {
                const found = await session.request<Location | Location[]>(
                    method.definition,
                    at(model, position),
                    cancellable(token),
                );
                if (!found) return null;
                // Only the project's own files can be shown; the standard library and crates aren't in it.
                return (Array.isArray(found) ? found : [found]).flatMap((location) => {
                    const path = projectPath(location.uri);
                    return path ? [{ uri: monaco.Uri.file(path), range: toRange(location.range) }] : [];
                });
            },
        }),

        monaco.editor.registerEditorOpener({
            openCodeEditor(_source, resource, selectionOrPosition) {
                const path = modelPath(resource);
                open(path);
                // The tab switch happens in a Svelte effect; place the cursor once the model is shown.
                requestAnimationFrame(() => {
                    if (!selectionOrPosition || editor.getModel()?.uri.toString() !== resource.toString()) return;
                    if ('startLineNumber' in selectionOrPosition) {
                        editor.setSelection(selectionOrPosition);
                        editor.revealRangeInCenterIfOutsideViewport(selectionOrPosition);
                    } else {
                        editor.setPosition(selectionOrPosition);
                        editor.revealPositionInCenterIfOutsideViewport(selectionOrPosition);
                    }
                });
                return true;
            },
        }),
    ];

    // The binding loads after the editor, which may already have been focused.
    if (editor.hasTextFocus()) session.wake();

    return {
        dispose() {
            for (const disposable of disposables) disposable.dispose();
            session.ondiagnostics = null;
            session.onended = null;
        },
    };
}
