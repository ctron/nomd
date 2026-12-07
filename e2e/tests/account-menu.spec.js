import { expect, test } from '@playwright/test';

test('the username menu opens Settings and logs out', async ({ page }) => {
  await page.route('/api/me', (route) =>
    route.fulfill({ json: { id: 1, username: 'test-user' } }),
  );
  await page.route(/\/api\/(desks|integrations|machines|tokens)$/, (route) =>
    route.fulfill({ json: [] }),
  );
  await page.route('/api/auth/logout', (route) => route.fulfill({ status: 204 }));

  await page.goto('/');
  const account = page.getByRole('button', { name: 'test-user' });
  const settings = page.getByRole('link', { name: 'Settings', exact: true });
  const logout = page.getByRole('button', { name: 'Log out', exact: true });
  await expect(settings).toBeHidden();
  await expect(logout).toBeHidden();
  await expect(page.getByRole('link', { name: /nomd on GitHub/ }))
    .toHaveAttribute('href', 'https://github.com/ctron/nomd');

  await account.focus();
  await page.keyboard.press('Enter');
  await expect(settings).toBeVisible();
  await expect(page.locator('.account-version')).toHaveText(/^nomd \d+\.\d+\.\d+/);
  await page.keyboard.press('Escape');
  await expect(settings).toBeHidden();
  await expect(account).toBeFocused();

  await account.click();
  await settings.click();
  await expect(page).toHaveURL('/settings');
  await expect(page.getByRole('heading', { name: 'Connect a machine' })).toBeVisible();
  await expect(settings).toBeHidden();

  await account.click();
  await settings.click();
  await expect(settings).toBeHidden();

  await account.click();
  const request = page.waitForRequest((request) =>
    new URL(request.url()).pathname === '/api/auth/logout' && request.method() === 'POST',
  );
  await logout.click();
  await request;
  await expect(page).toHaveURL('/login');
  await expect(page.getByRole('button', { name: 'Log in', exact: true })).toBeVisible();
});
