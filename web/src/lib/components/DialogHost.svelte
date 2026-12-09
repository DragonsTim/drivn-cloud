<script>
	import { dialog, close } from '#lib/dialog.svelte.js';

	let el = $state();
	let value = $state('');

	$effect(() => {
		const d = dialog.current;
		if (d && el && !el.open) {
			value = d.value ?? '';
			el.showModal();
		} else if (!d && el?.open) {
			el.close();
		}
	});

	function submit(e) {
		e.preventDefault();
		close(dialog.current.kind === 'prompt' ? value : true);
	}
</script>

<dialog bind:this={el} onclose={() => dialog.current && close(dialog.current.kind === 'prompt' ? null : false)}>
	{#if dialog.current}
		{@const d = dialog.current}
		<form onsubmit={submit}>
			<h2>{d.title}</h2>
			{#if d.message}<p class="muted">{d.message}</p>{/if}
			{#if d.kind === 'prompt'}
				<label class="field">
					{d.label}
					<!-- svelte-ignore a11y_autofocus -->
					<input class="input" type={d.type} bind:value autofocus onfocus={(e) => {
						// Select the name without its extension, like Drive does.
						const dot = e.target.value.lastIndexOf('.');
						if (d.type === 'text') e.target.setSelectionRange(0, dot > 0 ? dot : e.target.value.length);
					}} />
				</label>
			{/if}
			<div class="actions">
				<button type="button" class="btn" onclick={() => close(d.kind === 'prompt' ? null : false)}>Cancel</button>
				<button class="btn primary" class:danger-bg={d.danger}>{d.confirm}</button>
			</div>
		</form>
	{/if}
</dialog>

<style>
	dialog {
		border: none;
		border-radius: 24px;
		padding: 24px;
		width: min(420px, calc(100vw - 32px));
		background: var(--bg);
		color: var(--text);
		box-shadow: var(--shadow);
	}
	dialog::backdrop {
		background: rgba(0, 0, 0, 0.4);
	}
	h2 {
		margin: 0 0 16px;
		font-size: 20px;
		font-weight: 500;
	}
	.actions {
		display: flex;
		justify-content: flex-end;
		gap: 8px;
		margin-top: 24px;
	}
	.danger-bg {
		background: var(--danger);
	}
</style>
