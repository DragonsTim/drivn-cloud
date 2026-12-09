<script>
	import {
		Plus, HardDrive, Users, Trash2, Shield, Search, Menu, FolderPlus, FileUp, FolderUp, FileText, FileSpreadsheet, Presentation, Settings, LogOut, Sun, Moon, Monitor
	} from '@lucide/svelte';
	import { page } from '$app/state';
	import { goto } from '$app/navigation';
	import { api } from '#lib/api.js';
	import { session, theme, setTheme, bump, toastError } from '#lib/state.svelte.js';
	import { prompt } from '#lib/dialog.svelte.js';
	import { enqueue, filesFromInput } from '#lib/upload.svelte.js';
	import UploadPanel from '#lib/components/UploadPanel.svelte';

	let { children } = $props();
	let ready = $state(false);
	let newMenu = $state(false);
	let userMenu = $state(false);
	let navOpen = $state(false);
	let query = $state(page.url.searchParams.get('q') || '');
	let fileInput = $state();
	let folderInput = $state();

	$effect(() => {
		(async () => {
			try {
				session.user = await api('/api/auth/me');
			} catch {
				const s = await api('/api/setup').catch(() => ({ needed: false }));
				return goto(s.needed ? '/setup' : '/login');
			}
			ready = true;
			session.office = await api('/api/office').catch(() => session.office);
		})();
	});

	// Uploads and new folders go into the folder being viewed, else the drive root.
	const currentFolder = $derived(page.route.id === '/(app)/folder/[id]' ? Number(page.params.id) : null);

	const nav = [
		{ href: '/', label: 'My Drive', icon: HardDrive, match: (id) => id === '/(app)' || id === '/(app)/folder/[id]' },
		{ href: '/shared', label: 'Shared with me', icon: Users, match: (id) => id === '/(app)/shared' },
		{ href: '/trash', label: 'Trash', icon: Trash2, match: (id) => id === '/(app)/trash' }
	];

	async function newFolder() {
		newMenu = false;
		const name = await prompt('New folder', { value: 'Untitled folder', confirm: 'Create' });
		if (!name) return;
		try {
			await api('/api/folders', { method: 'POST', body: { parent_id: currentFolder, name } });
			bump();
		} catch (e) {
			toastError(e);
		}
	}

	async function newDocument(kind) {
		newMenu = false;
		try {
			const file = await api('/api/documents', { method: 'POST', body: { parent_id: currentFolder, kind } });
			bump();
			goto(`/edit/${file.id}`);
		} catch (e) {
			toastError(e);
		}
	}

	function pick(input) {
		newMenu = false;
		input.click();
	}

	function onfiles(e) {
		enqueue(filesFromInput(e.target.files, currentFolder));
		e.target.value = '';
	}

	function search(e) {
		e.preventDefault();
		if (query.trim()) goto(`/search?q=${encodeURIComponent(query.trim())}`);
	}

	async function logout() {
		await api('/api/auth/logout', { method: 'POST' }).catch(() => {});
		session.user = null;
		goto('/login');
	}

	const themes = { system: Monitor, light: Sun, dark: Moon };
	const nextTheme = { system: 'light', light: 'dark', dark: 'system' };
	const ThemeIcon = $derived(themes[theme.value]);
</script>

<svelte:window onclick={() => { newMenu = false; userMenu = false; }} />

{#if ready}
	<div class="shell">
		<aside class:open={navOpen}>
			<a class="brand" href="/"><span class="logo" aria-hidden="true"></span> Drivn</a>
			<div class="new-wrap">
				<button class="new" onclick={(e) => { e.stopPropagation(); newMenu = !newMenu; }} aria-haspopup="menu" aria-expanded={newMenu}>
					<Plus size={22} /> New
				</button>
				{#if newMenu}
					<div class="menu" role="menu">
						<button role="menuitem" onclick={newFolder}><FolderPlus size={18} /> New folder</button>
						{#if session.office?.enabled}
							<hr />
							<button role="menuitem" onclick={() => newDocument('document')}><FileText size={18} color="#1a73e8" /> Document</button>
							<button role="menuitem" onclick={() => newDocument('spreadsheet')}><FileSpreadsheet size={18} color="#188038" /> Spreadsheet</button>
							<button role="menuitem" onclick={() => newDocument('presentation')}><Presentation size={18} color="#f9ab00" /> Presentation</button>
						{/if}
						<hr />
						<button role="menuitem" onclick={() => pick(fileInput)}><FileUp size={18} /> File upload</button>
						<button role="menuitem" onclick={() => pick(folderInput)}><FolderUp size={18} /> Folder upload</button>
					</div>
				{/if}
			</div>
			<nav>
				{#each nav as n}
					<a href={n.href} class:active={n.match(page.route.id)} onclick={() => (navOpen = false)}><n.icon size={18} /> {n.label}</a>
				{/each}
				{#if session.user?.is_admin}
					<a href="/admin" class:active={page.route.id === '/(app)/admin'} onclick={() => (navOpen = false)}><Shield size={18} /> Admin</a>
				{/if}
			</nav>
		</aside>
		{#if navOpen}<button class="scrim" onclick={() => (navOpen = false)} aria-label="Close menu"></button>{/if}

		<div class="main">
			<header>
				<button class="icon-btn burger" onclick={() => (navOpen = true)} aria-label="Open menu"><Menu size={20} /></button>
				<form class="search" onsubmit={search} role="search">
					<Search size={20} />
					<input type="search" placeholder="Search in Drive" bind:value={query} aria-label="Search in Drive" />
				</form>
				<button class="icon-btn" onclick={() => setTheme(nextTheme[theme.value])} aria-label="Theme: {theme.value}" title="Theme: {theme.value}">
					<ThemeIcon size={20} />
				</button>
				<div class="user-wrap">
					<button class="avatar" onclick={(e) => { e.stopPropagation(); userMenu = !userMenu; }} aria-label="Account menu" aria-haspopup="menu" aria-expanded={userMenu}>
						{session.user.username[0].toUpperCase()}
					</button>
					{#if userMenu}
						<div class="menu right" role="menu">
							<p class="who">{session.user.username}</p>
							<a role="menuitem" href="/settings"><Settings size={18} /> Settings</a>
							<button role="menuitem" onclick={logout}><LogOut size={18} /> Sign out</button>
						</div>
					{/if}
				</div>
			</header>
			<main class="content">
				{@render children()}
			</main>
		</div>
	</div>
	<input type="file" multiple hidden bind:this={fileInput} onchange={onfiles} />
	<input type="file" webkitdirectory hidden bind:this={folderInput} onchange={onfiles} />
	<UploadPanel />
{/if}

<style>
	.shell {
		display: flex;
		height: 100vh;
	}
	aside {
		width: var(--sidebar);
		flex: none;
		padding: 8px 16px;
		display: flex;
		flex-direction: column;
		gap: 8px;
	}
	.brand {
		display: flex;
		align-items: center;
		gap: 10px;
		padding: 8px;
		font-size: 22px;
		color: var(--text);
		text-decoration: none;
	}
	.logo {
		width: 32px;
		height: 32px;
		border-radius: 8px;
		background: #1a73e8 url("data:image/svg+xml,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 32 32'><path d='M9 22l7-12 7 12z' fill='white'/></svg>") center/contain;
	}
	.new-wrap,
	.user-wrap {
		position: relative;
	}
	.new {
		display: inline-flex;
		align-items: center;
		gap: 12px;
		padding: 16px 24px 16px 16px;
		border-radius: 16px;
		border: none;
		background: var(--bg);
		box-shadow: var(--shadow);
		cursor: pointer;
		font-weight: 500;
		margin: 8px 0;
	}
	.new:hover {
		background: var(--bg-hover);
	}
	nav {
		display: grid;
		gap: 2px;
	}
	nav a {
		display: flex;
		align-items: center;
		gap: 16px;
		padding: 8px 16px;
		border-radius: 999px;
		color: var(--text);
		text-decoration: none;
	}
	nav a:hover {
		background: var(--bg-hover);
	}
	nav a.active {
		background: var(--bg-selected);
		font-weight: 500;
	}
	.main {
		flex: 1;
		min-width: 0;
		display: flex;
		flex-direction: column;
		padding-right: 16px;
	}
	header {
		display: flex;
		align-items: center;
		gap: 8px;
		height: 64px;
	}
	.search {
		flex: 1;
		max-width: 720px;
		display: flex;
		align-items: center;
		gap: 12px;
		padding: 0 16px;
		height: 48px;
		border-radius: 999px;
		background: var(--bg-hover);
		color: var(--text-muted);
		margin-right: auto;
	}
	.search:focus-within {
		background: var(--bg);
		box-shadow: var(--shadow);
	}
	.search input {
		flex: 1;
		border: none;
		background: none;
		outline: none;
		font-size: 16px;
		color: var(--text);
	}
	.avatar {
		width: 36px;
		height: 36px;
		border-radius: 50%;
		border: none;
		background: var(--accent);
		color: var(--accent-text);
		font-weight: 500;
		cursor: pointer;
	}
	.content {
		flex: 1;
		min-height: 0;
		background: var(--bg);
		border-radius: 16px 16px 0 0;
		display: flex;
		flex-direction: column;
		padding: 8px 8px 0;
	}
	.menu {
		position: absolute;
		top: 100%;
		left: 0;
		z-index: 50;
		min-width: 220px;
		background: var(--bg);
		border-radius: 8px;
		box-shadow: var(--shadow);
		padding: 8px 0;
		display: grid;
	}
	.menu.right {
		left: auto;
		right: 0;
	}
	.menu button,
	.menu a {
		display: flex;
		align-items: center;
		gap: 12px;
		padding: 8px 16px;
		border: none;
		background: none;
		text-align: left;
		cursor: pointer;
		color: var(--text);
		text-decoration: none;
	}
	.menu button:hover,
	.menu a:hover {
		background: var(--bg-hover);
	}
	.menu hr {
		border: none;
		border-top: 1px solid var(--border);
		margin: 8px 0;
	}
	.who {
		margin: 4px 16px 8px;
		font-weight: 500;
	}
	.burger,
	.scrim {
		display: none;
	}
	@media (max-width: 860px) {
		aside {
			position: fixed;
			inset: 0 auto 0 0;
			z-index: 600;
			background: var(--bg-alt);
			transform: translateX(-100%);
			transition: transform 0.2s;
		}
		aside.open {
			transform: none;
			box-shadow: var(--shadow);
		}
		.scrim {
			display: block;
			position: fixed;
			inset: 0;
			z-index: 599;
			border: none;
			background: rgba(0, 0, 0, 0.3);
		}
		.burger {
			display: inline-grid;
		}
		.main {
			padding: 0 8px;
		}
	}
</style>
