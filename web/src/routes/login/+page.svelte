<script>
	import { goto } from '$app/navigation';
	import { api } from '#lib/api.js';
	import { session } from '#lib/state.svelte.js';

	let username = $state('');
	let password = $state('');
	let error = $state('');
	let busy = $state(false);

	$effect(() => {
		api('/api/setup')
			.then((s) => s.needed && goto('/setup'))
			.catch(() => {});
	});

	async function submit(e) {
		e.preventDefault();
		busy = true;
		error = '';
		try {
			session.user = await api('/api/auth/login', { method: 'POST', body: { username, password } });
			goto('/');
		} catch (err) {
			error = err.message;
		} finally {
			busy = false;
		}
	}
</script>

<svelte:head><title>Sign in · Drivn</title></svelte:head>

<main class="auth">
	<form class="card" onsubmit={submit}>
		<div class="logo" aria-hidden="true"></div>
		<h1>Sign in to Drivn</h1>
		<label class="field">Username <input class="input" bind:value={username} autocomplete="username" required /></label>
		<label class="field">Password <input class="input" type="password" bind:value={password} autocomplete="current-password" required /></label>
		{#if error}<p class="error" role="alert">{error}</p>{/if}
		<button class="btn primary" disabled={busy}>Sign in</button>
	</form>
</main>

<style>
	.auth {
		min-height: 100vh;
		display: grid;
		place-items: center;
		padding: 16px;
	}
	form {
		width: min(400px, 100%);
		display: grid;
		gap: 16px;
		padding: 40px;
		border-radius: 28px;
	}
	h1 {
		margin: 0 0 8px;
		font-size: 24px;
		font-weight: 400;
	}
	.logo {
		width: 40px;
		height: 40px;
		border-radius: 10px;
		background: #1a73e8 url("data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 32 32'><path d='M9 22l7-12 7 12z' fill='white'/></svg>") center/contain;
	}
	button {
		justify-self: end;
	}
</style>
