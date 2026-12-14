import { expect, test } from '@playwright/test';

const node = (id, title, x) => ({
  id, desk_id: 1, kind: 'task', title, body: `notes of ${title}`, status: 'todo', color: null,
  x, y: 100, w: 200, h: 120, hidden: false, version: 1,
});

test('the side panel has tabs and opens the next card on the last one', async ({ page }) => {
  await page.route(/\/api\//, (route) => route.fulfill({ json: [] }));
  await page.route('/api/me', (route) => route.fulfill({ json: { id: 1, username: 'test-user' } }));
  await page.route('/api/events', (route) => route.fulfill({ status: 204 }));
  await page.route('/api/desks/1/snapshot', (route) =>
    route.fulfill({
      json: {
        desk: { id: 1, name: 'Desk', version: 1 },
        nodes: [node(1, 'First', 100), node(2, 'Second', 500)],
        edges: [],
        refs: [{
          id: 7, node_id: 2, desk_id: 1, kind: 'url', key: 'example.com', url: 'https://example.com/',
          title: null, state: null, status: null, assignee: null, fetch_error: null,
        }],
      },
    }),
  );

  await page.goto('/desk/1');
  await page.locator('.node', { hasText: 'First' }).click();

  const tab = (name) => page.getByRole('tab', { name });
  const notes = page.getByLabel('Notes');
  await expect(tab('Card')).toHaveAttribute('aria-selected', 'true');
  await expect(notes).toHaveValue('notes of First');
  await expect(page.getByText('Move to desk')).toBeVisible();
  await expect(page.getByText('Start an agent session')).toBeHidden();

  await tab('Agent').click();
  await expect(page.getByText('Start an agent session')).toBeVisible();
  await expect(notes).toBeHidden();

  // the arrow keys move between tabs
  await page.keyboard.press('ArrowLeft');
  await expect(tab('Links')).toHaveAttribute('aria-selected', 'true');
  await expect(tab('Links')).toBeFocused();
  await expect(page.getByText('References')).toBeVisible();
  await expect(page.getByText('Move to desk')).toBeHidden();

  // dismiss the panel, then open another card: it opens on the same tab
  await page.keyboard.press('Escape');
  await page.mouse.click(400, 600);
  await expect(page.getByRole('tablist')).toBeHidden();
  await page.locator('.node', { hasText: 'Second' }).click();
  await expect(tab('Links')).toHaveAttribute('aria-selected', 'true');
  await expect(tab(/Links/)).toContainText('1');
  await expect(page.locator('.ref-editor')).toContainText('example.com');

  // and after a reload
  await page.reload();
  await page.locator('.node', { hasText: 'First' }).click();
  await expect(tab('Links')).toHaveAttribute('aria-selected', 'true');
});

test('resume switches between the original session and an agent handoff', async ({ page }) => {
  const session = {
    id: 12, machine_id: 1, machine: 'laptop', agent: 'claude', external_id: 'session-12',
    state: 'idle', summary: 'Check the login test first.',
    started_at: '2026-01-01T00:00:00Z', last_activity_at: '2026-01-01T00:00:00Z',
    todos: [], version: 1,
  };
  await page.route(/\/api\//, (route) => route.fulfill({ json: [] }));
  await page.route('/api/me', (route) => route.fulfill({ json: { id: 1, username: 'test-user' } }));
  await page.route('/api/events', (route) => route.fulfill({ status: 204 }));
  await page.route('/api/sessions', (route) => route.fulfill({ json: [session] }));
  await page.route('/api/desks/1/snapshot', (route) => route.fulfill({
    json: {
      desk: { id: 1, name: 'Desk', version: 1 },
      nodes: [{ ...node(42, 'Fix login', 100), session_id: session.id }],
      edges: [],
    },
  }));
  await page.goto('/desk/1');
  await page.locator('.node', { hasText: 'Fix login' }).click();
  await page.getByRole('tab', { name: 'Agent' }).click();

  const agent = page.getByRole('combobox', { name: 'Agent' });
  const details = page.locator('.session-details');
  const command = details.locator('.resume code');
  await expect(details.getByText('Check the login test first.', { exact: true })).toBeVisible();
  await expect(command).toHaveText('nomd resume 12');
  await agent.selectOption('codex');
  await expect(command).toHaveText('nomd resume 12 --agent codex --card 42');
  await agent.selectOption('claude');
  await expect(command).toHaveText('nomd resume 12 --agent claude --card 42');
  await agent.selectOption({ label: 'Original session' });
  await expect(command).toHaveText('nomd resume 12');
});
