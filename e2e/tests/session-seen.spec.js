import { expect, test } from '@playwright/test';

test('a seen session can be put back into the inbox from the sessions page', async ({ page }) => {
  const at = '2026-12-01T10:00:00Z';
  let session = {
    id: 7, agent: 'claude-code', external_id: 'abc', machine_id: 1, machine: 'laptop', title: 'Fix it',
    state: 'ended', started_at: at, last_activity_at: at, seen_at: at, todos: [], version: 1,
  };
  const updates = [];
  await page.route(/\/api\//, (route) => route.fulfill({ json: [] }));
  await page.route('/api/me', (route) => route.fulfill({ json: { id: 1, username: 'test-user' } }));
  await page.route('/api/sessions', (route) => route.fulfill({ json: [session] }));
  await page.route('/api/sessions/7', (route) => {
    const upd = route.request().postDataJSON();
    updates.push(upd);
    session = { ...session, seen_at: upd.seen ? at : undefined, version: session.version + 1 };
    return route.fulfill({ json: session });
  });

  await page.goto('/sessions');
  await page.getByRole('button', { name: 'Unseen', exact: true }).click();
  await page.getByRole('button', { name: 'Seen', exact: true }).click();
  await expect(page.getByRole('button', { name: 'Unseen', exact: true })).toBeVisible();
  expect(updates.map((u) => u.seen)).toEqual([false, true]);

  // archived sessions are never in the inbox
  session = { ...session, state: 'archived' };
  await page.reload();
  await page.getByLabel('show archived').check();
  await expect(page.getByRole('button', { name: 'Unarchive' })).toBeVisible();
  await expect(page.getByRole('button', { name: /seen/i })).toHaveCount(0);
});
