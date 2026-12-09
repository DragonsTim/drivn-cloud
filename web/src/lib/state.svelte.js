/** App-wide reactive state: current user, office capabilities, toasts, theme. */
export const session = $state({ user: null, office: { enabled: false, extensions: {} } });

export const toasts = $state({ items: [] });
let toastId = 0;
export function toast(message, kind = 'info') {
	const id = ++toastId;
	toasts.items.push({ id, message, kind });
	setTimeout(() => {
		toasts.items = toasts.items.filter((t) => t.id !== id);
	}, 4000);
}
export const toastError = (e) => toast(e?.message || String(e), 'error');

export const theme = $state({
	value: (typeof localStorage !== 'undefined' && localStorage.getItem('drivn-theme')) || 'system'
});
export function setTheme(value) {
	theme.value = value;
	localStorage.setItem('drivn-theme', value);
	if (value === 'system') delete document.documentElement.dataset.theme;
	else document.documentElement.dataset.theme = value;
}

/** Bumped whenever files change (uploads finished etc.) so open views reload. */
export const changes = $state({ version: 0 });
export const bump = () => changes.version++;
