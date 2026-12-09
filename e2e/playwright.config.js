import { defineConfig } from '@playwright/test';

export default defineConfig({
	testDir: '.',
	timeout: 5 * 60_000,
	retries: 0,
	reporter: [['list']],
	use: {
		baseURL: process.env.DRIVN_URL ?? 'http://localhost:8080',
		viewport: { width: 1400, height: 900 },
		screenshot: 'only-on-failure',
		trace: 'retain-on-failure'
	}
});
