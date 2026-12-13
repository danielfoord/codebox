<script lang="ts">
    import { DropdownMenu } from 'bits-ui';
    import type { ClassValue } from 'svelte/elements';

    import Icon from './Icon.svelte';
    import type { Channel } from '../lib/run.svelte';

    interface Props {
        channel: Channel;
        disabled?: boolean;
        /** Height and visibility classes: 34 px in the toolbar, 44 px (touch) on phones. */
        class?: ClassValue;
    }

    let { channel = $bindable(), disabled = false, class: className }: Props = $props();

    const channels: { id: Channel; description: string }[] = [
        { id: 'stable', description: 'The latest Rust release' },
        { id: 'nightly', description: 'Unstable features with #![feature(...)]' },
    ];

    /** The menu's gap below (or above) the button, and its distance from the screen's edges. */
    const GAP = 6;
    const EDGE = 8;

    let content = $state<HTMLElement | null>(null);

    /**
     * Opens on the current channel, as a native select does, rather than on the menu as a whole. A frame later,
     * so a click's own focus on the button, which comes after the menu opens, doesn't take it back.
     */
    function focusChecked(event: Event) {
        event.preventDefault();
        requestAnimationFrame(() => content?.querySelector<HTMLElement>('[data-state="checked"]')?.focus());
    }

    function isChannel(value: string): value is Channel {
        return channels.some((option) => option.id === value);
    }
</script>

<DropdownMenu.Root>
    <DropdownMenu.Trigger
        {disabled}
        class={[
            'flex shrink-0 items-center gap-2 rounded-lg border border-line-strong bg-raised pr-2.5 pl-3 font-mono text-[13px] font-medium text-fg-soft transition-colors enabled:hover:bg-hover disabled:cursor-not-allowed disabled:opacity-40',
            className,
        ]}
        aria-label="Rust toolchain: {channel}"
        title="Rust toolchain: nightly allows #![feature(...)]"
    >
        <span class="size-2 rounded-full bg-success" aria-hidden="true"></span>{channel}
        <span class="text-muted"><Icon name="chevron" size={12} /></span>
    </DropdownMenu.Trigger>
    <DropdownMenu.Portal>
        <!-- Below the button, or above it when there's no room (the phone toolbar sits at the bottom). -->
        <DropdownMenu.Content
            bind:ref={content}
            align="start"
            sideOffset={GAP}
            loop
            onOpenAutoFocus={focusChecked}
            collisionPadding={EDGE}
            aria-label="Rust toolchain"
            class="z-50 w-72 rounded-[10px] border border-line-strong bg-raised p-1 text-sm text-fg-soft shadow-float outline-none"
        >
            <DropdownMenu.RadioGroup
                value={channel}
                onValueChange={(value) => {
                    if (isChannel(value)) channel = value;
                }}
            >
                {#each channels as option (option.id)}
                    <DropdownMenu.RadioItem
                        value={option.id}
                        class="flex w-full cursor-default items-start gap-2.5 rounded-md px-2.5 py-2 text-left outline-none data-highlighted:bg-hover"
                    >
                        {#snippet children({ checked })}
                            <span class="flex flex-1 flex-col gap-0.5">
                                <span class={['font-mono text-[13px] font-medium', checked ? 'text-fg' : 'text-fg-soft']}
                                    >{option.id}</span
                                >
                                <span class="text-xs text-muted">{option.description}</span>
                            </span>
                            <span class={['mt-0.5 text-accent', !checked && 'invisible']}><Icon name="check" size={14} /></span>
                        {/snippet}
                    </DropdownMenu.RadioItem>
                {/each}
            </DropdownMenu.RadioGroup>
        </DropdownMenu.Content>
    </DropdownMenu.Portal>
</DropdownMenu.Root>
