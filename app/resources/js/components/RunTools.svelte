<script lang="ts">
    import Button from './Button.svelte';
    import ChannelPicker from './ChannelPicker.svelte';
    import { getEditor, tools } from '../lib/editor.svelte';

    interface Props {
        /** In the desktop toolbar (34 px) or the phone's strip under the code (44 px, for touch). */
        size: 'toolbar' | 'phone';
    }

    let { size }: Props = $props();

    const editor = getEditor();
</script>

<ChannelPicker bind:channel={editor.channel} disabled={editor.run.busy} class={size === 'toolbar' ? 'h-[34px]' : 'h-11'} />
{#each tools as tool (tool.mode)}
    <Button {size} disabled={editor.run.busy} title={tool.title} onclick={() => editor.start(tool.mode)}>{tool.label}</Button>
{/each}
