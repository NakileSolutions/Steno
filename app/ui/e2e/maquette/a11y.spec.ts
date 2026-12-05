// Automated accessibility check (issue #308): axe-core on each main screen of the mock UI, in the
// light and the dark theme, against WCAG 2.0 / 2.1 A and AA. A violation that is not listed in
// `KNOWN` fails the test, so a contrast token or a missing name cannot come back unnoticed.
// `KNOWN` is the list of violations found when this check was added: fix one, then remove its
// entry (the test also fails on an entry that no longer matches anything, to keep it short).
import AxeBuilder from '@axe-core/playwright';
import { expect, test, type Page } from '@playwright/test';

const SCREENS: [string, string][] = [
  ['meetings', '/meetings'],
  ['meeting', '/meetings/daily-orion'],
  ['transcript', '/meetings/daily-orion?tab=transcript'],
  ['projects', '/projects'],
  ['project', '/projects/3'],
  ['live', '/live'],
  ['search', '/search?q=budget'],
  ['actions', '/actions'],
  ['settings-agent', '/settings?section=agent'],
  ['settings-voice', '/settings?section=voice'],
  ['settings-audio', '/settings?section=audio'],
  ['settings-privacy', '/settings?section=privacy'],
  ['settings-profile', '/settings?section=profile'],
];

/** Known violations, `screen theme rule` → why it is still there. */
const KNOWN: Record<string, string> = {
  // The speaker buttons are named "Renommer <name>", but they also show the speaker's avatar
  // initial and, once renamed, the original label ("Eux-1"), which the name leaves out (WCAG 2.5.3).
  'transcript light label-content-name-mismatch': 'speaker buttons: visible label not in the name',
  'transcript dark label-content-name-mismatch': 'speaker buttons: visible label not in the name',
  // Faint hint text (`.faint`, `--text-3`) on the tinted background of a selected choice card
  // (agent, spoken language): 4.2 to 4.4:1 instead of 4.5:1 (WCAG 1.4.3).
  'settings-agent light color-contrast': 'faint text on the selected agent card',
  'settings-agent dark color-contrast': 'faint text on the selected agent card',
  'settings-audio light color-contrast': 'faint text on the selected card',
  'settings-audio dark color-contrast': 'faint text on the selected card',
};

async function open(page: Page, route: string) {
  await page.goto(`/#${route}`);
  await expect(page.getByRole('navigation', { name: 'Navigation principale' })).toBeVisible();
  // The window's noise texture is a decorative, almost transparent layer over everything
  // (`.shell::before`): axe cannot see through it and would skip every contrast check.
  await page.addStyleTag({ content: '.shell::before { display: none !important; }' });
  // Let the fake backend answer and the screen settle (lists, skeletons, transitions).
  await page.waitForLoadState('networkidle');
  await page.waitForTimeout(400);
}

for (const scheme of ['light', 'dark'] as const) {
  test.describe(`accessibility (${scheme} theme)`, () => {
    test.use({ colorScheme: scheme });
    for (const [screen, route] of SCREENS) {
      test(`${screen}: no new WCAG A/AA violation`, async ({ page }) => {
        await page.emulateMedia({ reducedMotion: 'reduce' });
        await open(page, route);
        const { violations } = await new AxeBuilder({ page }).withTags(['wcag2a', 'wcag2aa', 'wcag21a', 'wcag21aa']).analyze();
        const found = violations.map((v) => ({
          key: `${screen} ${scheme} ${v.id}`,
          help: v.help,
          nodes: v.nodes.slice(0, 5).map((n) => `${n.target.join(' ')}: ${n.failureSummary?.split('\n').slice(1).join(' ').trim() ?? ''}`),
        }));
        const unexpected = found.filter((v) => !(v.key in KNOWN));
        expect(unexpected, JSON.stringify(unexpected, null, 2)).toEqual([]);
        const fixed = Object.keys(KNOWN).filter((k) => k.startsWith(`${screen} ${scheme} `) && !found.some((v) => v.key === k));
        expect(fixed, 'fixed: remove these entries from KNOWN').toEqual([]);
      });
    }
  });
}
