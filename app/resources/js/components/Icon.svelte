<script lang="ts" module>
    // 16 px grid, 1.6 stroke, round caps: the icon set on the Brand page's components sheet.
    const strokes = {
        plus: 'M8 3v10M3 8h10',
        chevron: 'M4.5 6l3.5 3.5L11.5 6',
        share: 'M8 10V2M5 5l3-3 3 3M3 9v4.5h10V9',
        fork: 'M4 2v3c0 1.5 1 2.5 2.5 2.5h3C11 7.5 12 6.5 12 5V2M8 7.5V14',
        close: 'M4 4l8 8M12 4l-8 8',
        rename: 'M10.5 2.5l3 3L6 13H3v-3z',
        trash: 'M3 4.5h10M6.5 4.5V3h3v1.5M4.5 4.5l.7 9h5.6l.7-9',
        code: 'M5.5 4.5L2 8l3.5 3.5M10.5 4.5L14 8l-3.5 3.5',
        terminal: 'M2 3.5h12v9H2zM4.5 6.5L6.5 8l-2 1.5M8.5 10h3',
        files: 'M4 1.5h5.5l3 3v10h-8.5zM9.5 1.5v3h3',
        more: 'M3.5 8h.01M8 8h.01M12.5 8h.01',
    } as const;
    const fills = {
        run: 'M4 2.5l9 5.5-9 5.5z',
        stop: 'M3.5 3.5h9v9h-9z',
    } as const;

    export type IconName = keyof typeof strokes | keyof typeof fills;

    function isFilled(name: IconName): name is keyof typeof fills {
        return name in fills;
    }
</script>

<script lang="ts">
    interface Props {
        name: IconName;
        size?: number;
    }

    let { name, size = 16 }: Props = $props();

    const fill = $derived(isFilled(name) ? fills[name] : null);
    const stroke = $derived(isFilled(name) ? null : strokes[name]);
</script>

<svg width={size} height={size} viewBox="0 0 16 16" aria-hidden="true" class="shrink-0">
    {#if fill}
        <path d={fill} fill="currentColor" stroke="currentColor" stroke-width="1" stroke-linejoin="round" />
    {:else if stroke}
        <path
            d={stroke}
            fill="none"
            stroke="currentColor"
            stroke-width={name === 'more' ? 2.6 : 1.6}
            stroke-linecap="round"
            stroke-linejoin="round"
        />
    {/if}
</svg>
