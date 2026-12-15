import { expect, test } from '@playwright/test';

const node = (id, title, x) => ({
  id, desk_id: 1, kind: 'task', title, body: `notes of ${title}`, status: 'todo', color: null,
  x, y: 100, w: 200, h: 120, hidden: false, version: 1,
});

test('the sidebar action buttons stay at the bottom while the content scrolls', async ({ page }) => {
  await page.setViewportSize({ width: 900, height: 600 });
  await page.route(/\/api\//, (route) => route.fulfill({ json: [] }));
  await page.route('/api/me', (route) => route.fulfill({ json: { id: 1, username: 'test-user' } }));
  await page.routeWebSocket('/api/events', () => {});
  // enough references to make the links tab taller than the side panel
  const refs = Array.from({ length: 60 }, (_, i) => ({
    id: 100 + i, node_id: 1, desk_id: 1, kind: 'url', key: `key-${i}`,
    url: `https://example.com/${i}`, title: null, state: null, status: null,
    assignee: null, fetch_error: null,
  }));
  await page.route('/api/desks/1/snapshot', (route) =>
    route.fulfill({
      json: {
        desk: { id: 1, name: 'Desk', version: 1 },
        nodes: [node(1, 'First', 100)],
        edges: [],
        refs,
      },
    }),
  );

  await page.goto('/desk/1');
  await page.locator('.node', { hasText: 'First' }).click();
  await page.getByRole('tab', { name: /Links/ }).click();

  const aside = page.locator('.inspector');
  const panel = page.locator('#tab-links');
  const save = page.getByRole('button', { name: 'Save', exact: true });

  // the links are taller than the panel: the panel itself scrolls …
  await expect(panel).toBeVisible();
  expect(await panel.evaluate((el) => el.scrollHeight > el.clientHeight)).toBe(true);
  // … not the whole sidebar (whose bottom holds the buttons)
  expect(await aside.evaluate((el) => el.scrollHeight <= el.clientHeight)).toBe(true);

  // the buttons are pinned at the bottom of the sidebar
  await expect(save).toBeVisible();
  const asideBox = await aside.boundingBox();
  const saveBox = await save.boundingBox();
  expect(saveBox.y).toBeGreaterThanOrEqual(asideBox.y);
  expect(saveBox.y + saveBox.height).toBeLessThanOrEqual(asideBox.y + asideBox.height - 4);

  // scrolling the content does not move them
  await panel.evaluate((el) => { el.scrollTop = el.scrollHeight; });
  const scrolled = await save.boundingBox();
  expect(Math.abs(scrolled.y - saveBox.y)).toBeLessThan(1);
});
