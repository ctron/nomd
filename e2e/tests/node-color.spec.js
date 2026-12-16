import { expect, test } from '@playwright/test';

test('the color picker matches the marker of the card, and the color can be removed', async ({ page }) => {
  let node = {
    id: 1, desk_id: 1, kind: 'task', title: 'First', body: '', status: 'todo', color: null,
    x: 100, y: 100, w: 200, h: 120, hidden: false, version: 1,
  };
  const updates = [];
  await page.route(/\/api\//, (route) => route.fulfill({ json: [] }));
  await page.route('/api/me', (route) => route.fulfill({ json: { id: 1, username: 'test-user' } }));
  await page.routeWebSocket('/api/events', () => {});
  await page.route('/api/desks/1/snapshot', (route) =>
    route.fulfill({ json: { desk: { id: 1, name: 'Desk', version: 1 }, nodes: [node], edges: [], refs: [] } }),
  );
  await page.route('/api/nodes/1', (route) => {
    const upd = route.request().postDataJSON();
    updates.push(upd);
    node = { ...node, ...upd, version: node.version + 1 };
    return route.fulfill({ json: node });
  });

  await page.goto('/desk/1');
  const card = page.locator('.node', { hasText: 'First' });
  await card.click();
  const picker = page.locator('.inspector input[type=color]');
  const remove = page.getByTitle('No color');
  const marker = () => card.evaluate((el) => getComputedStyle(el).borderLeftColor);
  const swatch = () => picker.evaluate((el) => {
    // resolve the variable the swatch is painted with
    const probe = document.createElement('i');
    probe.style.color = getComputedStyle(el).getPropertyValue('--node-color');
    document.body.append(probe);
    const color = getComputedStyle(probe).color;
    probe.remove();
    return color;
  });

  const initial = await marker();
  expect(await swatch()).toBe(initial);
  await expect(remove).toBeHidden();

  await picker.fill('#ff0000');
  await picker.dispatchEvent('change');
  await expect.poll(marker).toBe('rgb(255, 0, 0)');
  expect(await swatch()).toBe('rgb(255, 0, 0)');

  await remove.click();
  await expect.poll(marker).toBe(initial);
  expect(await swatch()).toBe(initial);
  await expect(remove).toBeHidden();
  expect(updates.at(-1)).toEqual({ color: null });
});
