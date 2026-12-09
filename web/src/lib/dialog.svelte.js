/** Promise-based modal dialogs rendered by DialogHost. */
export const dialog = $state({ current: null });

function open(opts) {
	return new Promise((resolve) => {
		dialog.current = { ...opts, resolve };
	});
}

/** Resolves to the entered string, or null if cancelled. */
export const prompt = (title, { value = '', label = '', confirm = 'OK', type = 'text' } = {}) =>
	open({ kind: 'prompt', title, value, label, confirm, type });

/** Resolves to true/false. */
export const confirm = (title, { message = '', confirm = 'OK', danger = false } = {}) =>
	open({ kind: 'confirm', title, message, confirm, danger });

export function close(result) {
	const d = dialog.current;
	dialog.current = null;
	d?.resolve(result);
}
