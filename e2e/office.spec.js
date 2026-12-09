// End-to-end check against a real office server (Collabora or ONLYOFFICE, see CI): create a
// document, spreadsheet and presentation, edit each in the browser editor, save, and read the
// typed text back from Drivn. One more document is edited inside a server folder (DRIVN_MOUNTS)
// and checked on the host disk.
import { test, expect } from '@playwright/test';
import { readFile } from 'node:fs/promises';
import JSZip from 'jszip';

const USER = process.env.DRIVN_ADMIN_USER ?? 'admin';
const PASSWORD = process.env.DRIVN_ADMIN_PASSWORD ?? 'change-me-please';
const MOUNT_DIR = process.env.E2E_MOUNT_DIR; // host side of the "Media" server folder

async function login(page) {
	await page.goto('/login');
	await page.getByLabel('Username').fill(USER);
	await page.getByLabel('Password').fill(PASSWORD);
	await page.getByRole('button', { name: /sign in/i }).click();
	await expect(page).toHaveURL(/\/$/);
	const caps = await (await page.request.get('/api/office')).json();
	expect(caps.enabled, 'office server reachable and discovery parsed').toBe(true);
}

/** True if the text content of any XML part of the OOXML file contains `text`. */
async function containsText(bytes, text) {
	const zip = await JSZip.loadAsync(bytes);
	for (const name of Object.keys(zip.files)) {
		if (!name.endsWith('.xml')) continue;
		// Text only: office apps split runs freely (spell-check marks, revision ids).
		const xml = (await zip.file(name).async('string')).replace(/<[^>]+>/g, '');
		if (xml.includes(text)) return true;
	}
	return false;
}

const saved = async (page, id, marker) => containsText(await (await page.request.get(`/api/files/${id}/content`)).body(), marker);

/** Opens the editor, types `marker` into the middle of the document and saves. */
async function editAndSave(page, file, marker) {
	await page.goto(`/edit/${file.id}`);
	const frame = page.locator('iframe[title="Office editor"]');
	await expect(frame).toBeVisible();
	const box = await frame.boundingBox();
	// The editor shows the document only after CheckFileInfo and GetFile passed (token + proof);
	// retry until typing sticks.
	for (let attempt = 0; attempt < 24; attempt++) {
		// A fresh editor session if nothing got saved (the office server may still be restarting).
		if (attempt > 0 && attempt % 6 === 0) await page.reload();
		await page.waitForTimeout(5000);
		// Close welcome/what's-new dialogs that would swallow the typing.
		await page.keyboard.press('Escape');
		await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
		await page.keyboard.press('Escape');
		await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
		await page.keyboard.type(` ${marker}`, { delay: 20 });
		await page.keyboard.press('Enter');
		await page.keyboard.press('Control+s');
		await page.waitForTimeout(3000);
		if (await saved(page, file.id, marker)) return;
	}
	// Leaving the editor makes both servers write back unsaved changes.
	await page.goto('/');
	await expect
		.poll(() => saved(page, file.id, marker), { message: 'typed text saved back via WOPI PutFile', timeout: 120_000, intervals: [3000] })
		.toBe(true);
}

for (const kind of ['document', 'spreadsheet', 'presentation']) {
	test(`create and edit a ${kind}`, async ({ page }) => {
		await login(page);
		const file = await (await page.request.post('/api/documents', { data: { kind, parent_id: null } })).json();
		const marker = `Drivn${kind}${Date.now()}`;
		await editAndSave(page, file, marker);
		await page.screenshot({ path: `test-results/${kind}.png` });
	});
}

test('edit a document inside a server folder', async ({ page }) => {
	test.skip(!MOUNT_DIR, 'E2E_MOUNT_DIR not set');
	await login(page);
	const root = await (await page.request.get('/api/files')).json();
	const media = root.find((e) => e.name === 'Media' && e.mount);
	expect(media, 'server folder "Media" is listed').toBeTruthy();
	const file = await (await page.request.post('/api/documents', { data: { kind: 'document', parent_id: media.id, name: 'mounted' } })).json();
	const marker = `DrivnMount${Date.now()}`;
	await editAndSave(page, file, marker);
	// The change is in the real file on the server.
	expect(await containsText(await readFile(`${MOUNT_DIR}/mounted.docx`), marker)).toBe(true);
});
