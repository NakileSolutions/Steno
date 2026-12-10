// Kept meeting audio (D-004): where a sentence plays in the cut audio, and the fake backend's rules
// (off by default, never for a confidential meeting, gone with the meeting). Invented data only.
import { describe, expect, it } from 'vitest';
import { audioSize, audioTime, canPlay, clockTime, hasNoAudio, player, playFrom } from '../audioPlayer.svelte';
import { createMockBackend } from '../mock';
import type { LiveState, Meeting, MeetingAudio, MeetingSummary, Settings } from '../types';

describe('kept meeting audio', () => {
  it('maps a sentence time onto the audio without its asides', () => {
    const cuts: [number, number][] = [[10, 12], [20, 25]];
    expect(audioTime(5, cuts)).toBe(5);
    expect(audioTime(11, cuts)).toBe(10);
    expect(audioTime(15, cuts)).toBe(13);
    expect(audioTime(30, cuts)).toBe(23);
    expect(audioTime(0, [])).toBe(0);
  });

  it('formats a length and a size', () => {
    expect(clockTime(65)).toBe('1:05');
    expect(clockTime(3_725)).toBe('1:02:05');
    expect(audioSize(11_520_000, 'fr')).toBe('11,5 Mo');
    expect(audioSize(11_520_000, 'en')).toBe('11.5 MB');
    expect(audioSize(900, 'fr')).toBe('900 o');
  });

  it('plays only a sentence of the open meeting whose audio is kept, never an aside', () => {
    const kept: MeetingAudio = { meeting_id: 'm1', state: 'kept', bytes: 1, duration_s: 60, mime: 'audio/mp4', cuts: [], error: null, no_audio: [] };
    player.audio = kept;
    expect(canPlay('m1', 3)).toBe(true);
    expect(canPlay('m1', 3, true)).toBe(false);
    expect(canPlay('m1', null)).toBe(false);
    expect(canPlay('m2', 3)).toBe(false);
    player.audio = { ...kept, state: 'on' };
    expect(hasNoAudio('m1', 7)).toBe(false);
    expect(canPlay('m1', 3)).toBe(false);
    playFrom(12);
    playFrom(14);
    expect(player.ask).toEqual({ t: 14, n: 2 });
    player.audio = null;
    player.ask = null;
  });

  it('never plays a sentence merged from a received file: the audio at its time is someone else', () => {
    player.audio = { meeting_id: 'm1', state: 'kept', bytes: 1, duration_s: 60, mime: 'audio/mp4', cuts: [], error: null, no_audio: [7] };
    expect(canPlay('m1', 3, false, 6)).toBe(true);
    expect(canPlay('m1', 3, false, 7)).toBe(false);
    expect(hasNoAudio('m1', 7)).toBe(true);
    expect(hasNoAudio('m1', 6)).toBe(false);
    expect(hasNoAudio('m2', 7)).toBe(false);
    player.audio = null;
  });

  it('is off by default, refused for a confidential meeting, and kept at the end when on', async () => {
    const b = createMockBackend();
    const settings = await b.invoke<Settings>('get_settings');
    expect(settings.privacy.keep_meeting_audio).toBe(false);
    const m = await b.invoke<Meeting>('start_meeting', { title: 'Revue des lutins' });
    expect((await b.invoke<MeetingAudio>('get_meeting_audio', { id: m.id })).state).toBe('off');
    expect((await b.invoke<LiveState>('live_state')).keep_audio).toBe(false);
    expect((await b.invoke<MeetingAudio>('set_keep_audio', { id: m.id, on: true })).state).toBe('on');
    expect((await b.invoke<LiveState>('live_state')).keep_audio).toBe(true);
    await b.invoke('stop_meeting');
    const kept = await b.invoke<MeetingAudio>('get_meeting_audio', { id: m.id });
    expect(kept.state).toBe('kept');
    expect(kept.bytes).toBeGreaterThan(0);
    await b.invoke('set_confidential', { id: m.id, on: true });
    expect((await b.invoke<MeetingAudio>('get_meeting_audio', { id: m.id })).state).toBe('off');
    await expect(b.invoke('set_keep_audio', { id: m.id, on: true })).rejects.toMatch('confidentielle');
  });

  it('is gone with the meeting', async () => {
    const b = createMockBackend();
    const list = await b.invoke<MeetingSummary[]>('list_meetings', { filter: {} });
    const audios = await Promise.all(list.map((s) => b.invoke<MeetingAudio>('get_meeting_audio', { id: s.id })));
    const demo = audios.find((a) => a.state === 'kept');
    expect(demo).toBeTruthy();
    await b.invoke('delete_meeting', { id: demo!.meeting_id });
    expect((await b.invoke<MeetingAudio>('get_meeting_audio', { id: demo!.meeting_id })).state).toBe('off');
  });
});
