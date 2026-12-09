<script>
	import { X, Link, Trash2, Copy, UserPlus } from '@lucide/svelte';
	import { api } from '#lib/api.js';
	import { toast, toastError } from '#lib/state.svelte.js';

	let { item, onclose } = $props();
	let el = $state();
	let shares = $state([]);
	let links = $state([]);
	let username = $state('');
	let role = $state('view');
	let password = $state('');
	let expires = $state('');

	$effect(() => {
		el.showModal();
		load();
	});

	async function load() {
		try {
			[shares, links] = await Promise.all([api(`/api/files/${item.id}/shares`), api(`/api/files/${item.id}/links`)]);
		} catch (e) {
			toastError(e);
		}
	}

	async function addShare(e) {
		e.preventDefault();
		try {
			await setRole(username, role === 'edit');
			username = '';
			load();
		} catch (e) {
			toastError(e);
		}
	}

	const setRole = (name, can_edit) => api(`/api/files/${item.id}/shares`, { method: 'POST', body: { username: name, can_edit } });

	async function changeRole(s, can_edit) {
		await setRole(s.username, can_edit).catch(toastError);
		load();
	}

	async function removeShare(s) {
		await api(`/api/files/${item.id}/shares/${s.user_id}`, { method: 'DELETE' }).catch(toastError);
		load();
	}

	async function createLink(e) {
		e.preventDefault();
		try {
			const expires_at = expires ? Math.floor(new Date(expires + 'T23:59:59').getTime() / 1000) : null;
			const link = await api(`/api/files/${item.id}/links`, { method: 'POST', body: { password: password || null, expires_at } });
			password = '';
			expires = '';
			await load();
			copy(link);
		} catch (e) {
			toastError(e);
		}
	}

	const linkUrl = (l) => `${location.origin}/s/${l.token}`;

	async function copy(l) {
		try {
			await navigator.clipboard.writeText(linkUrl(l));
			toast('Link copied');
		} catch {
			toast(linkUrl(l));
		}
	}

	async function deleteLink(l) {
		await api(`/api/links/${l.id}`, { method: 'DELETE' }).catch(toastError);
		load();
	}

	const today = new Date().toISOString().slice(0, 10);
</script>

<dialog bind:this={el} onclose={onclose}>
	<header>
		<h2>Share “{item.name}”</h2>
		<button class="icon-btn" onclick={() => el.close()} aria-label="Close"><X size={20} /></button>
	</header>

	<section>
		<h3>People</h3>
		<form class="inline" onsubmit={addShare}>
			<input class="input" placeholder="Username" bind:value={username} required aria-label="Username to share with" />
			<select class="input role" bind:value={role} aria-label="Role for new person">
				<option value="view">Viewer</option>
				<option value="edit">Editor</option>
			</select>
			<button class="btn"><UserPlus size={16} /> Add</button>
		</form>
		<p class="muted hint">
			Viewers can open and download. {item.is_dir ? 'Editors can also add, rename and delete items inside and edit documents.' : 'Editors can also edit the document.'}
		</p>
		<ul>
			{#each shares as s (s.user_id)}
				<li>
					<span>{s.username}</span>
					<select class="input role" value={s.can_edit ? 'edit' : 'view'} onchange={(e) => changeRole(s, e.currentTarget.value === 'edit')} aria-label="Role for {s.username}">
						<option value="view">Viewer</option>
						<option value="edit">Editor</option>
					</select>
					<button class="icon-btn" onclick={() => removeShare(s)} aria-label="Remove {s.username}"><X size={18} /></button>
				</li>
			{/each}
		</ul>
	</section>

	<section>
		<h3>Links</h3>
		<form class="link-form" onsubmit={createLink}>
			<input class="input" type="password" placeholder="Password (optional)" bind:value={password} autocomplete="new-password" aria-label="Link password" />
			<input class="input" type="date" min={today} bind:value={expires} aria-label="Expiry date" />
			<button class="btn primary"><Link size={16} /> Create link</button>
		</form>
		<ul>
			{#each links as l (l.id)}
				<li>
					<span class="link">
						<code>/s/{l.token.slice(0, 10)}…</code>
						<span class="muted">
							{l.has_password ? 'Password' : 'Anyone with the link'}{l.expires_at ? ` · until ${new Date(l.expires_at * 1000).toLocaleDateString()}` : ''}
						</span>
					</span>
					<button class="icon-btn" onclick={() => copy(l)} aria-label="Copy link"><Copy size={18} /></button>
					<button class="icon-btn" onclick={() => deleteLink(l)} aria-label="Delete link"><Trash2 size={18} /></button>
				</li>
			{/each}
		</ul>
	</section>
</dialog>

<style>
	.role {
		width: auto;
		flex: none;
	}
	dialog {
		border: none;
		border-radius: 24px;
		padding: 24px;
		width: min(520px, calc(100vw - 32px));
		background: var(--bg);
		color: var(--text);
		box-shadow: var(--shadow);
	}
	dialog::backdrop {
		background: rgba(0, 0, 0, 0.4);
	}
	header {
		display: flex;
		align-items: center;
		justify-content: space-between;
	}
	h2 {
		margin: 0;
		font-size: 20px;
		font-weight: 500;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	h3 {
		font-size: 14px;
		font-weight: 500;
		margin: 20px 0 8px;
	}
	.inline,
	.link-form {
		display: flex;
		gap: 8px;
	}
	.link-form {
		flex-wrap: wrap;
	}
	.link-form .input {
		flex: 1 1 160px;
	}
	.hint {
		font-size: 12px;
		margin: 6px 0;
	}
	ul {
		list-style: none;
		padding: 0;
		margin: 8px 0 0;
	}
	li {
		display: flex;
		align-items: center;
		gap: 4px;
		padding: 4px 0;
	}
	li > span {
		flex: 1;
	}
	.link {
		display: grid;
	}
	.link .muted {
		font-size: 12px;
	}
</style>
