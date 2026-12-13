<script lang="ts">
    import Icon from './Icon.svelte';
    import type { Channel } from '../lib/run.svelte';

    interface Props {
        channel: Channel;
        disabled?: boolean;
        /** Height and visibility classes: 34 px in the toolbar, 44 px (touch) on phones. */
        class?: string;
    }

    let { channel = $bindable(), disabled = false, class: className = '' }: Props = $props();

    const channels: { id: Channel; description: string }[] = [
        { id: 'stable', description: 'The latest Rust release' },
        { id: 'nightly', description: 'Unstable features with #![feature(...)]' },
    ];

    const id = $props.id();
    let trigger = $state<HTMLButtonElement>();
    let menu = $state<HTMLElement>();
    let open = $state(false);

    const GAP = 6;
    const EDGE = 8;

    // Placed below the button before it shows, so it never flashes elsewhere...
    function onbeforetoggle(event: ToggleEvent) {
        if (event.newState !== 'open' || !trigger || !menu) return;
        const button = trigger.getBoundingClientRect();
        menu.style.left = `${button.left}px`;
        menu.style.top = `${button.bottom + GAP}px`;
    }

    // ...then, once it has a size, kept on screen: above the button when there's no room below (the phone
    // toolbar sits at the bottom).
    function ontoggle(event: ToggleEvent) {
        open = event.newState === 'open';
        if (!open || !trigger || !menu) return;
        const button = trigger.getBoundingClientRect();
        if (button.bottom + GAP + menu.offsetHeight > window.innerHeight) {
            menu.style.top = `${button.top - GAP - menu.offsetHeight}px`;
        }
        menu.style.left = `${Math.max(EDGE, Math.min(button.left, window.innerWidth - menu.offsetWidth - EDGE))}px`;
        menu.querySelector<HTMLElement>('[aria-checked="true"]')?.focus();
    }

    function choose(next: Channel) {
        channel = next;
        menu?.hidePopover();
        trigger?.focus();
    }

    // Arrow keys move between the choices, as in a native menu.
    function onkeydown(event: KeyboardEvent) {
        if (!menu || !['ArrowDown', 'ArrowUp', 'Home', 'End'].includes(event.key)) return;
        event.preventDefault();
        const items = [...menu.querySelectorAll<HTMLElement>('[role="menuitemradio"]')];
        const current = items.indexOf(document.activeElement as HTMLElement);
        const next = {
            ArrowDown: (current + 1) % items.length,
            ArrowUp: (current - 1 + items.length) % items.length,
            Home: 0,
            End: items.length - 1,
        }[event.key];
        items[next ?? 0]?.focus();
    }
</script>

<button
    bind:this={trigger}
    type="button"
    class="flex shrink-0 items-center gap-2 rounded-lg border border-line-strong bg-raised pr-2.5 pl-3 font-mono text-[13px] font-medium text-fg-soft transition-colors enabled:hover:bg-hover disabled:cursor-not-allowed disabled:opacity-40 {className}"
    aria-label="Rust toolchain: {channel}"
    aria-haspopup="menu"
    aria-expanded={open}
    title="Rust toolchain: nightly allows #![feature(...)]"
    popovertarget="{id}-channels"
    {disabled}
>
    <span class="size-2 rounded-full bg-success" aria-hidden="true"></span>{channel}
    <span class="text-muted"><Icon name="chevron" size={12} /></span>
</button>

<div
    bind:this={menu}
    id="{id}-channels"
    popover
    role="menu"
    tabindex="-1"
    aria-label="Rust toolchain"
    class="fixed inset-auto m-0 w-72 rounded-[10px] border border-line-strong bg-raised p-1 text-sm text-fg-soft shadow-float"
    {onbeforetoggle}
    {ontoggle}
    {onkeydown}
>
    {#each channels as option (option.id)}
        {@const checked = option.id === channel}
        <button
            type="button"
            role="menuitemradio"
            aria-checked={checked}
            class="flex w-full items-start gap-2.5 rounded-md px-2.5 py-2 text-left outline-none hover:bg-hover focus-visible:bg-hover"
            onclick={() => choose(option.id)}
        >
            <span class="flex flex-1 flex-col gap-0.5">
                <span class={['font-mono text-[13px] font-medium', checked ? 'text-fg' : 'text-fg-soft']}>{option.id}</span>
                <span class="text-xs text-muted">{option.description}</span>
            </span>
            <span class={['mt-0.5 text-accent', !checked && 'invisible']}><Icon name="check" size={14} /></span>
        </button>
    {/each}
</div>
