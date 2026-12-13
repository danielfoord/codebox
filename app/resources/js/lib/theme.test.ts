import { describe as group, expect, it } from 'vite-plus/test';

import { isDark, nextChoice, parseChoice } from './theme.svelte';

group('theme', () => {
    it('falls back to the system setting for anything but light or dark', () => {
        expect(parseChoice('light')).toBe('light');
        expect(parseChoice('dark')).toBe('dark');
        expect(parseChoice(null)).toBe('system');
        expect(parseChoice('sepia')).toBe('system');
    });

    it('follows the system only when the choice is system', () => {
        expect(isDark('system', true)).toBe(true);
        expect(isDark('system', false)).toBe(false);
        expect(isDark('light', true)).toBe(false);
        expect(isDark('dark', false)).toBe(true);
    });

    it('cycles system, light, dark', () => {
        expect(nextChoice('system')).toBe('light');
        expect(nextChoice('light')).toBe('dark');
        expect(nextChoice('dark')).toBe('system');
    });
});
