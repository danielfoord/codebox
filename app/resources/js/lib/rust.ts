import type * as Monaco from 'monaco-editor/editor';
import { conf, language } from 'monaco-editor/languages/definitions/rust/rust';

/**
 * Monaco's Rust grammar, plus the tokens the design colours that it doesn't emit: every macro call (it
 * only knows a fixed list, as keywords), function names at definitions and calls, and type names.
 * Registered in place of monaco-editor's own Rust registration, whose lazy loader would replace these rules.
 */
export function registerRust(monaco: typeof Monaco): void {
    monaco.languages.register({ id: 'rust', extensions: ['.rs'], aliases: ['Rust', 'rust'] });
    monaco.languages.setLanguageConfiguration('rust', conf);
    monaco.languages.setMonarchTokensProvider('rust', {
        ...language,
        tokenizer: {
            ...language.tokenizer,
            root: [
                // `println!(`, but not the `!=` in `a!=b`.
                [/[a-zA-Z_][a-zA-Z0-9_]*!(?!=)/, 'macro'],
                [/(fn)(\s+)([a-zA-Z_][a-zA-Z0-9_]*)/, ['keyword', 'white', 'function']],
                // Calls, including turbofish (`parse::<u32>(`); `if (` and friends stay keywords.
                [
                    /[a-z_][a-zA-Z0-9_]*(?=(::<[^>]*>)?\()/,
                    { cases: { '@keywords': 'keyword', '@default': 'function' } },
                ],
                [
                    /[A-Z][a-zA-Z0-9_]*/,
                    {
                        cases: {
                            '@typeKeywords': 'keyword.type',
                            '@keywords': 'keyword',
                            '@supportConstants': 'keyword',
                            '@constants': 'keyword',
                            '@default': 'type',
                        },
                    },
                ],
                ...language.tokenizer.root,
            ],
        },
    });
}
