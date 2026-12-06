import { describe, expect, it } from 'vitest';
import { notebookFor, scriptOf, scriptOfLanguage, writesScript } from './script.js';

const english = { id: 'nb1', targetLang: 'en' };
const persian = { id: 'nb2', targetLang: 'fa' };
const french = { id: 'nb3', targetLang: 'fr' };

describe('the writing system of a selection', () => {
  it('names the ones that matter', () => {
    expect(scriptOf('ambitious')).toBe('latin');
    expect(scriptOf('جاه‌طلب')).toBe('arabic');
    expect(scriptOf('野心的な')).toBe('kana');
    expect(scriptOf('123')).toBe('unknown');
  });

  it('treats a language it has not heard of as Latin, so it never cries wolf', () => {
    expect(scriptOfLanguage('en')).toBe('latin');
    expect(scriptOfLanguage('fa-IR')).toBe('arabic');
    expect(scriptOfLanguage('xx')).toBe('latin');
  });
});

describe('where a selected word goes', () => {
  it('leaves the learner’s own choice alone when the word could be in it', () => {
    expect(notebookFor('ambitious', english, [english, persian])).toEqual({
      notebook: english,
      moved: false,
    });
  });

  it('moves a word its notebook could not possibly hold', () => {
    // An English notebook cannot hold a Persian word, and filing it there
    // silently is how somebody loses it.
    expect(notebookFor('جاه‌طلب', english, [english, persian])).toEqual({ notebook: persian, moved: true });
  });

  it('answers nothing when no notebook takes that script', () => {
    expect(notebookFor('野心的な', english, [english, french])).toEqual({
      notebook: undefined,
      moved: false,
    });
  });

  it('does not choose between two that could both take it', () => {
    const arabic = { id: 'nb4', targetLang: 'ar' };
    // The popup's picker and the app both do that better than a guess.
    expect(notebookFor('كتاب', english, [english, persian, arabic])).toEqual({
      notebook: english,
      moved: false,
    });
  });

  it('says nothing about digits and punctuation', () => {
    expect(notebookFor('42', english, [english, persian])).toEqual({ notebook: english, moved: false });
  });
});

// Learner feedback, 5 Dec 2026: a Japanese word written in kanji alone was
// refused with "You have no notebook for this language".
describe('Japanese written in kanji alone', () => {
  const japanese = { id: 'ja', targetLang: 'ja' };
  const chinese = { id: 'zh', targetLang: 'zh' };

  it('is a script Japanese writes, and kana is not one Chinese writes', () => {
    expect(writesScript('ja', 'han')).toBe(true);
    expect(writesScript('ja-JP', 'kana')).toBe(true);
    expect(writesScript('zh', 'kana')).toBe(false);
  });

  it('stays in the Japanese notebook', () => {
    expect(notebookFor('一蓮托生', japanese, [japanese, english])).toEqual({
      notebook: japanese,
      moved: false,
    });
  });

  it('moves to the Japanese notebook from an English one', () => {
    expect(notebookFor('勉強', english, [english, japanese])).toEqual({ notebook: japanese, moved: true });
  });

  it('is not moved when a Chinese notebook could take it too', () => {
    expect(notebookFor('学生', english, [english, japanese, chinese])).toEqual({
      notebook: english,
      moved: false,
    });
    expect(notebookFor('学生', chinese, [japanese, chinese])).toEqual({ notebook: chinese, moved: false });
  });
});

describe('Chinese and Japanese text against the learner’s notebooks', () => {
  const japanese = { id: 'ja', targetLang: 'ja' };
  const chinese = { id: 'zh', targetLang: 'zh' };
  const han = { kanjiOnly: '勉強', simplified: '学习', traditional: '學習' } as const;
  const kana = { mixed: '食べる', hiragana: 'ありがとう', katakana: 'カタカナ' } as const;

  for (const [name, text] of Object.entries({ ...han, ...kana })) {
    it(`${name} ${text}: a Japanese notebook takes it, never "no notebook"`, () => {
      expect(notebookFor(text, japanese, [japanese, english])).toEqual({ notebook: japanese, moved: false });
      expect(notebookFor(text, english, [english, japanese])).toEqual({ notebook: japanese, moved: true });
    });
  }

  for (const [name, text] of Object.entries(han)) {
    it(`${name} ${text}: a Chinese notebook takes it; with both, the chosen one keeps it`, () => {
      expect(notebookFor(text, chinese, [chinese, english])).toEqual({ notebook: chinese, moved: false });
      expect(notebookFor(text, english, [english, chinese])).toEqual({ notebook: chinese, moved: true });
      expect(notebookFor(text, japanese, [chinese, japanese])).toEqual({ notebook: japanese, moved: false });
      expect(notebookFor(text, chinese, [chinese, japanese])).toEqual({ notebook: chinese, moved: false });
    });
  }

  for (const [name, text] of Object.entries(kana)) {
    it(`${name} ${text}: kana is Japanese only`, () => {
      expect(notebookFor(text, chinese, [chinese, english])).toEqual({ notebook: undefined, moved: false });
      expect(notebookFor(text, chinese, [chinese, japanese])).toEqual({ notebook: japanese, moved: true });
    });
  }
});

/** Languages written in a second script (owner, 6 Dec 2026), the same table as the app's. */
describe('a word in its language’s second script', () => {
  const SECOND: readonly (readonly [string, string, boolean])[] = [
    ['sr', 'hvala', true],
    ['kk', 'sälem', true],
    ['bs', 'хвала', false],
    ['uz', 'қалам', false],
    ['pa', 'پنجابی', false],
    ['ku', 'زۆر', false],
    ['az', 'سۆز', false],
    ['ko', '學校', false],
    ['ja', '学校', false],
  ];

  for (const [lang, word, latin] of SECOND) {
    const own = { id: lang, targetLang: lang };

    it(`${lang} ${word}: its own notebook keeps it`, () => {
      expect(notebookFor(word, own, [own])).toEqual({ notebook: own, moved: false });
    });

    it(`${lang} ${word}: from the English notebook it ${latin ? 'stays (English writes Latin)' : 'moves'}`, () => {
      expect(notebookFor(word, english, [english, own])).toEqual(
        latin ? { notebook: english, moved: false } : { notebook: own, moved: true },
      );
    });
  }

  it('keeps Kurmanji in Latin and Punjabi in Gurmukhi', () => {
    expect(scriptOfLanguage('ku')).toBe('latin');
    expect(writesScript('pa', 'gurmukhi')).toBe(true);
    expect(writesScript('fa', 'latin')).toBe(false);
  });

  it('a Persian notebook chosen keeps a Persian word, whatever else is there', () => {
    const fa = { id: 'fa', targetLang: 'fa' };
    const pa = { id: 'pa', targetLang: 'pa' };
    expect(notebookFor('گربه', fa, [fa, pa, persian])).toEqual({ notebook: fa, moved: false });
    // From English, Persian alone takes it as before when no other Arabic-script notebook is there.
    expect(notebookFor('گربه', english, [english, persian])).toEqual({ notebook: persian, moved: true });
  });
});
