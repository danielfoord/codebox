import { expect, type Page } from '@playwright/test';

const CARGO_TOML = '[package]\nname = "playground"\nversion = "0.1.0"\nedition = "2024"\n\n[dependencies]\n';

/**
 * Opens a new project; with `main` (and optionally `cargo`), as if the visitor had left that src/main.rs as an unsaved draft. Seeding
 * the draft beats typing: Monaco's select-all shortcut never reaches it in headless Chrome on macOS. The draft is
 * written once per tab, so a reload behaves as it would for a visitor.
 */
export async function openEditor(page: Page, main?: string, cargo: string = CARGO_TOML): Promise<void> {
    if (main !== undefined) {
        const draft = {
            files: [
                { path: 'src/main.rs', content: main },
                { path: 'Cargo.toml', content: cargo },
            ],
            tabs: ['src/main.rs'],
            active: 'src/main.rs',
        };
        await page.addInitScript((value: string) => {
            if (sessionStorage.getItem('e2e:seeded')) return;
            localStorage.setItem('codebox:draft:new', value);
            sessionStorage.setItem('e2e:seeded', '1');
        }, JSON.stringify(draft));
    }
    await page.goto('/');
    await expect(page.locator('.monaco-editor .view-lines')).toContainText(main?.slice(0, 12) ?? 'mod greeting;');
}

/** The visible text of the open file, with Monaco's non-breaking spaces turned back into spaces. */
export async function editorText(page: Page): Promise<string> {
    const text = await page.locator('.monaco-editor .view-lines').innerText();
    return text.replaceAll(' ', ' ');
}

/**
 * Monaco's own shortcuts. In headless Chrome it binds them to Ctrl on every platform, and on macOS ⌘ would go to
 * Chrome's native edit commands instead, so `ControlOrMeta` won't do.
 */
export async function shortcut(page: Page, keys: string): Promise<void> {
    await page.locator('.monaco-editor .view-lines').click();
    await expect(page.locator('.monaco-editor.focused')).toBeVisible();
    await page.keyboard.press(`Control+${keys}`);
}

/** Waits for a run to finish (the output panel offers Clear only then) and returns its status line. */
export async function finishedStatus(page: Page): Promise<string> {
    // A run starts a fresh sandbox, so allow for a cold one on a busy CI machine.
    await expect(page.getByRole('button', { name: 'Clear' })).toBeVisible({ timeout: 60_000 });
    return (await page.getByRole('status').textContent())?.trim() ?? '';
}

/** The output panel, and the run's output (the transcript) inside it. */
export const panel = (page: Page) => page.locator('section[aria-label="Output"]');
export const output = (page: Page) => panel(page).locator('pre');
