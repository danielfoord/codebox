<script lang="ts">
    import Button from './Button.svelte';

    interface Props {
        title: string;
        message: string;
        /** The destructive action's label, e.g. "Delete". */
        action: string;
        onconfirm: () => void;
    }

    let { title, message, action, onconfirm }: Props = $props();

    const id = $props.id();
    let dialog = $state<HTMLDialogElement>();

    export function show(): void {
        dialog?.showModal();
    }

    function confirm() {
        dialog?.close();
        onconfirm();
    }
</script>

<!-- A modal <dialog>: it focuses Cancel, keeps focus inside, Escape cancels, and the page behind is inert. -->
<dialog
    bind:this={dialog}
    aria-labelledby="{id}-title"
    class="m-auto w-[min(400px,calc(100vw-32px))] rounded-[14px] border border-line-strong bg-raised p-6 text-sm text-fg-soft shadow-float backdrop:bg-black/50"
    onclick={(event) => event.target === dialog && dialog?.close()}
>
    <h2 id="{id}-title" class="font-display text-lg font-semibold text-fg">{title}</h2>
    <p class="mt-2 leading-relaxed text-muted">{message}</p>
    <div class="mt-6 flex justify-end gap-2">
        <Button size="touch" onclick={() => dialog?.close()}>Cancel</Button>
        <Button variant="danger" size="touch" onclick={confirm}>{action}</Button>
    </div>
</dialog>
