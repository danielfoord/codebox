<script lang="ts">
    import { DropdownMenu } from 'bits-ui';

    import Button from './Button.svelte';
    import Icon from './Icon.svelte';
    import Logo from './Logo.svelte';
    import RunTools from './RunTools.svelte';
    import ThemeToggle from './ThemeToggle.svelte';
    import { getEditor } from '../lib/editor.svelte';

    interface Props {
        /** Asks before throwing the unsaved changes away. */
        onreset: () => void;
        /** Opens the phone's files sheet. */
        onfiles: () => void;
    }

    let { onreset, onfiles }: Props = $props();

    const editor = getEditor();
    const phone = $derived(editor.phone.current);

    const MENU_GAP = 6;
    const menuItem = 'flex h-11 w-full cursor-default items-center gap-3 rounded-lg px-3 outline-none data-highlighted:bg-hover';
</script>

<header class="flex h-[60px] shrink-0 items-center gap-3 border-b border-line pr-3 pl-4 md:h-[52px] md:pr-4">
    <a href="/" class="rounded-md" aria-label="Codebox home"><Logo size={phone ? 28 : 26} /></a>

    <div class="flex items-center gap-2 max-md:ml-auto md:ml-4">
        {#if editor.run.busy}
            <Button variant="danger" size="touch" onclick={() => editor.run.stop()}><Icon name="stop" size={12} />Stop</Button>
        {:else}
            <Button variant="primary" size="touch" title="Run (Ctrl/⌘+Enter)" onclick={() => editor.start('run')}>
                <Icon name="run" size={12} />Run
            </Button>
        {/if}
        {#if phone}
            {@render moreMenu()}
        {:else}
            <RunTools size="toolbar" />
        {/if}
    </div>

    {#if phone}
        <ThemeToggle class="size-11" />
    {:else}
        <div class="ml-auto flex items-center gap-2">
            <span class="mr-1.5 text-[13px] text-muted">{editor.saveLabel}</span>
            <ThemeToggle class="size-[34px]" />
            {#if editor.workspace.hasChanges}
                <Button variant="ghost" onclick={onreset}>Reset</Button>
            {/if}
            <Button disabled title="Coming soon"><Icon name="fork" size={14} />Fork</Button>
            <Button variant="inverse" disabled={editor.sharing} title="Save a snapshot and copy its link" onclick={() => editor.share()}>
                <Icon name="share" size={14} />{editor.sharing ? 'Sharing…' : 'Share'}
            </Button>
        </div>
    {/if}
</header>

{#snippet moreMenu()}
    <DropdownMenu.Root>
        <DropdownMenu.Trigger aria-label="More actions">
            {#snippet child({ props })}
                <Button {...props} size="icon"><Icon name="more" size={18} /></Button>
            {/snippet}
        </DropdownMenu.Trigger>
        <DropdownMenu.Portal>
            <DropdownMenu.Content
                align="end"
                sideOffset={MENU_GAP}
                class="z-50 w-56 rounded-xl border border-line-strong bg-raised p-1.5 text-sm text-fg-soft shadow-float outline-none"
            >
                <DropdownMenu.Item class={menuItem} onSelect={onfiles}><Icon name="files" />Files</DropdownMenu.Item>
                {#if editor.workspace.hasChanges}
                    <DropdownMenu.Item class={menuItem} onSelect={onreset}><Icon name="close" />Discard changes</DropdownMenu.Item>
                {/if}
                <DropdownMenu.Item class={menuItem} disabled={editor.sharing} onSelect={() => editor.share()}>
                    <Icon name="share" />Share
                </DropdownMenu.Item>
            </DropdownMenu.Content>
        </DropdownMenu.Portal>
    </DropdownMenu.Root>
{/snippet}
