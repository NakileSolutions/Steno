// @vitest-environment node
// The interface against the core: the command names and the shapes the core serializes. Most
// Playwright tests run on the fake backend, so nothing else notices a command or a field renamed
// in Rust before the real app breaks.
import fs from 'node:fs';
import path from 'node:path';
import ts from 'typescript';
import { describe, expect, it } from 'vitest';

const root = path.resolve(__dirname, '../../../../..');
const read = (file: string) => fs.readFileSync(path.join(root, file), 'utf8');

/** `COMMANDS` of `crates/steno-core/src/api.rs` (tested there against the contract and Tauri). */
function coreCommands(): string[] {
  const list = read('crates/steno-core/src/api.rs').match(/pub const COMMANDS: &\[&str\] = &\[([\s\S]*?)\n\];/);
  expect(list, 'COMMANDS in api.rs').not.toBeNull();
  const code = list![1].replace(/\/\/.*$/gm, '');
  return [...code.matchAll(/"([a-z_]+)"/g)].map((m) => m[1]);
}

function nodes(file: string): ts.Node[] {
  const all: ts.Node[] = [];
  const visit = (n: ts.Node) => {
    all.push(n);
    n.forEachChild(visit);
  };
  visit(ts.createSourceFile(file, read(file), ts.ScriptTarget.Latest, true));
  return all;
}

/** Command names written at the interface's call sites: `call('…')` and `invoke('…')`. */
function invoked(file: string): string[] {
  return nodes(file).flatMap((n) => {
    if (!ts.isCallExpression(n)) return [];
    const callee = ts.isPropertyAccessExpression(n.expression) ? n.expression.name.text : n.expression.getText();
    const first = n.arguments[0];
    return (callee === 'call' || callee === 'invoke') && first && ts.isStringLiteral(first) ? [first.text] : [];
  });
}

/** Keys of the fake backend's `handlers` object. */
function mockHandlers(): string[] {
  const handlers = nodes('app/ui/src/lib/mock.ts').find(
    (n): n is ts.VariableDeclaration => ts.isVariableDeclaration(n) && n.name.getText() === 'handlers',
  );
  const literal = handlers?.initializer;
  if (!literal || !ts.isObjectLiteralExpression(literal)) throw new Error('`handlers` not found in mock.ts');
  return literal.properties.map((p) => p.name!.getText());
}

/** Commands only the desktop app has a use for: the fake backend never receives them. */
const APP_ONLY = [
  'log_ui_error', // `main.ts`, under Tauri only
  'open_main', // `openMain` of each backend, under Tauri only
];

const missing = (from: string[], list: string[]) => from.filter((c) => !list.includes(c)).sort();

describe('commands', () => {
  const core = coreCommands();

  it('the interface calls every command of the core, and no other', () => {
    const ui = [...invoked('app/ui/src/lib/api.ts'), ...invoked('app/ui/src/main.ts')];
    expect({ neverCalled: missing(core, ui), unknownToTheCore: missing(ui, core) }).toEqual({
      neverCalled: [],
      unknownToTheCore: [],
    });
  });

  it('the fake backend answers every command of the core, and no other', () => {
    const mock = mockHandlers();
    expect({ withoutHandler: missing(core, [...mock, ...APP_ONLY]), unknownToTheCore: missing(mock, core) }).toEqual({
      withoutHandler: [],
      unknownToTheCore: [],
    });
  });
});

/**
 * Type errors of `fixtures/api/samples.json` (written by `crates/steno-core/tests/api_samples.rs`)
 * against `types.ts`: each sample is compiled as an object literal of the type it is named after,
 * so a missing field, an extra one, an unexpected `null` and an unknown value are all errors.
 */
function typeErrors(samples: Record<string, unknown[]>): string[] {
  const lib = path.join(root, 'app/ui/src/lib');
  const file = path.join(lib, '__api_samples__.ts'); // in memory only
  const names: string[] = [];
  const lines = [`import type * as T from './types';`];
  for (const [type, values] of Object.entries(samples)) {
    values.forEach((value, i) => {
      // One line per sample, so that a diagnostic's line names it.
      names.push(`${type}[${i}]`);
      lines.push(`export const s${names.length}: T.${type} = ${JSON.stringify(value)};`);
    });
  }
  const options: ts.CompilerOptions = {
    strict: true,
    noEmit: true,
    target: ts.ScriptTarget.ES2022,
    module: ts.ModuleKind.ESNext,
    moduleResolution: ts.ModuleResolutionKind.Bundler,
    types: [],
  };
  const host = ts.createCompilerHost(options);
  const { fileExists, getSourceFile } = host;
  host.fileExists = (f) => f === file || fileExists.call(host, f);
  host.getSourceFile = (f, version, ...rest) =>
    f === file ? ts.createSourceFile(f, lines.join('\n'), version, true) : getSourceFile.call(host, f, version, ...rest);
  const program = ts.createProgram([file], options, host);
  return ts.getPreEmitDiagnostics(program).map((d) => {
    const message = ts.flattenDiagnosticMessageText(d.messageText, ' ');
    if (d.file?.fileName !== file) return message;
    const { line } = d.file.getLineAndCharacterOfPosition(d.start!);
    return `${names[line - 1] ?? 'import'}: ${message}`;
  });
}

describe('types', () => {
  const samples = JSON.parse(read('fixtures/api/samples.json')) as Record<string, unknown[]>;

  it('what the core serializes fits the types of types.ts', () => {
    expect(typeErrors(samples)).toEqual([]);
  }, 30_000);

  it('a field renamed, newly null or unknown in a sample is reported', () => {
    const [meeting] = samples.Meeting as Record<string, unknown>[];
    const { started_at, ...rest } = meeting;
    const errors = typeErrors({
      Meeting: [{ ...rest, begins_at: started_at }, { ...meeting, confidential: null }, { ...meeting, status: 'archived' }],
    });
    expect(errors.map((e) => e.split(':')[0])).toEqual(['Meeting[0]', 'Meeting[1]', 'Meeting[2]']);
  }, 30_000);
});
