<script>
	import { X, Check, AlertCircle, ChevronDown, ChevronUp, RotateCw } from '@lucide/svelte';
	import { uploads, cancel, clearFinished, retry } from '#lib/upload.svelte.js';
	import FileIcon from './FileIcon.svelte';
	import { formatSize } from '#lib/format.js';

	let collapsed = $state(false);
	const active = $derived(uploads.items.filter((i) => i.status === 'queued' || i.status === 'uploading'));
	const title = $derived(
		active.length ? `Uploading ${active.length} item${active.length > 1 ? 's' : ''}` : `${uploads.items.filter((i) => i.status === 'done').length} uploads complete`
	);
</script>

{#if uploads.items.length}
	<section class="panel" aria-label="Uploads">
		<header>
			<span>{title}</span>
			<button class="icon-btn" onclick={() => (collapsed = !collapsed)} aria-label={collapsed ? 'Expand' : 'Collapse'}>
				{#if collapsed}<ChevronUp size={18} />{:else}<ChevronDown size={18} />{/if}
			</button>
			{#if !active.length}
				<button class="icon-btn" onclick={clearFinished} aria-label="Close"><X size={18} /></button>
			{/if}
		</header>
		{#if !collapsed}
			<ul>
				{#each uploads.items as item (item.key)}
					<li>
						<FileIcon item={{ name: item.name, mime: '', is_dir: false }} />
						<div class="info">
							<span class="name" title={item.name}>{item.name}</span>
							{#if item.status === 'uploading'}
								<progress max={item.size || 1} value={item.received}></progress>
							{:else if item.status === 'error'}
								<span class="error">{item.error}</span>
							{:else}
								<span class="muted">{item.status === 'queued' ? 'Waiting' : item.status === 'cancelled' ? 'Cancelled' : formatSize(item.size)}</span>
							{/if}
						</div>
						{#if item.status === 'done'}
							<Check size={18} color="#188038" />
						{:else if item.status === 'error'}
							<button class="icon-btn" onclick={() => retry(item)} aria-label="Retry"><RotateCw size={18} /></button>
							<AlertCircle size={18} class="error" />
						{:else if item.status !== 'cancelled'}
							<button class="icon-btn" onclick={() => cancel(item)} aria-label="Cancel upload"><X size={18} /></button>
						{/if}
					</li>
				{/each}
			</ul>
		{/if}
	</section>
{/if}

<style>
	.panel {
		position: fixed;
		right: 24px;
		bottom: 0;
		width: min(360px, calc(100vw - 32px));
		background: var(--bg);
		border-radius: 16px 16px 0 0;
		box-shadow: var(--shadow);
		z-index: 900;
		overflow: hidden;
	}
	header {
		display: flex;
		align-items: center;
		gap: 4px;
		padding: 8px 8px 8px 20px;
		background: var(--bg-alt);
		font-weight: 500;
	}
	header span {
		flex: 1;
	}
	ul {
		list-style: none;
		margin: 0;
		padding: 0;
		max-height: 320px;
		overflow: auto;
	}
	li {
		display: flex;
		align-items: center;
		gap: 12px;
		padding: 8px 12px 8px 20px;
	}
	.info {
		flex: 1;
		min-width: 0;
		display: grid;
		gap: 2px;
	}
	.name {
		overflow: hidden;
		text-overflow: ellipsis;
		white-space: nowrap;
	}
	progress {
		width: 100%;
		height: 4px;
		accent-color: var(--accent);
	}
</style>
