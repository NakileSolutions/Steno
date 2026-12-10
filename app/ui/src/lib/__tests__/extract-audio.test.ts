// Audio of an extract (#947): when it can be exported (kept audio, not confidential, at least one
// sentence with audio), the menu item, and the fake backend's rules. Invented data only.
import { describe, expect, it } from 'vitest';
import { audioExtension, extractAudioBlocked, extractMenu } from '../extracts';
import { createMockBackend } from '../mock';
import type { Extract, MeetingAudio, MeetingSummary, Segment } from '../types';

const extract = (sentences: number[]): Extract => ({
  id: 4,
  meeting_id: 'atelier-lutins',
  meeting_title: 'Atelier des lutins',
  meeting_started_at: '2026-11-24T10:00:00+01:00',
  project_id: null,
  t0: 10,
  t1: 24,
  title: 'Le parapluie',
  created_at: '2026-11-24T10:30:00+01:00',
  updated_at: '2026-11-24T10:30:00+01:00',
  sentences: sentences.map((id) => ({ segment_id: id, ts: '2026-11-24T10:00:10+01:00', t0: 10, t1: 14, speaker: 'Eux-1', display_name: null, text: 'La licorne a retrouvé son parapluie.' })),
});
const kept: MeetingAudio = { meeting_id: 'atelier-lutins', state: 'kept', bytes: 1, duration_s: 60, mime: 'audio/mp4', cuts: [], error: null, no_audio: [9] };

describe('audio of an extract', () => {
  it('needs the meeting’s kept audio and one sentence with audio', () => {
    expect(extractAudioBlocked(extract([1, 9]), kept)).toBeNull();
    expect(extractAudioBlocked(extract([1]), null)).toMatch('n’est pas conservé');
    expect(extractAudioBlocked(extract([1]), { ...kept, state: 'on' })).toMatch('n’est pas conservé');
    expect(extractAudioBlocked(extract([1]), { ...kept, meeting_id: 'autre' })).toMatch('n’est pas conservé');
    expect(extractAudioBlocked(extract([1]), kept, { confidential: true })).toMatch('confidentielle');
    expect(extractAudioBlocked(extract([9]), kept)).toMatch('Aucune phrase');
    expect(extractAudioBlocked(extract([]), kept)).toMatch('plus dans la transcription');
    expect(audioExtension(kept)).toBe('.m4a');
    expect(audioExtension({ ...kept, mime: 'audio/ogg' })).toBe('.ogg');
    expect(audioExtension(null)).toBe('');
  });

  it('is an item of the extract’s menu, disabled with the reason', () => {
    const item = (audio: MeetingAudio | null) => extractMenu(extract([1]), () => {}, { confidential: false, status: 'done' }, audio).find((i) => i.label === 'Exporter l’audio…')!;
    expect(item(kept).disabled).toBe(false);
    expect(item(kept).hint).toBe('.m4a');
    expect(item(null).disabled).toBe(true);
    expect(item(null).title).toMatch('n’est pas conservé');
  });

  it('is refused by the fake backend without kept audio or with only sentences without audio', async () => {
    const b = createMockBackend();
    const list = await b.invoke<MeetingSummary[]>('list_meetings', { filter: {} });
    const audios = await Promise.all(list.map((s) => b.invoke<MeetingAudio>('get_meeting_audio', { id: s.id })));
    const demo = audios.find((a) => a.state === 'kept')!;
    const segments = await b.invoke<Segment[]>('get_transcript', { id: demo.meeting_id, includePrivate: false });
    const said = segments.filter((s) => !s.private && !s.is_echo).slice(0, 2).map((s) => s.id);
    const e = await b.invoke<Extract>('create_extract', { meetingId: demo.meeting_id, segmentIds: said });
    expect(await b.invoke<string>('save_extract_audio', { id: e.id })).toMatch(/\.wav$/);
    await b.invoke('set_keep_audio', { id: demo.meeting_id, on: false });
    await expect(b.invoke('save_extract_audio', { id: e.id })).rejects.toMatch('n’est pas conservé');
    await expect(b.invoke('save_extract_audio', { id: 999 })).rejects.toMatch('introuvable');
  });
});
