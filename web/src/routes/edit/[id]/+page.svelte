<script>
	import { ArrowLeft } from '@lucide/svelte';
	import { page } from '$app/state';
	import OfficeFrame from '#lib/components/OfficeFrame.svelte';
	import { api } from '#lib/api.js';

	const id = $derived(Number(page.params.id));
	let info = $state(null);

	$effect(() => {
		api(`/api/files/${id}`).then((i) => (info = i)).catch(() => {});
	});

	function back() {
		if (history.length > 1) history.back();
		else location.href = info?.parent_id ? `/folder/${info.parent_id}` : '/';
	}
</script>

<svelte:head><title>{info?.name ?? 'Editor'} · Drivn</title></svelte:head>

<div class="editor">
	<header>
		<button class="icon-btn" onclick={back} aria-label="Back to Drive"><ArrowLeft size={20} /></button>
		<span>{info?.name ?? ''}</span>
	</header>
	<div class="frame">
		{#key id}<OfficeFrame fileId={id} action="edit" />{/key}
	</div>
</div>

<style>
	.editor {
		height: 100vh;
		display: flex;
		flex-direction: column;
	}
	header {
		display: flex;
		align-items: center;
		gap: 8px;
		padding: 4px 8px;
		font-size: 16px;
	}
	.frame {
		flex: 1;
		display: flex;
		flex-direction: column;
	}
	.frame > :global(*) {
		flex: 1;
	}
</style>
