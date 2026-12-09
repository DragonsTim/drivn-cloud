<script>
	import { Trash2, KeyRound, UserPlus } from '@lucide/svelte';
	import { goto } from '$app/navigation';
	import { api } from '#lib/api.js';
	import { session, toast, toastError } from '#lib/state.svelte.js';
	import { prompt, confirm } from '#lib/dialog.svelte.js';

	let users = $state([]);
	let username = $state('');
	let password = $state('');
	let isAdmin = $state(false);

	$effect(() => {
		if (!session.user?.is_admin) goto('/');
		else load();
	});

	async function load() {
		users = await api('/api/users').catch((e) => (toastError(e), []));
	}

	async function create(e) {
		e.preventDefault();
		try {
			await api('/api/users', { method: 'POST', body: { username, password, is_admin: isAdmin } });
			toast(`Created ${username}`);
			username = password = '';
			isAdmin = false;
			load();
		} catch (err) {
			toastError(err);
		}
	}

	async function reset(u) {
		const pw = await prompt(`New password for ${u.username}`, { type: 'password', confirm: 'Set password', label: 'At least 8 characters' });
		if (!pw) return;
		await api(`/api/users/${u.id}/password`, { method: 'PUT', body: { password: pw } })
			.then(() => toast('Password changed; the user was signed out'))
			.catch(toastError);
	}

	async function remove(u) {
		const ok = await confirm(`Delete ${u.username}?`, {
			message: 'Their account and all their files will be deleted permanently.',
			confirm: 'Delete user',
			danger: true
		});
		if (!ok) return;
		await api(`/api/users/${u.id}`, { method: 'DELETE' }).catch(toastError);
		load();
	}
</script>

<svelte:head><title>Admin · Drivn</title></svelte:head>

<div class="page">
	<h1>Users</h1>
	<table>
		<thead><tr><th>Username</th><th>Role</th><th><span class="sr-only">Actions</span></th></tr></thead>
		<tbody>
			{#each users as u (u.id)}
				<tr>
					<td>{u.username}</td>
					<td class="muted">{u.is_admin ? 'Admin' : 'User'}</td>
					<td class="actions">
						<button class="icon-btn" onclick={() => reset(u)} aria-label="Reset password for {u.username}" title="Reset password"><KeyRound size={18} /></button>
						{#if u.id !== session.user.id}
							<button class="icon-btn" onclick={() => remove(u)} aria-label="Delete {u.username}" title="Delete user"><Trash2 size={18} /></button>
						{/if}
					</td>
				</tr>
			{/each}
		</tbody>
	</table>

	<h2>Add user</h2>
	<form onsubmit={create}>
		<label class="field">Username <input class="input" bind:value={username} required autocomplete="off" /></label>
		<label class="field">Password <input class="input" type="password" bind:value={password} minlength="8" required autocomplete="new-password" /></label>
		<label class="check"><input type="checkbox" bind:checked={isAdmin} /> Administrator</label>
		<button class="btn primary"><UserPlus size={16} /> Add user</button>
	</form>
</div>

<style>
	.page {
		padding: 8px 16px;
		overflow: auto;
		max-width: 720px;
	}
	h1,
	h2 {
		font-weight: 400;
	}
	h1 {
		font-size: 22px;
	}
	h2 {
		font-size: 18px;
		margin-top: 32px;
	}
	table {
		width: 100%;
		border-collapse: collapse;
	}
	th {
		text-align: left;
		font-weight: 500;
		padding: 8px;
		border-bottom: 1px solid var(--border);
	}
	td {
		padding: 4px 8px;
		border-bottom: 1px solid var(--border);
	}
	.actions {
		text-align: right;
	}
	form {
		display: grid;
		gap: 16px;
		max-width: 400px;
	}
	.check {
		display: flex;
		gap: 8px;
		align-items: center;
	}
	form button {
		justify-self: start;
	}
</style>
