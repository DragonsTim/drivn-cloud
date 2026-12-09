<script>
	import { Folder, ChevronRight, HardDrive } from '@lucide/svelte';
	import { api } from '#lib/api.js';
	import { toastError } from '#lib/state.svelte.js';

	/** Picks a destination folder; onpick(folderId | null) for the drive root. */
	let { items, onpick, onclose } = $props();
	let el = $state();
	let trail = $state([]); // [{id, name}]
	let folders = $state([]);
	const moving = $derived(new Set(items.map((i) => i.id)));
	const current = $derived(trail.at(-1)?.id ?? null);

	$effect(() => {
		el.showModal();
	});

	$effect(() => {
		api(`/api/files${current ? `?parent=${current}` : ''}`)
			.then((list) => (folders = list.filter((f) => f.is_dir && !moving.has(f.id)).sort((a, b) => a.name.localeCompare(b.name))))
			.catch(toastError);
	});
</script>

<dialog bind:this={el} onclose={onclose}>
	<h2>Move {items.length === 1 ? `“${items[0].name}”` : `${items.length} items`}</h2>
	<nav class="trail">
		<button onclick={() => (trail = [])}><HardDrive size={16} /> My Drive</button>
		{#each trail as t, i}
			<ChevronRight size={16} />
			<button onclick={() => (trail = trail.slice(0, i + 1))}>{t.name}</button>
		{/each}
	</nav>
	<ul>
		{#each folders as f (f.id)}
			<li><button onclick={() => (trail = [...trail, { id: f.id, name: f.name }])}><Folder size={18} /> {f.name}</button></li>
		{:else}
			<li class="muted empty">No folders</li>
		{/each}
	</ul>
	<div class="actions">
		<button class="btn" onclick={() => el.close()}>Cancel</button>
		<button class="btn primary" onclick={() => { onpick(current); el.close(); }}>Move here</button>
	</div>
</dialog>

<style>
	dialog {
		border: none;
		border-radius: 24px;
		padding: 24px;
		width: min(460px, calc(100vw - 32px));
		background: var(--bg);
		color: var(--text);
		box-shadow: var(--shadow);
	}
	dialog::backdrop {
		background: rgba(0, 0, 0, 0.4);
	}
	h2 {
		margin: 0 0 12px;
		font-size: 20px;
		font-weight: 500;
	}
	.trail {
		display: flex;
		align-items: center;
		flex-wrap: wrap;
		gap: 4px;
		color: var(--text-muted);
	}
	.trail button,
	li button {
		display: flex;
		align-items: center;
		gap: 8px;
		border: none;
		background: none;
		cursor: pointer;
		padding: 6px 8px;
		border-radius: 8px;
	}
	.trail button:hover,
	li button:hover {
		background: var(--bg-hover);
	}
	ul {
		list-style: none;
		padding: 0;
		margin: 12px 0;
		height: 260px;
		overflow: auto;
		border: 1px solid var(--border);
		border-radius: 8px;
	}
	li button {
		width: 100%;
	}
	.empty {
		padding: 12px;
	}
	.actions {
		display: flex;
		justify-content: flex-end;
		gap: 8px;
	}
</style>
