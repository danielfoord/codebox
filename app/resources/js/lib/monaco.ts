// Loaded lazily by MonacoEditor.svelte so the editor bundle stays off the initial page load.
import * as monaco from 'monaco-editor/editor';
import 'monaco-editor/features/register.all';
import 'monaco-editor/languages/definitions/rust/register';
import EditorWorker from 'monaco-editor/editor/editor.worker?worker';

import { registerToml } from './toml';

globalThis.MonacoEnvironment = {
    getWorker: () => new EditorWorker(),
};

registerToml(monaco);

// Codebox Dark: the syntax palette from the Brand page's color sheet, on the app's Ink surface.
monaco.editor.defineTheme('codebox', {
    base: 'vs-dark',
    inherit: true,
    rules: [
        { token: '', foreground: 'e4e4e7' },
        { token: 'keyword', foreground: 'f9a66c' },
        { token: 'keyword.type', foreground: 'fcd34d' },
        { token: 'type', foreground: 'fcd34d' },
        { token: 'macro', foreground: 'f0abfc' },
        { token: 'string', foreground: '86efac' },
        { token: 'string.escape', foreground: 'c4b5fd' },
        { token: 'number', foreground: 'c4b5fd' },
        { token: 'comment', foreground: 'a1a1aa', fontStyle: 'italic' },
        { token: 'identifier', foreground: 'e4e4e7' },
        { token: 'delimiter', foreground: 'd4d4d8' },
        { token: 'operator', foreground: 'd4d4d8' },
    ],
    colors: {
        'editor.background': '#09090b',
        'editor.foreground': '#e4e4e7',
        'editor.lineHighlightBackground': '#131316',
        'editor.lineHighlightBorder': '#00000000',
        'editor.selectionBackground': '#f9731640',
        'editor.inactiveSelectionBackground': '#f9731626',
        'editorCursor.foreground': '#f97316',
        'editorLineNumber.foreground': '#82828b',
        'editorLineNumber.activeForeground': '#fafafa',
        'editorGutter.background': '#09090b',
        'editorIndentGuide.background1': '#27272a',
        'editorWidget.background': '#18181b',
        'editorWidget.border': '#3f3f46',
        'editorSuggestWidget.background': '#18181b',
        'editorSuggestWidget.border': '#3f3f46',
        'editorSuggestWidget.selectedBackground': '#27272a',
        'editorHoverWidget.background': '#18181b',
        'editorHoverWidget.border': '#3f3f46',
        'scrollbarSlider.background': '#3f3f4680',
        'scrollbarSlider.hoverBackground': '#52525b99',
        focusBorder: '#f97316',
        // Plain brackets, as in the design; bracket-pair colouring stays off.
        ...Object.fromEntries([1, 2, 3, 4, 5, 6].map((n) => [`editorBracketHighlight.foreground${n}`, '#d4d4d8'])),
    },
});

export { monaco };
