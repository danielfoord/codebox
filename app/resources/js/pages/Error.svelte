<script lang="ts">
    import Logo from '../components/Logo.svelte';
    import ThemeToggle from '../components/ThemeToggle.svelte';

    interface Props {
        error: {
            status: number;
            message: string;
        };
    }

    let { error }: Props = $props();

    interface Copy {
        title: string;
        body?: string;
    }

    const copy: Record<number, Copy> = {
        403: { title: 'You can’t open this' },
        404: { title: 'This page doesn’t exist', body: 'Check the link was copied in full, or start something new.' },
        419: { title: 'This page expired', body: 'Reload the page and try again.' },
        429: { title: 'Slow down a little', body: 'That was a lot of requests in a short time. Wait a minute, then try again.' },
        503: { title: 'Codebox is down for a moment', body: 'We’re restarting or updating. Try again in a minute.' },
    };
    const fallback: Copy = { title: 'Something went wrong on our side', body: 'Try again, or start a new project.' };

    const title = $derived((copy[error.status] ?? fallback).title);
    const body = $derived((copy[error.status] ?? fallback).body ?? error.message);
</script>

<svelte:head>
    <title>{title} · Codebox</title>
</svelte:head>

<div class="flex min-h-dvh flex-col bg-surface px-6 text-fg-soft">
    <header class="flex items-center justify-between py-5">
        <a href="/" aria-label="Codebox home"><Logo /></a>
        <ThemeToggle class="size-9" />
    </header>
    <main class="flex flex-1 items-center justify-center pb-24">
        <div class="w-full max-w-md rounded-2xl border border-line bg-panel p-8">
            <p class="font-mono text-sm font-medium text-accent">{error.status}</p>
            <h1 class="mt-2 font-display text-[28px] leading-tight font-semibold tracking-[-0.02em] text-fg">{title}</h1>
            <p class="mt-3 leading-relaxed text-muted">{body}</p>
            <a
                href="/"
                class="mt-6 inline-flex h-10 items-center rounded-lg bg-ember-deep px-4 text-sm font-semibold text-white hover:bg-orange-600"
                >Start a new project</a
            >
        </div>
    </main>
</div>
