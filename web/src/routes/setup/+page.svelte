<script>
	import { goto } from '$app/navigation';
	import { api } from '#lib/api.js';
	import { session } from '#lib/state.svelte.js';

	let username = $state('admin');
	let password = $state('');
	let repeat = $state('');
	let error = $state('');

	$effect(() => {
		api('/api/setup')
			.then((s) => !s.needed && goto('/login'))
			.catch(() => {});
	});

	async function submit(e) {
		e.preventDefault();
		if (password !== repeat) return (error = 'Passwords do not match');
		try {
			session.user = await api('/api/setup', { method: 'POST', body: { username, password } });
			goto('/');
		} catch (err) {
			error = err.message;
		}
	}
</script>

<svelte:head><title>Set up · Drivn</title></svelte:head>

<main class="auth">
	<form class="card" onsubmit={submit}>
		<h1>Welcome to Drivn</h1>
		<p class="muted">Create the administrator account to get started.</p>
		<label class="field">Username <input class="input" bind:value={username} autocomplete="username" required /></label>
		<label class="field">Password <input class="input" type="password" bind:value={password} autocomplete="new-password" minlength="8" required /></label>
		<label class="field">Repeat password <input class="input" type="password" bind:value={repeat} autocomplete="new-password" required /></label>
		{#if error}<p class="error" role="alert">{error}</p>{/if}
		<button class="btn primary">Create account</button>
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
		margin: 0;
		font-size: 24px;
		font-weight: 400;
	}
	p {
		margin: 0;
	}
	button {
		justify-self: end;
	}
</style>
