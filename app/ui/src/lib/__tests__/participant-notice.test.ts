import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { participantNotice } from '../participantNotice';

// Detailed notice for meeting participants (#1009), copied from Settings → Privacy and shown in
// both READMEs ("Telling participants").

const root = join(__dirname, '../../../../..');
const defaults = { audio_retention_days: 0, transcript_retention_days: null };

describe('participant notice', () => {
  it('says what Sténo does and how to ask for deletion, in both languages', () => {
    const fr = participantNotice('fr', defaults);
    expect(fr).toContain('l’audio ne le quitte jamais');
    expect(fr).toContain('uniquement à l’assistant IA que j’ai choisi');
    expect(fr).toContain('que si je choisis de pouvoir la réécouter');
    expect(fr).toContain('supprimer la transcription');
    const en = participantNotice('en', defaults);
    expect(en).toContain('the audio never leaves it');
    expect(en).toContain('only to the AI assistant I chose');
    expect(en).toContain('only if I choose to be able to play it back');
    expect(en).toContain('delete this meeting’s transcript');
  });

  it('follows the retention settings', () => {
    expect(participantNotice('fr', defaults)).toContain('jusqu’à ce que je les supprime');
    expect(participantNotice('en', defaults)).toContain('as soon as the meeting is processed');
    const set = { audio_retention_days: 1, transcript_retention_days: 30 };
    expect(participantNotice('fr', set)).toContain('au plus tard 1 jour après');
    expect(participantNotice('fr', set)).toContain('au bout de 30 jours');
    expect(participantNotice('en', set)).toContain('at most 1 day after');
    expect(participantNotice('en', set)).toContain('after 30 days');
    expect(participantNotice('en', { audio_retention_days: 7, transcript_retention_days: 1 })).toContain('at most 7 days after');
  });

  it('is the text both READMEs show, with the default settings', () => {
    for (const readme of ['README.md', 'README.fr.md']) {
      const text = readFileSync(join(root, readme), 'utf8');
      expect(text, readme).toContain(participantNotice('fr', defaults));
      expect(text, readme).toContain(participantNotice('en', defaults));
    }
  });
});
