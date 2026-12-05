import { afterEach, describe, expect, it } from 'vitest';
import { setLang, t } from '../i18n.svelte';
import { slug } from '../ui.svelte';

afterEach(() => setLang('fr'));

describe('slug (export file names, issue #444)', () => {
  it('keeps the letters of any script', () => {
    expect(slug('Σύσκεψη έργου')).toBe('συσκεψη-εργου');
    expect(slug('Ανασκόπηση')).toBe('ανασκοπηση');
    expect(slug('Планёрка команды')).toBe('планёрка-команды');
    expect(slug('Огляд проєкту Їжак')).toBe('огляд-проєкту-їжак');
    expect(slug('Ежедневная встреча Й')).toBe('ежедневная-встреча-й');
    expect(slug('週次ミーティング 第2回')).toBe('週次ミーティング-第2回');
    expect(slug('주간 회의')).toBe('주간-회의');
  });

  it('drops Latin accents but keeps letters without an ASCII base', () => {
    expect(slug('Réunion d’équipe')).toBe('reunion-d-equipe');
    expect(slug('Łódź sync')).toBe('łodz-sync');
    expect(slug('Straße Øresund')).toBe('straße-øresund');
  });

  it('replaces characters unsafe in file names and control characters', () => {
    expect(slug('Q3: plan/budget\\v2 *draft*? <a|b> "x"')).toBe('q3-plan-budget-v2-draft-a-b-x');
    expect(slug('Ligne\u0000un\ttab\u007fdeux​fin')).toBe('ligne-un-tab-deux-fin');
    expect(slug('  ...Sprint 12...  ')).toBe('sprint-12');
  });

  it('caps the length so the file name stays within file system limits', () => {
    const name = slug('会'.repeat(200));
    expect(Array.from(name).length).toBeLessThanOrEqual(60);
    expect(new TextEncoder().encode(name).length).toBeLessThanOrEqual(180);
    expect(slug('ab '.repeat(40))).not.toMatch(/-$/);
  });

  it('falls back to a word in the interface language', () => {
    expect(slug('')).toBe('reunion');
    expect(slug('?!')).toBe('reunion');
    setLang('en');
    expect(slug('')).toBe('meeting');
    expect(slug('', t('projet'))).toBe('project');
    expect(t('steno-reglages')).toBe('steno-settings');
  });
});
