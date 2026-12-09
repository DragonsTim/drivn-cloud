<script>
	import { SvelteSet } from 'svelte/reactivity';
	import { List, LayoutGrid, ArrowUp, ArrowDown, X } from '@lucide/svelte';
	import FileIcon from './FileIcon.svelte';
	import { formatSize, formatDate } from '#lib/format.js';

	/**
	 * items: entries to show
	 * actions(selected) -> [{label, icon, run(selected), key?: 'delete'|'rename', danger?}]
	 * onopen(item), ondropfiles(dataTransfer) for uploads, onmove(ids, folder) for drag-to-move
	 * column: extra column {label, value(item)}; thumb(item) -> url | null;
	 * thumbmissing(item) -> Promise<bool>: try to create a missing thumbnail (true = retry)
	 */
	let {
		items = [],
		loading = false,
		actions = () => [],
		onopen,
		ondropfiles = null,
		onmove = null,
		column = null,
		thumb = null,
		thumbmissing = null,
		empty = 'Nothing here yet',
		order = $bindable([]) // out: items in display order, so the viewer pages through them the same way
	} = $props();

	let view = $state(localStorage.getItem('drivn-view') || 'list');
	let sort = $state(JSON.parse(localStorage.getItem('drivn-sort') || '{"key":"name","asc":true}'));
	const selected = new SvelteSet();
	let cursor = $state(-1);
	let anchor = -1;
	let menu = $state(null); // {x, y}
	let dropActive = $state(false);
	let dropFolder = $state(null);
	let container = $state();

	$effect(() => localStorage.setItem('drivn-view', view));
	$effect(() => localStorage.setItem('drivn-sort', JSON.stringify(sort)));

	const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });
	const sorted = $derived.by(() => {
		const dir = sort.asc ? 1 : -1;
		const by = {
			name: (a, b) => collator.compare(a.name, b.name),
			size: (a, b) => a.size - b.size,
			modified: (a, b) => a.modified_at - b.modified_at
		}[sort.key];
		// Folders always first, like Drive.
		return [...items].sort((a, b) => b.is_dir - a.is_dir || dir * by(a, b) || collator.compare(a.name, b.name));
	});

	$effect(() => {
		order = sorted;
	});

	// New item list (navigation, reload): drop selections that no longer exist.
	$effect(() => {
		const ids = new Set(items.map((i) => i.id));
		for (const id of [...selected]) if (!ids.has(id)) selected.delete(id);
		if (cursor >= items.length) cursor = items.length - 1;
	});

	const selectedItems = $derived(sorted.filter((i) => selected.has(i.id)));
	const toolbarActions = $derived(selectedItems.length ? actions(selectedItems) : []);

	function setSort(key) {
		sort = sort.key === key ? { key, asc: !sort.asc } : { key, asc: true };
	}

	function select(index, e) {
		const item = sorted[index];
		if (e?.shiftKey && anchor >= 0) {
			if (!(e.metaKey || e.ctrlKey)) selected.clear();
			const [a, b] = [Math.min(anchor, index), Math.max(anchor, index)];
			for (let i = a; i <= b; i++) selected.add(sorted[i].id);
		} else if (e?.metaKey || e?.ctrlKey) {
			selected.has(item.id) ? selected.delete(item.id) : selected.add(item.id);
			anchor = index;
		} else {
			selected.clear();
			selected.add(item.id);
			anchor = index;
		}
		cursor = index;
	}

	function onclick(index, e) {
		// Touch: tap opens directly unless we're in multi-select.
		if (e.pointerType === 'touch' && !selected.size) return onopen?.(sorted[index]);
		select(index, e);
	}

	function oncontextmenu(index, e) {
		e.preventDefault();
		if (!selected.has(sorted[index].id)) select(index);
		menu = { x: Math.min(e.clientX, innerWidth - 220), y: Math.min(e.clientY, innerHeight - 300) };
	}

	function columns() {
		if (view !== 'grid' || !container) return 1;
		const grid = container.querySelector('.grid');
		return grid ? getComputedStyle(grid).gridTemplateColumns.split(' ').length : 1;
	}

	function move(delta, e) {
		if (!sorted.length) return;
		const next = Math.max(0, Math.min(sorted.length - 1, (cursor < 0 ? -delta : cursor) + delta));
		if (e.shiftKey) {
			if (anchor < 0) anchor = cursor < 0 ? next : cursor;
			select(next, { shiftKey: true });
		} else select(next);
		container.querySelector(`[data-index="${next}"]`)?.scrollIntoView({ block: 'nearest' });
	}

	function runKey(key) {
		const a = toolbarActions.find((x) => x.key === key);
		if (a) a.run(selectedItems);
	}

	function onkeydown(e) {
		if (e.target.closest('input, textarea')) return;
		const mod = e.metaKey || e.ctrlKey;
		if (e.key === 'ArrowDown') move(columns(), e);
		else if (e.key === 'ArrowUp') move(-columns(), e);
		else if (e.key === 'ArrowRight' && view === 'grid') move(1, e);
		else if (e.key === 'ArrowLeft' && view === 'grid') move(-1, e);
		else if (e.key === 'Home') move(-sorted.length, e);
		else if (e.key === 'End') move(sorted.length, e);
		else if (e.key === 'Enter' && cursor >= 0) onopen?.(sorted[cursor]);
		else if (e.key === 'a' && mod) sorted.forEach((i) => selected.add(i.id));
		else if (e.key === 'Escape') {
			selected.clear();
			menu = null;
		} else if (e.key === 'Delete' || (e.key === 'Backspace' && mod)) runKey('delete');
		else if (e.key === 'F2') runKey('rename');
		else return;
		e.preventDefault();
	}

	// ---- drag & drop ----
	const isFiles = (e) => [...(e.dataTransfer?.types || [])].includes('Files');

	function ondragstart(item, e) {
		if (!onmove) return e.preventDefault();
		if (!selected.has(item.id)) {
			selected.clear();
			selected.add(item.id);
		}
		e.dataTransfer.setData('application/x-drivn-ids', JSON.stringify([...selected]));
		e.dataTransfer.effectAllowed = 'move';
	}

	function onfolderdragover(item, e) {
		const internal = [...e.dataTransfer.types].includes('application/x-drivn-ids');
		if (item.is_dir && internal && onmove && !selected.has(item.id)) {
			e.preventDefault();
			e.stopPropagation();
			dropFolder = item.id;
		}
	}

	function onfolderdrop(item, e) {
		const raw = e.dataTransfer.getData('application/x-drivn-ids');
		dropFolder = null;
		if (!raw || !item.is_dir) return;
		e.preventDefault();
		e.stopPropagation();
		onmove(JSON.parse(raw).filter((id) => id !== item.id), item);
	}

	function ondragover(e) {
		if (ondropfiles && isFiles(e)) {
			e.preventDefault();
			dropActive = true;
		}
	}

	function ondrop(e) {
		dropActive = false;
		if (ondropfiles && isFiles(e)) {
			e.preventDefault();
			ondropfiles(e.dataTransfer);
		}
	}

	async function thumbError(item, img) {
		img.style.display = 'none';
		if (await thumbmissing?.(item)) {
			img.src = `${thumb(item)}&retry=1`;
			img.style.display = '';
		}
	}
</script>

<svelte:window onclick={() => (menu = null)} onkeydown={(e) => e.key === 'Escape' && (menu = null)} />

<div
	class="browser"
	role="region"
	aria-label="File area"
	class:drop={dropActive}
	bind:this={container}
	{ondragover}
	ondragleave={(e) => !container.contains(e.relatedTarget) && (dropActive = false)}
	{ondrop}
>
	<div class="toolbar">
		{#if selectedItems.length}
			<button class="icon-btn" onclick={() => selected.clear()} aria-label="Clear selection"><X size={18} /></button>
			<span class="count">{selectedItems.length} selected</span>
			{#each toolbarActions as a}
				<button class="icon-btn" class:danger={a.danger} title={a.label} aria-label={a.label} onclick={() => a.run(selectedItems)}>
					<a.icon size={18} />
				</button>
			{/each}
		{:else}
			<span class="spacer"></span>
		{/if}
		<div class="views" role="group" aria-label="View">
			<button class:on={view === 'list'} onclick={() => (view = 'list')} aria-label="List view" aria-pressed={view === 'list'}><List size={18} /></button>
			<button class:on={view === 'grid'} onclick={() => (view = 'grid')} aria-label="Grid view" aria-pressed={view === 'grid'}><LayoutGrid size={18} /></button>
		</div>
	</div>

	<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
	<div class="items" tabindex="0" role="listbox" aria-multiselectable="true" aria-label="Files" {onkeydown}>
		{#if loading && !items.length}
			<p class="empty muted">Loading…</p>
		{:else if !items.length}
			<p class="empty muted">{empty}</p>
		{:else if view === 'list'}
			<div class="row head" role="presentation">
				<button class="col name" onclick={() => setSort('name')}>
					Name {#if sort.key === 'name'}{#if sort.asc}<ArrowUp size={14} />{:else}<ArrowDown size={14} />{/if}{/if}
				</button>
				{#if column}<span class="col extra">{column.label}</span>{/if}
				<button class="col date" onclick={() => setSort('modified')}>
					Modified {#if sort.key === 'modified'}{#if sort.asc}<ArrowUp size={14} />{:else}<ArrowDown size={14} />{/if}{/if}
				</button>
				<button class="col size" onclick={() => setSort('size')}>
					Size {#if sort.key === 'size'}{#if sort.asc}<ArrowUp size={14} />{:else}<ArrowDown size={14} />{/if}{/if}
				</button>
			</div>
			{#each sorted as item, i (item.id)}
				<div
					class="row"
					class:selected={selected.has(item.id)}
					class:cursor={cursor === i}
					class:droptarget={dropFolder === item.id}
					role="option"
					aria-selected={selected.has(item.id)}
					data-index={i}
					draggable={!!onmove}
					tabindex="-1"
					onclick={(e) => onclick(i, e)}
					ondblclick={() => onopen?.(item)}
					oncontextmenu={(e) => oncontextmenu(i, e)}
					ondragstart={(e) => ondragstart(item, e)}
					ondragover={(e) => onfolderdragover(item, e)}
					ondragleave={() => dropFolder === item.id && (dropFolder = null)}
					ondrop={(e) => onfolderdrop(item, e)}
					onkeydown={() => {}}
				>
					<span class="col name"><FileIcon {item} /> <span class="label" title={item.name}>{item.name}</span></span>
					{#if column}<span class="col extra muted">{column.value(item)}</span>{/if}
					<span class="col date muted">{formatDate(item.modified_at)}</span>
					<span class="col size muted">{item.is_dir ? '—' : formatSize(item.size)}</span>
				</div>
			{/each}
		{:else}
			<div class="grid">
				{#each sorted as item, i (item.id)}
					<div
						class="card"
						class:selected={selected.has(item.id)}
						class:cursor={cursor === i}
						class:droptarget={dropFolder === item.id}
						role="option"
						aria-selected={selected.has(item.id)}
						data-index={i}
						draggable={!!onmove}
						tabindex="-1"
						onclick={(e) => onclick(i, e)}
						ondblclick={() => onopen?.(item)}
						oncontextmenu={(e) => oncontextmenu(i, e)}
						ondragstart={(e) => ondragstart(item, e)}
						ondragover={(e) => onfolderdragover(item, e)}
						ondragleave={() => dropFolder === item.id && (dropFolder = null)}
						ondrop={(e) => onfolderdrop(item, e)}
						onkeydown={() => {}}
					>
						<div class="title"><FileIcon {item} size={18} /> <span class="label" title={item.name}>{item.name}</span></div>
						{#if !item.is_dir}
							<div class="preview">
								{#if thumb?.(item)}
									<img src={thumb(item)} alt="" loading="lazy" draggable="false" onerror={(e) => thumbError(item, e.currentTarget)} />
								{/if}
								<FileIcon {item} size={48} />
							</div>
						{/if}
					</div>
				{/each}
			</div>
		{/if}
	</div>

	{#if menu && toolbarActions.length}
		<div class="menu" role="menu" style:left="{menu.x}px" style:top="{menu.y}px">
			{#each toolbarActions as a}
				<button role="menuitem" class:danger={a.danger} onclick={() => { menu = null; a.run(selectedItems); }}>
					<a.icon size={18} /> {a.label}
				</button>
			{/each}
		</div>
	{/if}
</div>

<style>
	.browser {
		position: relative;
		display: flex;
		flex-direction: column;
		min-height: 0;
		flex: 1;
		border-radius: var(--radius);
	}
	.browser.drop::after {
		content: 'Drop files to upload';
		position: absolute;
		inset: 0;
		display: grid;
		place-items: center;
		border: 2px dashed var(--accent);
		border-radius: var(--radius);
		background: color-mix(in srgb, var(--accent) 10%, transparent);
		color: var(--accent);
		font-size: 18px;
		pointer-events: none;
	}
	.toolbar {
		display: flex;
		align-items: center;
		gap: 4px;
		min-height: 48px;
		padding: 0 8px;
	}
	.toolbar .count {
		margin-right: 12px;
	}
	.spacer {
		flex: 1;
	}
	.toolbar .views {
		margin-left: auto;
		display: flex;
		border: 1px solid var(--border);
		border-radius: 999px;
		overflow: hidden;
	}
	.views button {
		border: none;
		background: transparent;
		padding: 6px 14px;
		cursor: pointer;
		color: var(--text-muted);
		display: grid;
		place-items: center;
	}
	.views button.on {
		background: var(--bg-selected);
		color: var(--text);
	}
	.danger {
		color: var(--danger);
	}
	.items {
		flex: 1;
		overflow: auto;
		outline: none;
		padding: 0 8px 80px;
	}
	.empty {
		text-align: center;
		margin-top: 80px;
	}
	.row {
		display: flex;
		align-items: center;
		gap: 16px;
		height: 48px;
		padding: 0 12px;
		border-bottom: 1px solid var(--border);
		cursor: default;
		user-select: none;
	}
	.row.head {
		position: sticky;
		top: 0;
		background: var(--bg);
		z-index: 1;
		font-weight: 500;
	}
	.row.head button {
		display: flex;
		align-items: center;
		gap: 4px;
		border: none;
		background: none;
		padding: 0;
		cursor: pointer;
		font-weight: 500;
	}
	.row:not(.head):hover,
	.card:hover {
		background: var(--bg-hover);
	}
	.row.selected,
	.card.selected {
		background: var(--bg-selected);
	}
	.row.droptarget,
	.card.droptarget {
		outline: 2px solid var(--accent);
		outline-offset: -2px;
	}
	.items:focus-visible .cursor {
		outline: 2px solid var(--accent);
		outline-offset: -2px;
	}
	.col.name {
		flex: 1;
		min-width: 0;
		display: flex;
		align-items: center;
		gap: 12px;
	}
	.label {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.col.extra {
		width: 200px;
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	.col.date {
		width: 120px;
	}
	.col.size {
		width: 90px;
		justify-content: flex-end;
		text-align: right;
	}
	@media (max-width: 700px) {
		.row .col.extra,
		.row .col.date {
			display: none;
		}
	}
	.grid {
		display: grid;
		grid-template-columns: repeat(auto-fill, minmax(180px, 1fr));
		gap: 12px;
		padding-top: 4px;
	}
	.card {
		background: var(--bg-alt);
		border-radius: var(--radius);
		padding: 0 8px 8px;
		user-select: none;
		cursor: default;
	}
	.card .title {
		display: flex;
		align-items: center;
		gap: 10px;
		height: 48px;
		padding: 0 4px;
		font-weight: 500;
	}
	.preview {
		position: relative;
		aspect-ratio: 4 / 3;
		border-radius: 8px;
		background: var(--bg);
		display: grid;
		place-items: center;
		overflow: hidden;
	}
	.preview img {
		position: absolute;
		inset: 0;
		width: 100%;
		height: 100%;
		object-fit: cover;
		object-position: top; /* documents: show the start of page 1 */
		z-index: 1;
	}
	.menu {
		position: fixed;
		z-index: 800;
		min-width: 200px;
		background: var(--bg);
		border-radius: 8px;
		box-shadow: var(--shadow);
		padding: 8px 0;
		display: grid;
	}
	.menu button {
		display: flex;
		align-items: center;
		gap: 12px;
		border: none;
		background: none;
		padding: 8px 16px;
		text-align: left;
		cursor: pointer;
	}
	.menu button:hover {
		background: var(--bg-hover);
	}
</style>
