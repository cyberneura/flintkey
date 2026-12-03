import { describe, expect, it } from 'vitest';
import { newCommandFields } from './newCommand';

describe('newCommandFields', () => {
  it('takes what was typed as the title', () => {
    expect(newCommandFields('  Team Wiki ')).toEqual({ title: 'Team Wiki' });
  });

  it('takes a web address as the URL to open', () => {
    expect(newCommandFields('https://example.com/wiki?page=1')).toEqual({
      kind: 'url',
      url: 'https://example.com/wiki?page=1',
    });
    expect(newCommandFields('HTTP://example.com')).toEqual({ kind: 'url', url: 'HTTP://example.com' });
  });

  it('keeps a title that only mentions an address as a title', () => {
    expect(newCommandFields('Wiki https://example.com')).toEqual({ title: 'Wiki https://example.com' });
    expect(newCommandFields('https://')).toEqual({ title: 'https://' });
  });

  it('fills in nothing when nothing was typed', () => {
    expect(newCommandFields('  ')).toEqual({});
  });
});
