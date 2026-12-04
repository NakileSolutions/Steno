import { describe, expect, it } from 'vitest';
import { parseNotch } from '../notch';

describe('parseNotch', () => {
  it('reads the width and height the app puts in the island address', () => {
    expect(parseNotch('185x32')).toEqual({ width: 185, height: 32 });
    expect(parseNotch('185.5x37')).toEqual({ width: 185.5, height: 37 });
  });

  it('gives no notch when there is none or it is malformed', () => {
    expect(parseNotch(undefined)).toBeNull();
    expect(parseNotch('')).toBeNull();
    expect(parseNotch('0x32')).toBeNull();
    expect(parseNotch('185')).toBeNull();
    expect(parseNotch('wide x tall')).toBeNull();
  });
});
