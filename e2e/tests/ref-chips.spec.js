import { expect, test } from '@playwright/test';

test('chips have icons and show their details in a popover', async ({ page }) => {
  const url = 'https://docs.example.com/a/rather/long/path/to/the/documentation?with=parameters';
  const ref = (id, extra) => ({ id, node_id: 1, desk_id: 1, ...extra });
  const refs = [
    ref(1, {
      kind: 'github_pr', key: 'acme/app#1', url: 'https://github.com/acme/app/pull/1',
      title: 'Use sortable version keys when correlating advisories', status: 'active', state: 'draft',
      assignee: 'alice', ci: 'failure',
    }),
    ref(2, { kind: 'url', key: 'docs.example.com/a/rather…', url }),
    ref(3, { kind: 'github_issue', key: 'acme/app#2', url: 'https://github.com/acme/app/issues/2', fetch_error: 'not found' }),
  ];
  const node = {
    id: 1, desk_id: 1, kind: 'task', title: 'First', body: '', status: 'todo', color: null,
    x: 100, y: 120, w: 420, h: 120, hidden: false, version: 1,
  };
  const closed = ref(4, {
    node_id: 2, kind: 'github_pr', key: 'acme/app#3', url: 'https://github.com/acme/app/pull/3', status: 'closed', state: 'merged',
  });
  await page.route(/\/api\//, (route) => route.fulfill({ json: [] }));
  await page.route('/api/me', (route) => route.fulfill({ json: { id: 1, username: 'test-user' } }));
  await page.routeWebSocket('/api/events', () => {});
  await page.route('/api/desks/1/snapshot', (route) =>
    route.fulfill({
      json: {
        desk: { id: 1, name: 'Desk', version: 1 },
        nodes: [node, { ...node, id: 2, title: 'Second', y: 560 }],
        edges: [], refs: [...refs, closed],
      },
    }),
  );
  await page.goto('/desk/1');

  const chips = page.locator('[data-node="1"] a.ref-chip');
  const popover = page.locator('.ref-popover');
  const shot = async (name) => {
    if (!process.env.SHOTS) return;
    for (const colorScheme of ['light', 'dark']) {
      await page.emulateMedia({ colorScheme });
      await page.screenshot({ path: `${process.env.SHOTS}/${name}-${colorScheme}.png` });
    }
  };
  await expect(chips).toHaveCount(3);
  for (const i of [0, 1, 2]) {
    await expect(chips.nth(i).locator('.ref-kind svg')).toBeVisible();
    await expect(chips.nth(i).locator('.ref-kind')).toHaveText('');
  }
  // the icon is the same for both, the name is not
  await expect(chips.nth(0)).toHaveAccessibleName(/^PR: acme\/app#1/);
  await expect(chips.nth(2)).toHaveAccessibleName(/^issue: /);
  await expect(chips.nth(1)).toHaveAccessibleName(`link: ${url}`);

  await chips.nth(0).hover();
  await expect(popover).toBeVisible();
  for (const text of ['Pull request acme/app#1', 'draft', 'Use sortable version keys', 'Assigned to alice', 'CI failed']) {
    await expect(popover).toContainText(text);
  }
  const [chip, box] = [await chips.nth(0).boundingBox(), await popover.boundingBox()];
  expect(box.y).toBeGreaterThanOrEqual(chip.y + chip.height);
  await shot('pr');

  await chips.nth(1).hover();
  await expect(popover).toHaveCount(1);
  await expect(popover).toContainText(url);
  await shot('link');
  await page.keyboard.press('Escape');
  await expect(popover).toHaveCount(0);

  await chips.nth(2).hover();
  await expect(popover).toContainText('Issue acme/app#2');
  await expect(popover).toContainText('not found');
  await page.mouse.move(5, 400);
  await expect(popover).toHaveCount(0);

  // from the keyboard
  await chips.nth(0).focus();
  await page.keyboard.press('Tab');
  await expect(popover).toContainText(url);
  await page.keyboard.press('Escape');

  // near the bottom of the window it opens above; nothing suggests to set the card done
  const last = page.locator('[data-node="2"] .ref-chip');
  await expect(last).toHaveCount(1);
  await last.hover();
  await expect(popover).toContainText('merged');
  const above = await popover.boundingBox();
  expect(above.y + above.height).toBeLessThanOrEqual((await last.boundingBox()).y);
  await page.mouse.move(5, 400);
  await page.locator('[data-node="2"]').click({ position: { x: 100, y: 60 } });
  await expect(page.getByRole('tablist')).toBeVisible();
  await expect(page.getByText('Everything this card references is closed')).toHaveCount(0);

  // the side panel uses the same chips
  await page.keyboard.press('Escape');
  await page.locator('[data-node="1"]').click({ position: { x: 100, y: 60 } });
  await page.getByRole('tab', { name: /Links/ }).click();
  await page.locator('.ref-editor a.ref-chip').nth(1).hover();
  await expect(popover).toContainText(url);
  await shot('panel');
});
