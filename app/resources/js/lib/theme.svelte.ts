import { MediaQuery } from 'svelte/reactivity';

export type ThemeChoice = 'system' | 'light' | 'dark';

/** Kept in step with the inline script in resources/views/app.html, which applies the theme before first paint. */
export const THEME_KEY = 'codebox.theme';

const order: ThemeChoice[] = ['system', 'light', 'dark'];

export function parseChoice(value: string | null | undefined): ThemeChoice {
    return value === 'light' || value === 'dark' ? value : 'system';
}

export function isDark(choice: ThemeChoice, systemPrefersDark: boolean): boolean {
    return choice === 'dark' || (choice === 'system' && systemPrefersDark);
}

/** System, then light, then dark, then back to system. */
export function nextChoice(choice: ThemeChoice): ThemeChoice {
    return order[(order.indexOf(choice) + 1) % order.length];
}

/** The colour theme: the visitor's choice, falling back to their system setting, applied as .dark on <html>. */
export class Theme {
    choice = $state<ThemeChoice>('system');
    #system = new MediaQuery('prefers-color-scheme: dark');
    #storage: Storage | undefined;

    constructor(storage: Storage | undefined = globalThis.localStorage) {
        this.#storage = storage;
        this.choice = parseChoice(storage?.getItem(THEME_KEY));
    }

    get dark(): boolean {
        return isDark(this.choice, this.#system.current);
    }

    cycle(): void {
        this.choice = nextChoice(this.choice);
        if (this.choice === 'system') this.#storage?.removeItem(THEME_KEY);
        else this.#storage?.setItem(THEME_KEY, this.choice);
    }

    /** Mirrors the theme onto <html>; call from an effect so it follows the choice and the system setting. */
    apply(): void {
        document.documentElement.classList.toggle('dark', this.dark);
    }
}

/** The page's theme, shared by every component that shows or changes it. */
export const theme = new Theme();
