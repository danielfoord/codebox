// Monaco ships its Rust grammar without type declarations.
declare module 'monaco-editor/languages/definitions/rust/rust' {
    import type { languages } from 'monaco-editor/editor';

    export const conf: languages.LanguageConfiguration;
    export const language: languages.IMonarchLanguage & {
        tokenizer: Record<string, languages.IMonarchLanguageRule[]>;
    };
}
