import { expect, test } from '@playwright/test';

const at = '2026-01-01T00:00:00Z';
const node = (id, title, extra = {}) => ({
  id, desk_id: 1, kind: 'task', title, body: '', status: 'todo', color: null,
  x: 40 + ((id - 1) % 3) * 300, y: 40 + Math.floor((id - 1) / 3) * 180, w: 270, h: 140,
  hidden: false, version: 1, ...extra,
});
const session = (id, state) => ({
  id, machine_id: 1, machine: 'laptop', agent: 'codex', external_id: `s${id}`, state,
  started_at: at, last_activity_at: at, last_message: 'Some message', todos: [], version: 1,
});
const pr = (id, node_id, ci) => ({
  id, node_id, desk_id: 1, kind: 'github_pr', key: `acme/app#${id}`, url: `https://github.com/acme/app/pull/${id}`,
  status: 'open', state: 'open', ci,
});

test('pills show the agent and the card, the tint shows the overall status', async ({ page }) => {
  const nodes = [
    node(1, 'Waiting', { session_id: 1 }),
    node(2, 'Failing', { session_id: 2 }),
    node(3, 'Ended', { session_id: 3 }),
    node(4, 'Doing', { session_id: 4, status: 'doing' }),
    node(5, 'Plain'),
    node(6, 'Memo', { kind: 'note' }),
    node(7, 'Mergeable'),
    node(8, 'Finished', { status: 'done' }),
  ];
  // unfinished dependencies have no influence on the overall status
  const edges = [3, 4].map((from, i) => ({ id: i + 1, desk_id: 1, from, to: 5, kind: 'depends_on', version: 1 }));
  const sessions = [session(1, 'waiting'), session(2, 'ended'), session(3, 'ended'), session(4, 'ended')];
  await page.route(/\/api\//, (route) => route.fulfill({ json: [] }));
  await page.route('/api/me', (route) => route.fulfill({ json: { id: 1, username: 'test-user' } }));
  await page.routeWebSocket('/api/events', () => {});
  await page.route('/api/sessions', (route) => route.fulfill({ json: sessions }));
  await page.route('/api/desks/1/snapshot', (route) =>
    route.fulfill({
      json: { desk: { id: 1, name: 'Desk', version: 1 }, nodes, edges, refs: [pr(1, 2, 'failure'), pr(2, 7, 'ready')] },
    }),
  );
  await page.goto('/desk/1');

  const card = (id) => page.locator(`[data-node="${id}"].node`);
  const background = (id) => card(id).evaluate((el) => getComputedStyle(el).backgroundColor);
  const expected = [
    [1, ['codex', 'needs input'], 'input', 'Needs input'],
    [2, ['codex', 'ended'], 'blocked', 'Blocked'],
    [3, ['codex', 'ended'], null, 'Pending'],
    [4, ['codex', 'ended', 'doing'], 'progress', 'In progress'],
    [5, ['todo'], null, 'Pending'],
    [7, ['todo'], 'ready', 'Ready to continue'],
    [8, ['done'], null, 'Done'],
  ];
  for (const [id, pills, tint, label] of expected) {
    await expect(card(id).locator('.pill')).toHaveText(pills, { ignoreCase: true });
    await expect(card(id)).toHaveAttribute('title', new RegExp(`^Overall status: ${label}`));
    if (tint) {
      await expect(card(id)).toHaveAttribute('data-work', tint);
      expect(await background(id)).not.toBe(await background(5));
    } else {
      await expect(card(id)).not.toHaveAttribute('data-work');
    }
  }
  await expect(card(2)).toHaveAttribute('title', /acme\/app#1/);

  // a note has no overall status and looks like an untinted card
  await expect(card(6)).not.toHaveAttribute('data-work');
  await expect(card(6)).not.toHaveAttribute('title');
  expect(await background(6)).toBe(await background(5));

  // the work panel uses the same tints
  await page.getByRole('button', { name: /^Work/ }).click();
  const heading = page.locator('.work-panel h4', { hasText: 'Blocked' });
  expect(await heading.evaluate((el) => getComputedStyle(el).backgroundColor)).toBe(await background(2));

  if (process.env.SHOTS) {
    for (const colorScheme of ['light', 'dark']) {
      await page.emulateMedia({ colorScheme });
      await page.screenshot({ path: `${process.env.SHOTS}/${colorScheme}.png` });
    }
  }
});
