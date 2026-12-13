<script lang="ts">
    import Button from './Button.svelte';

    interface Props {
        /** What stopped working, as a sentence's subject: "The editor". */
        what: string;
        /** Shows it again from scratch: the boundary's reset. */
        onretry: () => void;
    }

    let { what, onretry }: Props = $props();
</script>

<!-- What a <svelte:boundary> shows when its part of the page fails: the rest keeps working. -->
<div class="grid h-full place-items-center bg-panel p-6" role="alert">
    <div class="flex max-w-[48ch] flex-col items-start gap-2">
        <h2 class="font-display text-lg font-semibold text-fg">{what} stopped working</h2>
        <p class="text-sm leading-[1.55] text-muted">
            Something went wrong showing it. Your code is safe: it’s kept in this browser as you type.
        </p>
        <Button size="touch" class="mt-1" onclick={onretry}>Try again</Button>
    </div>
</div>
