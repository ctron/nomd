import { expect, test } from '@playwright/test';

test('shift-selected cards move together on the desk and through a portal', async ({ page }) => {
  const nodes = [1, 2, 3].map((id) => ({
    id, desk_id: 1, kind: id === 3 ? 'portal' : 'task', title: `Card ${id}`,
    target_desk_id: id === 3 ? 2 : null,
    body: '', status: 'todo', x: id * 240 - 180, y: 120, w: 200, h: 120,
    hidden: false, version: 1,
  }));
  const updates = new Map();
  const transfers = [];
  await page.route(/\/api\//, (route) => route.fulfill({ json: [] }));
  await page.route('/api/me', (route) => route.fulfill({ json: { id: 1, username: 'test-user' } }));
  await page.routeWebSocket('/api/events', () => {});
  await page.route('/api/desks', (route) =>
    route.fulfill({ json: [{ id: 1, name: 'Desk', version: 1 }, { id: 2, name: 'Destination', version: 1 }] }),
  );
  await page.route('/api/desks/1/snapshot', (route) =>
    route.fulfill({ json: { desk: { id: 1, name: 'Desk', version: 1 }, nodes, edges: [], refs: [] } }),
  );
  await page.route(/\/api\/nodes\/[12]$/, (route) => {
    const id = Number(route.request().url().at(-1));
    const update = route.request().postDataJSON();
    updates.set(id, update);
    return route.fulfill({ json: { ...nodes[id - 1], ...update, version: 2 } });
  });
  await page.route('/api/nodes/move', (route) => {
    const request = route.request().postDataJSON();
    transfers.push(request);
    return route.fulfill({
      json: request.ids.map((id) => ({ ...nodes[id - 1], desk_id: 2, version: 3 })),
    });
  });

  await page.goto('/desk/1');
  const first = page.locator('[data-node="1"]');
  const second = page.locator('[data-node="2"]');
  const portal = page.locator('[data-node="3"]');
  await first.click();
  await second.click({ modifiers: ['Shift'] });
  await expect(page.locator('.node.selected')).toHaveCount(2);

  const drag = async (x, y) => {
    const box = await first.boundingBox();
    await page.mouse.move(box.x + 30, box.y + 45);
    await page.mouse.down();
    await page.mouse.move(x, y, { steps: 8 });
    await page.mouse.up();
  };
  const box = await first.boundingBox();
  await drag(box.x + 90, box.y + 125);
  await expect.poll(() => [...updates.entries()].sort()).toEqual([
    [1, { x: 120, y: 200 }], [2, { x: 360, y: 200 }],
  ]);
  await expect(page.locator('.node.selected')).toHaveCount(2);

  const destination = await portal.boundingBox();
  await drag(destination.x + 40, destination.y + 40);
  await expect(first).toHaveCount(0);
  await expect(second).toHaveCount(0);
  expect(transfers).toEqual([{ ids: [1, 2], portal: 3 }]);
});
