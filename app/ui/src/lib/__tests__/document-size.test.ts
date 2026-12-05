import fs from 'node:fs';
import path from 'node:path';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { setLang } from '../i18n.svelte';

// The browser has no Tauri and no `?backend=http`: `api.ts` takes the fake backend, replaced
// here by a spy to see whether anything is sent.
const backend = vi.hoisted(() => ({ invoke: vi.fn() }));
vi.mock('../mock', () => ({
  createMockBackend: () => ({
    invoke: backend.invoke,
    listen: async () => () => {},
    openMain: async () => {},
    hideCurrent: async () => {},
    openExternal: async () => {},
  }),
}));

import { MAX_DOCUMENT_BYTES, api } from '../api';

/** A document of `size` bytes whose content is never read unless one of the spies says so. */
function upload(name: string, size: number) {
  const file = new File(['%PDF-1.7 synthetic'], name, { type: 'application/pdf' });
  Object.defineProperty(file, 'size', { value: size });
  const reads = {
    arrayBuffer: vi.spyOn(file, 'arrayBuffer'),
    text: vi.spyOn(file, 'text'),
    slice: vi.spyOn(file, 'slice'),
  };
  return { file, reads };
}

beforeEach(() => {
  backend.invoke.mockReset();
  backend.invoke.mockResolvedValue({ id: 1 });
});
afterEach(() => {
  setLang('fr');
  vi.restoreAllMocks();
});

describe('documents over the size limit', () => {
  it('a meeting document over the limit is refused before it is read or sent', async () => {
    const readAsDataURL = vi.spyOn(FileReader.prototype, 'readAsDataURL');
    const readAsArrayBuffer = vi.spyOn(FileReader.prototype, 'readAsArrayBuffer');
    const { file, reads } = upload('demo-capture.pdf', MAX_DOCUMENT_BYTES + 1);
    await expect(api.addContextFile('m1', file)).rejects.toThrow('« demo-capture.pdf » dépasse 20 Mo');
    for (const spy of [...Object.values(reads), readAsDataURL, readAsArrayBuffer]) expect(spy).not.toHaveBeenCalled();
    expect(backend.invoke).not.toHaveBeenCalled();
  });

  it('a project document over the limit is refused before it is read or sent, in English too', async () => {
    setLang('en');
    const { file, reads } = upload('archive-nova.docx', 400 * 1024 * 1024);
    await expect(api.addProjectFile(7, file)).rejects.toThrow('“archive-nova.docx” exceeds 20 MB');
    for (const spy of Object.values(reads)) expect(spy).not.toHaveBeenCalled();
    expect(backend.invoke).not.toHaveBeenCalled();
  });

  it('a document of exactly the limit is still sent: the core decides', async () => {
    const meeting = upload('plan.pdf', MAX_DOCUMENT_BYTES);
    await api.addContextFile('m1', meeting.file);
    expect(backend.invoke).toHaveBeenCalledWith('add_context_file', expect.objectContaining({ id: 'm1', name: 'plan.pdf' }));
    const project = upload('plan.pdf', MAX_DOCUMENT_BYTES);
    await api.addProjectFile(7, project.file);
    expect(backend.invoke).toHaveBeenCalledWith('add_project_file', expect.objectContaining({ id: 7, name: 'plan.pdf' }));
  });

  it('uses the core’s limit and wording (context::MAX_FILE_BYTES)', () => {
    const root = path.resolve(__dirname, '../../../../..');
    const rs = fs.readFileSync(path.join(root, 'crates/steno-core/src/context/mod.rs'), 'utf8');
    const m = rs.match(/pub const MAX_FILE_BYTES: usize = ([\d_ *]+);/);
    expect(m, 'MAX_FILE_BYTES in context/mod.rs').not.toBeNull();
    const core = m![1].split('*').reduce((n, f) => n * Number(f.trim().replaceAll('_', '')), 1);
    expect(MAX_DOCUMENT_BYTES).toBe(core);
    // The same refusal as the core's, in both languages.
    expect(rs).toContain('bail!("« {name} » dépasse {} Mo", MAX_FILE_BYTES / 1024 / 1024)');
    const messages = fs.readFileSync(path.join(root, 'crates/steno-core/src/i18n_messages.rs'), 'utf8');
    expect(messages).toContain('("« {} » dépasse {} Mo", "“{}” exceeds {} MB")');
  });
});
