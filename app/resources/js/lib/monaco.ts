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

// vs-dark with the app's zinc-950 surface so the editor blends into the layout.
monaco.editor.defineTheme('codebox', {
    base: 'vs-dark',
    inherit: true,
    rules: [],
    colors: {
        'editor.background': '#09090b',
        'editor.lineHighlightBackground': '#18181b',
        'editorGutter.background': '#09090b',
    },
});

export { monaco };
