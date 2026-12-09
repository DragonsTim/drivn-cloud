<script>
	import { toasts } from '#lib/state.svelte.js';
</script>

<div class="toasts" role="status" aria-live="polite">
	{#each toasts.items as t (t.id)}
		<div class="toast" class:error={t.kind === 'error'}>{t.message}</div>
	{/each}
</div>

<style>
	.toasts {
		position: fixed;
		left: 24px;
		bottom: 24px;
		display: grid;
		gap: 8px;
		z-index: 1000;
	}
	.toast {
		background: #303030;
		color: #f2f2f2;
		padding: 12px 16px;
		border-radius: 8px;
		box-shadow: var(--shadow);
		max-width: 420px;
	}
	.toast.error {
		background: #8c1d18;
	}
</style>
