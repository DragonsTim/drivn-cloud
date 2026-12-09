// End-to-end check against a real office server (Collabora or ONLYOFFICE, see CI):
// open a DOCX in the editor, type, save, and read the text back from Drivn.
import { test, expect } from '@playwright/test';
import { readFile } from 'node:fs/promises';
import JSZip from 'jszip';

const USER = process.env.DRIVN_ADMIN_USER ?? 'admin';
const PASSWORD = process.env.DRIVN_ADMIN_PASSWORD ?? 'change-me-please';
const MARKER = `DrivnE2E${Date.now()}`;

async function upload(request, name, data) {
	const up = await (await request.post('/api/uploads', { data: { parent_id: null, name, size: data.length } })).json();
	const res = await request.patch(`/api/uploads/${up.id}?offset=0`, { data });
	expect(res.ok()).toBeTruthy();
	return (await res.json()).file;
}

async function documentText(request, id) {
	const res = await request.get(`/api/files/${id}/content`);
	const zip = await JSZip.loadAsync(await res.body());
	// Text only: Word splits runs freely (spell-check marks, revision ids).
	return (await zip.file('word/document.xml').async('string')).replace(/<[^>]+>/g, '');
}

test('edit and save a document in the office editor', async ({ page }) => {
	await page.goto('/login');
	await page.getByLabel('Username').fill(USER);
	await page.getByLabel('Password').fill(PASSWORD);
	await page.getByRole('button', { name: /sign in/i }).click();
	await expect(page).toHaveURL(/\/$/);

	const caps = await (await page.request.get('/api/office')).json();
	expect(caps.enabled, 'office server reachable and discovery parsed').toBe(true);
	expect(caps.extensions.docx).toContain('edit');

	const file = await upload(page.request, `e2e-${Date.now()}.docx`, await readFile(new URL('./fixtures/letter.docx', import.meta.url)));

	await page.goto(`/edit/${file.id}`);
	const frame = page.locator('iframe[title="Office editor"]');
	await expect(frame).toBeVisible();

	// The editor only shows the document after CheckFileInfo and GetFile passed (token + proof).
	// Wait for it to settle, then type into the page body at the document area.
	const box = await frame.boundingBox();
	let typed = false;
	for (let attempt = 0; attempt < 24 && !typed; attempt++) {
		// A fresh editor session if nothing got saved (the office server may still be restarting).
		if (attempt > 0 && attempt % 6 === 0) await page.reload();
		await page.waitForTimeout(5000);
		// Close welcome/what's-new dialogs that would swallow the typing.
		await page.keyboard.press('Escape');
		await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
		await page.keyboard.press('Escape');
		await page.mouse.click(box.x + box.width / 2, box.y + box.height / 2);
		await page.keyboard.press('Control+End');
		await page.keyboard.type(` ${MARKER}`, { delay: 20 });
		await page.keyboard.press('Control+s');
		await page.waitForTimeout(3000);
		typed = (await documentText(page.request, file.id)).includes(MARKER);
	}
	// Leaving the editor makes both servers write back unsaved changes.
	await page.goto('/');
	await expect
		.poll(async () => (await documentText(page.request, file.id)).includes(MARKER), {
			message: 'typed text saved back to Drivn via WOPI PutFile',
			timeout: 120_000,
			intervals: [3000]
		})
		.toBe(true);
	await page.screenshot({ path: 'test-results/after-save.png' });
});
