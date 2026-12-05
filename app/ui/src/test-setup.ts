// Vitest: the tests are written against the French interface (the source language), whereas
// jsdom reports an English system (`navigator.language = 'en-US'`), which the interface now
// follows until the settings arrive. Tests about another language set it themselves.
import { setLang } from './lib/i18n.svelte';

setLang('fr');
