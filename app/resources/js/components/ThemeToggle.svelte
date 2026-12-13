<script lang="ts">
    import Icon, { type IconName } from './Icon.svelte';
    import { nextChoice, theme, type ThemeChoice } from '../lib/theme.svelte';

    let { class: className = '' }: { class?: string } = $props();

    const icons: Record<ThemeChoice, IconName> = { system: 'monitor', light: 'sun', dark: 'moon' };
    const names: Record<ThemeChoice, string> = { system: 'System', light: 'Light', dark: 'Dark' };

    $effect(() => theme.apply());
</script>

<button
    type="button"
    class="grid place-items-center rounded-lg text-muted hover:bg-hover hover:text-fg {className}"
    aria-label="Colour theme: {names[theme.choice]}"
    title="Colour theme: {names[theme.choice]}. Switch to {names[nextChoice(theme.choice)]}"
    onclick={() => theme.cycle()}><Icon name={icons[theme.choice]} size={16} /></button
>
