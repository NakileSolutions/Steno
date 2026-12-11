// Detailed notice for meeting participants (#1009): longer than the consent message copied into the
// call's chat, meant for a meeting invitation. It says what Sténo does with their words, how long
// it is kept (from the user's retention settings) and how to ask for deletion. The README's
// "Telling participants" section shows the same text: keep both in sync. Not legal advice.

import type { Settings } from './types';

type Retention = Pick<Settings['privacy'], 'audio_retention_days' | 'transcript_retention_days'>;

function fr(p: Retention): string {
  const audio =
    p.audio_retention_days > 0
      ? `L’enregistrement audio temporaire est supprimé au plus tard ${p.audio_retention_days} jour${p.audio_retention_days > 1 ? 's' : ''} après la réunion`
      : 'L’enregistrement audio temporaire est supprimé dès que la réunion est traitée';
  const transcript =
    p.transcript_retention_days == null
      ? 'La transcription et le compte rendu restent sur mon ordinateur jusqu’à ce que je les supprime.'
      : `La transcription est supprimée de mon ordinateur au bout de ${p.transcript_retention_days} jour${p.transcript_retention_days > 1 ? 's' : ''} ; le compte rendu y est conservé.`;
  return [
    'Information : transcription de cette réunion',
    '',
    'J’utilise Sténo, un assistant de réunion, pour transcrire cette réunion et en préparer le compte rendu.',
    '',
    '- La transcription se fait sur mon ordinateur : l’audio ne le quitte jamais.',
    '- Seul le texte est envoyé, et uniquement à l’assistant IA que j’ai choisi, pour rédiger le compte rendu.',
    `- ${audio}. Je ne garde l’audio d’une réunion que si je choisis de pouvoir la réécouter ; il reste alors sur mon ordinateur.`,
    `- ${transcript}`,
    '- Vous pouvez me demander de ne pas vous transcrire, ou de supprimer la transcription, le compte rendu et l’audio de cette réunion : il suffit de me le dire ou de m’écrire.',
  ].join('\n');
}

function en(p: Retention): string {
  const audio =
    p.audio_retention_days > 0
      ? `The temporary audio recording is deleted at most ${p.audio_retention_days} day${p.audio_retention_days > 1 ? 's' : ''} after the meeting`
      : 'The temporary audio recording is deleted as soon as the meeting is processed';
  const transcript =
    p.transcript_retention_days == null
      ? 'The transcript and the minutes stay on my computer until I delete them.'
      : `The transcript is deleted from my computer after ${p.transcript_retention_days} day${p.transcript_retention_days > 1 ? 's' : ''}; the minutes are kept there.`;
  return [
    'Notice: this meeting is transcribed',
    '',
    'I use Sténo, a meeting assistant, to transcribe this meeting and prepare its minutes.',
    '',
    '- Transcription runs on my computer: the audio never leaves it.',
    '- Only text is sent, and only to the AI assistant I chose, to write the minutes.',
    `- ${audio}. I keep a meeting’s audio only if I choose to be able to play it back; it then stays on my computer.`,
    `- ${transcript}`,
    '- You can ask me not to transcribe you, or to delete this meeting’s transcript, minutes and audio: just tell me or write to me.',
  ].join('\n');
}

/** Detailed participant notice in French (`fr`) or English (`en`), with the user's retention settings. */
export function participantNotice(lang: 'fr' | 'en', privacy: Retention): string {
  return lang === 'en' ? en(privacy) : fr(privacy);
}
