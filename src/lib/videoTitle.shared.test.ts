// The cases the core's Rust copy of the title parser reads too
// (src-tauri/src/notify/title.rs, for the "minutes left" notification), so
// the two never drift apart.
import { describe, expect, it } from 'vitest';
import cases from '../../src-tauri/fixtures/video-titles.json';
import { episodeShort, parseTitle } from './videoTitle.js';

describe('titles shared with the core', () => {
  it.each(cases)('$file reads as $name', ({ file, name }) => {
    const t = parseTitle(file);
    const short = episodeShort(t);
    expect(short === undefined ? t.title : `${t.title} ${short}`).toBe(name);
  });
});
