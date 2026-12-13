<script lang="ts" module>
    // 16 px grid, 1.6 stroke, round caps: the icon set on the Brand page's components sheet.
    const strokes = {
        plus: 'M8 3v10M3 8h10',
        check: 'M3 8.5l3 3 7-7',
        alert: 'M8 2l6.5 11.5h-13zM8 6.5v3M8 11.5v.1',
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
        sun: 'M8 5.5a2.5 2.5 0 1 0 0 5 2.5 2.5 0 0 0 0-5zM8 1.5v1.5M8 13v1.5M1.5 8H3M13 8h1.5M3.4 3.4l1.1 1.1M11.5 11.5l1.1 1.1M3.4 12.6l1.1-1.1M11.5 4.5l1.1-1.1',
        moon: 'M13.5 9.5A5.5 5.5 0 0 1 6.5 2.5a5.5 5.5 0 1 0 7 7z',
        monitor: 'M2 3h12v8H2zM6 14h4M8 11v3',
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
