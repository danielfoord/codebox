// Loaded lazily by MonacoEditor.svelte so the editor bundle stays off the initial page load.
import * as monaco from 'monaco-editor/editor';
import 'monaco-editor/features/register.all';
import editorWorker from 'monaco-editor/editor/editor.worker?worker&url';

import '../../css/monaco.css';
import { registerRust } from './rust';
import { registerToml } from './toml';
import { moduleWorker } from './worker';

globalThis.MonacoEnvironment = {
    getWorker: () => moduleWorker(new URL(editorWorker, import.meta.url)),
};

registerRust(monaco);
registerToml(monaco);

/** One syntax palette per mode: the Brand page's colours for dark, and shades that pass 4.5:1 on white for light. */
interface Palette {
    background: string;
    text: string;
    punctuation: string;
    comment: string;
    keyword: string;
    function: string;
    string: string;
    macro: string;
    type: string;
    number: string;
    gutter: string;
    gutterActive: string;
    lineHighlight: string;
    widget: string;
    widgetBorder: string;
    selected: string;
}

const dark: Palette = {
    background: '#09090b',
    text: '#e4e4e7',
    punctuation: '#d4d4d8',
    comment: '#a1a1aa',
    keyword: '#f9a66c',
    function: '#93c5fd',
    string: '#86efac',
    macro: '#f0abfc',
    type: '#fcd34d',
    number: '#c4b5fd',
    gutter: '#82828b',
    gutterActive: '#fafafa',
    lineHighlight: '#131316',
    widget: '#18181b',
    widgetBorder: '#3f3f46',
    selected: '#27272a',
};

const light: Palette = {
    background: '#ffffff',
    text: '#18181b',
    punctuation: '#3f3f46',
    comment: '#71717a',
    keyword: '#c2410c',
    function: '#1d4ed8',
    string: '#15803d',
    macro: '#a21caf',
    type: '#a16207',
    number: '#6d28d9',
    gutter: '#71717a',
    gutterActive: '#09090b',
    lineHighlight: '#f4f4f5',
    widget: '#ffffff',
    widgetBorder: '#d4d4d8',
    selected: '#e4e4e7',
};

function defineTheme(name: string, base: 'vs' | 'vs-dark', p: Palette): void {
    const hex = (colour: string) => colour.slice(1);
    monaco.editor.defineTheme(name, {
        base,
        inherit: true,
        rules: [
            { token: '', foreground: hex(p.text) },
            { token: 'identifier', foreground: hex(p.text) },
            { token: 'keyword', foreground: hex(p.keyword) },
            { token: 'keyword.type', foreground: hex(p.type) },
            { token: 'type', foreground: hex(p.type) },
            { token: 'function', foreground: hex(p.function) },
            { token: 'macro', foreground: hex(p.macro) },
            { token: 'string', foreground: hex(p.string) },
            { token: 'string.escape', foreground: hex(p.number) },
            { token: 'number', foreground: hex(p.number) },
            { token: 'comment', foreground: hex(p.comment), fontStyle: 'italic' },
            { token: 'delimiter', foreground: hex(p.punctuation) },
            { token: 'operator', foreground: hex(p.punctuation) },
        ],
        colors: {
            'editor.background': p.background,
            'editor.foreground': p.text,
            'editor.lineHighlightBackground': p.lineHighlight,
            'editor.lineHighlightBorder': '#00000000',
            'editor.selectionBackground': '#f9731640',
            'editor.inactiveSelectionBackground': '#f9731626',
            'editorCursor.foreground': '#f97316',
            'editorLineNumber.foreground': p.gutter,
            'editorLineNumber.activeForeground': p.gutterActive,
            'editorGutter.background': p.background,
            'editorIndentGuide.background1': p.selected,
            'editorWidget.background': p.widget,
            'editorWidget.border': p.widgetBorder,
            'editorSuggestWidget.background': p.widget,
            'editorSuggestWidget.border': p.widgetBorder,
            'editorSuggestWidget.selectedBackground': p.selected,
            'editorSuggestWidget.foreground': p.punctuation,
            'editorSuggestWidget.selectedForeground': p.gutterActive,
            'editorSuggestWidget.focusHighlightForeground': p.gutterActive,
            'editorSuggestWidget.highlightForeground': p.gutterActive,
            'list.focusOutline': '#00000000',
            'editorSuggestWidget.focusOutline': '#00000000',
            // Completion kind glyphs (resources/css/monaco.css), in the syntax colours: ƒ like a function, m like
            // the design's module.
            'symbolIcon.functionForeground': p.function,
            'symbolIcon.moduleForeground': p.number,
            'symbolIcon.structForeground': p.type,
            'symbolIcon.keywordForeground': p.keyword,
            'editorHoverWidget.background': p.widget,
            'editorHoverWidget.border': p.widgetBorder,
            'scrollbarSlider.background': `${p.widgetBorder}80`,
            'scrollbarSlider.hoverBackground': `${p.gutter}99`,
            focusBorder: '#f97316',
            // Plain brackets, as in the design; bracket-pair colouring stays off.
            ...Object.fromEntries(
                [1, 2, 3, 4, 5, 6].map((n) => [`editorBracketHighlight.foreground${n}`, p.punctuation]),
            ),
        },
    });
}

defineTheme('codebox-dark', 'vs-dark', dark);
defineTheme('codebox-light', 'vs', light);

export { monaco };
