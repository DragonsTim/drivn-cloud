<script>
	// Opens a file in Collabora/ONLYOFFICE: the access token must be POSTed to the editor URL.
	import { api } from '#lib/api.js';

	let { fileId, action = 'edit' } = $props();
	let session = $state(null);
	let error = $state(null);
	let form = $state();
	const target = `office-${Math.random().toString(36).slice(2)}`;

	$effect(() => {
		api(`/api/files/${fileId}/office?action=${action}`, { method: 'POST' })
			.then((s) => (session = s))
			.catch((e) => (error = e.message));
	});

	$effect(() => {
		if (session && form) form.submit();
	});
</script>

{#if error}
	<p class="error">Office editor unavailable: {error}</p>
{:else if session}
	<form bind:this={form} action={session.url} method="post" {target}>
		<input type="hidden" name="access_token" value={session.access_token} />
		<input type="hidden" name="access_token_ttl" value={session.access_token_ttl} />
	</form>
	<iframe name={target} title="Office editor" allow="clipboard-read; clipboard-write; fullscreen"></iframe>
{:else}
	<p class="muted">Opening…</p>
{/if}

<style>
	/* only carries the token POST; must not take space in flex layouts */
	form {
		display: none;
	}
	iframe {
		width: 100%;
		height: 100%;
		border: none;
		background: white;
	}
	p {
		padding: 24px;
	}
</style>
