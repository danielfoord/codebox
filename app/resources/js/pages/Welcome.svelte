<script lang="ts">
    interface Props {
        laravelVersion: string;
    }

    let { laravelVersion }: Props = $props();
</script>

<svelte:head>
    <title>Codebox</title>
</svelte:head>

<div class="flex min-h-screen flex-col items-center justify-center gap-3 bg-zinc-950 p-8 text-zinc-100">
    <h1 class="text-3xl font-semibold">Codebox</h1>
    <p class="text-zinc-400">A multi-file Rust sandbox in your browser. Coming soon.</p>
    <p class="text-xs text-zinc-600">Laravel for Rust {laravelVersion}</p>
</div>
