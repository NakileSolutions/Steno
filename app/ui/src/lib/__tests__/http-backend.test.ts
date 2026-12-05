import { afterEach, describe, expect, it, vi } from 'vitest';
import { httpBackend, httpErrorMessage, httpToken } from '../api';
import { ApiError, PASSWORD_REQUIRED, apiError, errorCode } from '../errors';

afterEach(() => vi.unstubAllGlobals());

describe('httpErrorMessage', () => {
  it('lit {"error": "…"}', () => {
    expect(httpErrorMessage(400, '{"error":"Réunion introuvable."}')).toBe('Réunion introuvable.');
  });
  it('replie sur le texte brut ou le statut', () => {
    expect(httpErrorMessage(500, 'boum')).toBe('boum');
    expect(httpErrorMessage(502, '')).toBe('Erreur 502 du serveur Sténo.');
  });
});

describe('httpToken', () => {
  it('lit ?token= une fois, le retire de l’adresse et le garde pour la session', () => {
    history.replaceState(null, '', '/?backend=http&token=jeton-0123#/meetings');
    expect(httpToken()).toBe('jeton-0123');
    expect(location.search).toBe('?backend=http');
    expect(location.hash).toBe('#/meetings');
    expect(httpToken()).toBe('jeton-0123');
    sessionStorage.clear();
    expect(httpToken()).toBe('');
    history.replaceState(null, '', '/');
  });
});

describe('httpBackend', () => {
  it('poste les arguments en JSON sur /api/invoke/<commande>', async () => {
    const fetch = vi.fn(async () => new Response('{"id":"m1"}', { status: 200 }));
    vi.stubGlobal('fetch', fetch);
    const b = httpBackend();
    await expect(b.invoke('get_meeting', { id: 'm1' })).resolves.toEqual({ id: 'm1' });
    expect(fetch).toHaveBeenCalledWith('/api/invoke/get_meeting', expect.objectContaining({
      method: 'POST',
      body: '{"id":"m1"}',
      headers: { 'Content-Type': 'application/json' },
    }));
  });

  it('envoie le jeton de `steno serve` en en-tête, et dans l’URL du flux SSE', async () => {
    const fetch = vi.fn(async () => new Response('null', { status: 200 }));
    vi.stubGlobal('fetch', fetch);
    const urls: string[] = [];
    vi.stubGlobal('EventSource', class {
      constructor(url: string) {
        urls.push(url);
      }
      addEventListener() {}
    });
    const b = httpBackend('', 'jeton-0123');
    await b.invoke('live_state');
    expect((fetch.mock.calls[0] as unknown as [string, RequestInit])[1].headers).toEqual({
      'Content-Type': 'application/json',
      'X-Steno-Token': 'jeton-0123',
    });
    await b.listen('steno://live', () => {});
    expect(urls).toEqual(['/api/events?token=jeton-0123']);
  });

  it('envoie {} sans arguments et accepte null', async () => {
    const fetch = vi.fn(async () => new Response('null', { status: 200 }));
    vi.stubGlobal('fetch', fetch);
    await expect(httpBackend().invoke('stop_meeting')).resolves.toBeNull();
    expect((fetch.mock.calls[0] as unknown as [string, RequestInit])[1].body).toBe('{}');
  });

  it('lève Error(message) en cas d’échec', async () => {
    vi.stubGlobal('fetch', vi.fn(async () => new Response('{"error":"Aucune réunion en cours."}', { status: 400 })));
    await expect(httpBackend().invoke('stop_meeting')).rejects.toThrow('Aucune réunion en cours.');
    await expect(httpBackend().invoke('stop_meeting')).rejects.toMatchObject({ code: null });
  });

  it('keeps the code of a failure the interface tells apart', async () => {
    const body = '{"error":"Ce fichier Sténo est protégé par un mot de passe.","code":"password_required"}';
    vi.stubGlobal('fetch', vi.fn(async () => new Response(body, { status: 422 })));
    const err = await httpBackend().invoke('inspect_meeting_file', { data: 'U1RFTk9FTkM=' }).catch((e: unknown) => e);
    expect(err).toBeInstanceOf(ApiError);
    expect(errorCode(err)).toBe(PASSWORD_REQUIRED);
    expect((err as Error).message).toBe('Ce fichier Sténo est protégé par un mot de passe.');
  });

  it('pick_folder renvoie null sans appeler le serveur', async () => {
    const fetch = vi.fn();
    vi.stubGlobal('fetch', fetch);
    await expect(httpBackend().invoke('pick_folder')).resolves.toBeNull();
    expect(fetch).not.toHaveBeenCalled();
  });

  it('ouvre une seule EventSource et distribue par nom d’événement', async () => {
    const sources: FakeES[] = [];
    class FakeES {
      url: string;
      handlers = new Map<string, ((e: MessageEvent) => void)[]>();
      constructor(url: string) {
        this.url = url;
        sources.push(this);
      }
      addEventListener(name: string, fn: (e: MessageEvent) => void) {
        this.handlers.set(name, [...(this.handlers.get(name) ?? []), fn]);
      }
      fire(name: string, data: string) {
        this.handlers.get(name)?.forEach((fn) => fn(new MessageEvent(name, { data })));
      }
    }
    vi.stubGlobal('EventSource', FakeES);
    const b = httpBackend();
    const live = vi.fn();
    const meetings = vi.fn();
    const un = await b.listen('steno://live', live);
    await b.listen('steno://meetings', meetings);
    expect(sources).toHaveLength(1);
    expect(sources[0].url).toBe('/api/events');
    sources[0].fire('steno://live', '{"state":"listening"}');
    sources[0].fire('steno://meetings', 'null');
    expect(live).toHaveBeenCalledWith({ state: 'listening' });
    expect(meetings).toHaveBeenCalledWith(null);
    un();
    sources[0].fire('steno://live', '{"state":"idle"}');
    expect(live).toHaveBeenCalledTimes(1);
  });

  describe('event stream reconnection', () => {
    class FakeES {
      static last: FakeES;
      handlers = new Map<string, ((e: Event) => void)[]>();
      constructor() {
        FakeES.last = this;
      }
      addEventListener(name: string, fn: (e: Event) => void) {
        this.handlers.set(name, [...(this.handlers.get(name) ?? []), fn]);
      }
      fire(name: string) {
        this.handlers.get(name)?.forEach((fn) => fn(new Event(name)));
      }
    }
    const STATE: Record<string, unknown> = {
      live_state: { state: 'listening' },
      get_settings: { language: 'fr' },
      get_update_status: { state: 'idle' },
    };
    function setup() {
      const fetch = vi.fn(async (url: string) => {
        const cmd = url.split('/').pop() ?? '';
        return new Response(JSON.stringify(STATE[cmd] ?? null), { status: 200 });
      });
      vi.stubGlobal('fetch', fetch);
      vi.stubGlobal('EventSource', FakeES);
      const commands = () => fetch.mock.calls.map(([url]) => String(url).split('/').pop());
      return { fetch, commands };
    }
    const flush = () => new Promise((r) => setTimeout(r, 0));

    it('does not reload anything on the first connection', async () => {
      const { fetch } = setup();
      const b = httpBackend();
      const live = vi.fn();
      const meetings = vi.fn();
      const reconnected = vi.fn();
      await b.listen('steno://live', live);
      await b.listen('steno://meetings', meetings);
      b.onReconnect?.(reconnected);
      FakeES.last.fire('open');
      await flush();
      expect(fetch).not.toHaveBeenCalled();
      expect(live).not.toHaveBeenCalled();
      expect(meetings).not.toHaveBeenCalled();
      expect(reconnected).not.toHaveBeenCalled();
    });

    it('refreshes each state event that has a listener, once per reconnection', async () => {
      const { commands } = setup();
      const b = httpBackend();
      const live = vi.fn();
      const settings = vi.fn();
      const update = vi.fn();
      const meetings = vi.fn();
      const reconnected = vi.fn();
      await b.listen('steno://live', live);
      await b.listen('steno://settings', settings);
      await b.listen('steno://update', update);
      await b.listen('steno://meetings', meetings);
      b.onReconnect?.(reconnected);
      FakeES.last.fire('open');
      // The browser retries: one `error` per failed attempt, then `open` once it is back.
      FakeES.last.fire('error');
      FakeES.last.fire('error');
      FakeES.last.fire('open');
      await flush();
      expect(commands().sort()).toEqual(['get_settings', 'get_update_status', 'live_state']);
      expect(live).toHaveBeenCalledExactlyOnceWith({ state: 'listening' });
      expect(settings).toHaveBeenCalledExactlyOnceWith({ language: 'fr' });
      expect(update).toHaveBeenCalledExactlyOnceWith({ state: 'idle' });
      expect(meetings).toHaveBeenCalledExactlyOnceWith(null);
      expect(reconnected).toHaveBeenCalledOnce();

      // A second drop resynchronises again.
      FakeES.last.fire('error');
      FakeES.last.fire('open');
      await flush();
      expect(live).toHaveBeenCalledTimes(2);
      expect(reconnected).toHaveBeenCalledTimes(2);
    });

    it('only reads the state that someone listens to, and stops calling a removed hook', async () => {
      const { commands } = setup();
      const b = httpBackend();
      const live = vi.fn();
      const reconnected = vi.fn();
      const unLive = await b.listen('steno://live', live);
      const unSettings = await b.listen('steno://settings', vi.fn());
      unSettings();
      const off = b.onReconnect?.(reconnected);
      off?.();
      FakeES.last.fire('error');
      FakeES.last.fire('open');
      await flush();
      expect(commands()).toEqual(['live_state']);
      expect(live).toHaveBeenCalledOnce();
      expect(reconnected).not.toHaveBeenCalled();
      unLive();
    });
  });
});

describe('apiError', () => {
  it('reads the failures of every backend: a string, an Error, or { message, code } (Tauri)', () => {
    expect(apiError('Réunion introuvable.')).toMatchObject({ message: 'Réunion introuvable.', code: null });
    expect(apiError(new Error('boum'))).toMatchObject({ message: 'boum', code: null });
    const tauri = apiError({ message: 'Ce fichier Sténo est protégé par un mot de passe.', code: 'password_required' });
    expect([tauri.message, errorCode(tauri)]).toEqual(['Ce fichier Sténo est protégé par un mot de passe.', PASSWORD_REQUIRED]);
    expect(errorCode(apiError({ message: 'Commande refusée.', code: null }))).toBeNull();
    expect(errorCode(new Error('sans code'))).toBeNull();
  });
});
