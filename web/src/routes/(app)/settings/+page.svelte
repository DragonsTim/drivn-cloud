<script>
	import { api } from '#lib/api.js';
	import { session, theme, setTheme, toast } from '#lib/state.svelte.js';

	let current = $state('');
	let next = $state('');
	let repeat = $state('');
	let error = $state('');

	async function change(e) {
		e.preventDefault();
		error = '';
		if (next !== repeat) return (error = 'Passwords do not match');
		try {
			await api('/api/auth/password', { method: 'PUT', body: { current, new: next } });
			current = next = repeat = '';
			toast('Password changed');
		} catch (err) {
			error = err.message;
		}
	}
</script>

<svelte:head><title>Settings · Drivn</title></svelte:head>

<div class="page">
	<h1>Settings</h1>
	<p class="muted">Signed in as <strong>{session.user.username}</strong>{session.user.is_admin ? ' (administrator)' : ''}</p>

	<h2>Appearance</h2>
	<label class="field">Theme
		<select class="input" value={theme.value} onchange={(e) => setTheme(e.target.value)}>
			<option value="system">System</option>
			<option value="light">Light</option>
			<option value="dark">Dark</option>
		</select>
	</label>

	<h2>Change password</h2>
	<form onsubmit={change}>
		<label class="field">Current password <input class="input" type="password" bind:value={current} autocomplete="current-password" required /></label>
		<label class="field">New password <input class="input" type="password" bind:value={next} autocomplete="new-password" minlength="8" required /></label>
		<label class="field">Repeat new password <input class="input" type="password" bind:value={repeat} autocomplete="new-password" required /></label>
		{#if error}<p class="error" role="alert">{error}</p>{/if}
		<button class="btn primary">Change password</button>
	</form>
</div>

<style>
	.page {
		padding: 8px 16px;
		overflow: auto;
		max-width: 480px;
	}
	h1 {
		font-size: 22px;
		font-weight: 400;
	}
	h2 {
		font-size: 18px;
		font-weight: 400;
		margin-top: 32px;
	}
	form {
		display: grid;
		gap: 16px;
	}
	form button {
		justify-self: start;
	}
</style>
