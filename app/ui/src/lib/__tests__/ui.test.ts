import { describe, expect, it } from 'vitest';
import { slug } from '../ui.svelte';

describe('slug', () => {
  it('keeps non-Latin letters instead of dropping them', () => {
    // Greek (the case from #444), Cyrillic, Turkish, Arabic.
    expect(slug('Σύσκεψη έργου')).toBe('συσκεψη-εργου');
    expect(slug('Совещание по проекту')).toBe('совещание-по-проекту');
    expect(slug('Toplantı notları')).toBe('toplantı-notları');
    expect(slug('اجتماع المشروع')).toBe('اجتماع-المشروع');
  });

  it('keeps letters whose accent NFD strips, it does not drop the letter', () => {
    expect(slug('Łódź sync')).toBe('łodz-sync');
    expect(slug('Straße øya')).toBe('straße-øya');
    expect(slug('Réunion de rentrée')).toBe('reunion-de-rentree');
  });

  it('falls back to meeting, not reunion, for an empty title', () => {
    expect(slug('')).toBe('meeting');
    expect(slug('!!!')).toBe('meeting');
    expect(slug('   ')).toBe('meeting');
  });

  it('still strips punctuation and lowercases Latin titles', () => {
    expect(slug('Weekly Sync #12!')).toBe('weekly-sync-12');
  });
});
