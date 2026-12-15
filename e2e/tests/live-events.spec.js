import { expect, test } from '@playwright/test';

test('the desk follows the event stream and reconnects', async ({ page }) => {
  let desk = { id: 1, name: 'Before', version: 1 };
  let snapshots = 0;
  const sockets = [];
  await page.route(/\/api\//, (route) => route.fulfill({ json: [] }));
  await page.route('/api/me', (route) => route.fulfill({ json: { id: 1, username: 'test-user' } }));
  await page.route('/api/desks/1/snapshot', (route) => {
    snapshots += 1;
    return route.fulfill({ json: { desk, nodes: [], edges: [], refs: [] } });
  });
  await page.routeWebSocket('/api/events', (ws) => {
    sockets.push(ws);
    ws.send(JSON.stringify({ event: 'hello' }));
  });

  await page.goto('/desk/1');
  await expect.poll(() => sockets.length).toBe(1);
  // the initial load, and the one after `hello`
  await expect.poll(() => snapshots).toBe(2);

  // a lost connection is opened again, and the state reloaded
  desk = { ...desk, name: 'After', version: 2 };
  await sockets[0].close();
  await expect.poll(() => sockets.length).toBe(2);
  await expect.poll(() => snapshots).toBe(3);
  await expect(page.getByText('After').first()).toBeVisible();

  // an expired session ends in the login form
  await page.route('/api/me', (route) => route.fulfill({ status: 401, json: { error: 'unauthorized' } }));
  await sockets[1].close();
  await expect(page.getByLabel('Password')).toBeVisible();
  expect(sockets.length).toBe(2);
});
