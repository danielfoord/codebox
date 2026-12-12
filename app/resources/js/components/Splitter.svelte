<script lang="ts">
    interface Props {
        size: number;
        orientation: 'vertical' | 'horizontal';
        min: number;
        max: number;
        /** Dragging towards the start (left/up) grows the pane, e.g. for a bottom panel. */
        invert?: boolean;
        label: string;
    }

    let { size = $bindable(), orientation, min, max, invert = false, label }: Props = $props();

    let drag: { pointer: number; size: number } | null = null;

    const position = (event: PointerEvent) => (orientation === 'vertical' ? event.clientX : event.clientY);
    const clamp = (value: number) => Math.min(max, Math.max(min, value));

    function start(event: PointerEvent) {
        (event.currentTarget as HTMLElement).setPointerCapture(event.pointerId);
        drag = { pointer: position(event), size };
    }

    function move(event: PointerEvent) {
        if (!drag) return;
        const delta = position(event) - drag.pointer;
        size = clamp(drag.size + (invert ? -delta : delta));
    }

    function nudge(event: KeyboardEvent) {
        const keys = orientation === 'vertical' ? ['ArrowLeft', 'ArrowRight'] : ['ArrowUp', 'ArrowDown'];
        const direction = keys.indexOf(event.key);
        if (direction === -1) return;
        event.preventDefault();
        const step = (direction === 1 ? 16 : -16) * (invert ? -1 : 1);
        size = clamp(size + step);
    }
</script>

<!-- A focusable separator with a value is an interactive widget in WAI-ARIA; Svelte's a11y check treats every separator as static. -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
<div
    role="separator"
    tabindex="0"
    aria-label={label}
    aria-orientation={orientation}
    aria-valuenow={size}
    aria-valuemin={min}
    aria-valuemax={max}
    class={[
        'shrink-0 bg-zinc-800 transition-colors hover:bg-orange-500/60 focus-visible:bg-orange-500/60 focus-visible:outline-none',
        orientation === 'vertical' ? 'w-1 cursor-col-resize' : 'h-1 cursor-row-resize',
    ]}
    onpointerdown={start}
    onpointermove={move}
    onpointerup={() => (drag = null)}
    onkeydown={nudge}
></div>
