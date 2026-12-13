<script lang="ts">
    import { untrack, type Snippet } from 'svelte';

    import { setEditor, type EditorSession } from '../lib/editor.svelte';

    interface Props {
        session: EditorSession;
        children: Snippet;
    }

    let { session, children }: Props = $props();

    // A test's wrapper: gives the component under test the editor it would find on the page. Context is set once,
    // when it mounts, so a later session wouldn't reach the component anyway.
    setEditor(untrack(() => session));
</script>

{@render children()}
