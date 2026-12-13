<script lang="ts" module>
    import type { ClassValue } from 'svelte/elements';

    /** The Brand page's buttons: the main action, a destructive one, the rest, quiet ones, and Share's. */
    export type ButtonVariant = 'primary' | 'danger' | 'secondary' | 'ghost' | 'inverse';
    /**
     * `toolbar`: 34 px, the desktop toolbar's. `touch`: 44 px on phones, 34 px from the md breakpoint up.
     * `phone`: 44 px, in phone-only places. `icon`: a 44 px square for an icon on its own.
     */
    export type ButtonSize = 'toolbar' | 'touch' | 'phone' | 'icon';

    const base =
        'inline-flex shrink-0 items-center justify-center gap-2 font-medium transition-colors disabled:cursor-not-allowed disabled:opacity-40';

    const variants: Record<ButtonVariant, string> = {
        primary: 'bg-ember-deep font-semibold text-white enabled:hover:bg-orange-600',
        danger: 'bg-red-700 font-semibold text-white enabled:hover:bg-red-600',
        secondary: 'border border-line-strong bg-raised text-fg-soft enabled:hover:bg-hover',
        ghost: 'text-fg-soft enabled:hover:bg-hover enabled:hover:text-fg',
        inverse: 'bg-inverse font-semibold text-on-inverse',
    };

    /** Filled buttons get a little more room on each side than outlined and quiet ones. */
    const filled: ReadonlySet<ButtonVariant> = new Set(['primary', 'danger', 'inverse']);

    function sizing(size: ButtonSize, isFilled: boolean): string {
        switch (size) {
            case 'toolbar':
                return `h-[34px] rounded-lg ${isFilled ? 'px-3.5' : 'px-3'}`;
            case 'touch':
                return `h-11 rounded-[10px] px-4 md:h-[34px] md:rounded-lg ${isFilled ? 'md:px-3.5' : 'md:px-3'}`;
            case 'phone':
                return 'h-11 rounded-lg px-3.5';
            case 'icon':
                return 'size-11 rounded-lg';
        }
    }

    /** A button's classes, for an element that only looks like one (a link, say). */
    export function buttonClass(variant: ButtonVariant, size: ButtonSize, extra?: ClassValue): ClassValue {
        return [base, variants[variant], sizing(size, filled.has(variant)), extra];
    }
</script>

<script lang="ts">
    import type { Snippet } from 'svelte';
    import type { HTMLButtonAttributes } from 'svelte/elements';

    interface Props extends Omit<HTMLButtonAttributes, 'class'> {
        variant?: ButtonVariant;
        size?: ButtonSize;
        class?: ClassValue;
        children: Snippet;
    }

    let { variant = 'secondary', size = 'toolbar', class: extra, type = 'button', children, ...rest }: Props = $props();
</script>

<button {type} class={buttonClass(variant, size, extra)} {...rest}>{@render children()}</button>
