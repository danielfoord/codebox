<script lang="ts">
    interface Props {
        /** Height of the mark in px; the wordmark scales with it. */
        size?: number;
        wordmark?: boolean;
    }

    let { size = 26, wordmark = true }: Props = $props();
</script>

<!-- The mark: a prompt in a box. Geometry from the Brand page's construction sheet. -->
<span class="inline-flex items-center gap-2.5 text-zinc-50">
    <svg width={size} height={size} viewBox="0 0 48 48" aria-hidden="true">
        <rect x="2" y="2" width="44" height="44" rx="12" fill="#f97316" />
        <path
            d="M15 17l8 7-8 7"
            fill="none"
            stroke="#09090b"
            stroke-width={size <= 32 ? 5.5 : 4.5}
            stroke-linecap="round"
            stroke-linejoin="round"
        />
        <rect x="26" y="29" width="9" height={size <= 32 ? 5.5 : 4.5} rx="1.5" fill="#09090b" />
    </svg>
    {#if wordmark}
        <span class="font-display font-semibold tracking-[-0.035em]" style:font-size="{size * 0.66}px">codebox</span>
    {/if}
</span>
