// Three-way merge of an edited copy with a value changed elsewhere meanwhile (Settings screen:
// settings imported or saved by another window while the user edits them, #471).

const same = (a: unknown, b: unknown) => JSON.stringify(a) === JSON.stringify(b);
const isObject = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v);

/**
 * Merges `ours` (`base` edited by the user) with `theirs` (`base` changed elsewhere), field by
 * field: a field the user did not change takes the outside value, a field the user changed
 * keeps the user's value. Arrays are single values (a list is never merged item by item).
 * `conflicts`: dotted paths of the fields changed differently on both sides, where the user's
 * value was kept. Keys come in `theirs`'s order, so a merge without edits serializes like `theirs`.
 */
export function mergeEdits<T>(base: T, ours: T, theirs: T): { value: T; conflicts: string[] } {
  const conflicts: string[] = [];
  const merge = (b: unknown, o: unknown, t: unknown, path: string): unknown => {
    if (same(o, b) || same(o, t)) return t;
    if (same(t, b)) return o;
    if (isObject(b) && isObject(o) && isObject(t)) {
      const out: Record<string, unknown> = {};
      for (const k of new Set([...Object.keys(t), ...Object.keys(o)])) {
        const v = merge(b[k], o[k], t[k], path ? `${path}.${k}` : k);
        if (v !== undefined) out[k] = v;
      }
      return out;
    }
    conflicts.push(path);
    return o;
  };
  return { value: merge(base, ours, theirs, '') as T, conflicts };
}
