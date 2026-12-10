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
 * `fixtures/api/samples.json` (written by `crates/steno-core/tests/api_samples.rs`) as a module:
 * each sample is an object literal of the type of `types.ts` it is keyed by, so a missing field,
 * an extra one, an unexpected `null` and an unknown value are all type errors.
 */
function compile(samples: Record<string, unknown[]>) {
  const lib = path.join(root, 'app/ui/src/lib');
  // In memory only. TypeScript names files with `/` on every system: a Windows path with `\` would
  // never match the names the compiler host is asked for.
  const file = path.join(lib, '__api_samples__.ts').replaceAll(path.sep, '/');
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
  return { program: ts.createProgram([file], options, host), file, names };
}

function typeErrors(samples: Record<string, unknown[]>): string[] {
  const { program, file, names } = compile(samples);
  return ts.getPreEmitDiagnostics(program).map((d) => {
    const message = ts.flattenDiagnosticMessageText(d.messageText, ' ');
    if (d.file?.fileName !== file) return message;
    const { line } = d.file.getLineAndCharacterOfPosition(d.start!);
    return `${names[line - 1] ?? 'import'}: ${message}`;
  });
}

/** Exported types of `types.ts` without a sample, and why. */
const NOT_SAMPLED: Record<string, string> = {
  RequestStatus: 'a plain string in the core, with no type to list its values from',
  EventName: '`keyof EventMap`: every event is sampled',
  EventMap: 'sampled event by event',
};

/**
 * What the samples never show of the properties declared in `types.ts`: one no sample sends (stale,
 * or a sample is missing), and a `| null` one that is never `null` nor left out (the empty shape
 * was not checked, or the core cannot send it).
 */
function unseen(samples: Record<string, unknown[]>) {
  const { program, file } = compile(samples);
  const checker = program.getTypeChecker();
  const sent = new Set<ts.Declaration>();
  const empty = new Set<ts.Declaration>();

  const walk = (value: unknown, type: ts.Type): void => {
    if (Array.isArray(value)) {
      const item = checker.getNonNullableType(type).getNumberIndexType();
      if (item) value.forEach((v) => walk(v, item));
      return;
    }
    if (value === null || typeof value !== 'object') return;
    // In a union, the members that have every key of the value.
    const members = type.isUnion() ? type.types : [type];
    for (const member of members) {
      const properties = checker.getPropertiesOfType(member);
      if (members.length > 1 && !Object.keys(value).every((k) => properties.some((p) => p.name === k))) continue;
      for (const property of properties) {
        const declaration = property.declarations?.[0];
        const v = (value as Record<string, unknown>)[property.name];
        if (declaration) (v === undefined || v === null ? empty : sent).add(declaration);
        if (v !== undefined && v !== null) walk(v, checker.getTypeOfSymbol(property));
      }
    }
  };
  const module = program.getSourceFile(file)!;
  const values = Object.values(samples).flat();
  module.statements.filter(ts.isVariableStatement).forEach((statement, i) => {
    walk(values[i], checker.getTypeAtLocation(statement.declarationList.declarations[0].name));
  });

  const neverSent: string[] = [];
  const neverEmpty: string[] = [];
  const types = program.getSourceFile(path.join(path.dirname(file), 'types.ts'))!;
  const visit = (node: ts.Node, owner: string) => {
    if (ts.isTypeAliasDeclaration(node)) owner = node.name.text;
    if (ts.isPropertySignature(node)) {
      const name = `${owner}.${node.name.getText()}`;
      if (!(owner in NOT_SAMPLED)) {
        if (!sent.has(node)) neverSent.push(name);
        const nullable = node.type && ts.isUnionTypeNode(node.type) && node.type.types.some((t) => t.getText() === 'null');
        if (nullable && !empty.has(node)) neverEmpty.push(name);
      }
      owner = name;
    }
    node.forEachChild((child) => visit(child, owner));
  };
  visit(types, '');
  return { neverSent, neverEmpty };
}

/** The names `types.ts` exports. */
function exportedTypes(): string[] {
  return nodes('app/ui/src/lib/types.ts').flatMap((n) => (ts.isTypeAliasDeclaration(n) ? [n.name.text] : []));
}

/** The events of `EventMap`. */
function events(): string[] {
  const map = nodes('app/ui/src/lib/types.ts').find(
    (n): n is ts.TypeAliasDeclaration => ts.isTypeAliasDeclaration(n) && n.name.text === 'EventMap',
  );
  if (!map || !ts.isTypeLiteralNode(map.type)) throw new Error('`EventMap` not found in types.ts');
  return map.type.members.map((m) => (m.name as ts.StringLiteral).text);
}

describe('types', () => {
  const samples = JSON.parse(read('fixtures/api/samples.json')) as Record<string, unknown[]>;

  it('every type and every event of types.ts has a sample', () => {
    const sampled = new Set(Object.keys(samples).map((key) => key.match(/^\w+/)![0]));
    expect(exportedTypes().filter((t) => !sampled.has(t) && !(t in NOT_SAMPLED))).toEqual([]);
    expect(events().filter((e) => !(`EventMap['${e}']` in samples))).toEqual([]);
  });

  it('the samples show every property of types.ts, and every `null` it allows', () => {
    expect(unseen(samples)).toEqual({ neverSent: [], neverEmpty: [] });
  }, 30_000);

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
