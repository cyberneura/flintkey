import { describe, expect, it } from 'vitest';
import { afterKeyword, completion, hint, missing, type Param } from './params';

const repo: Param = { name: 'repo', required: true };
const path: Param = { name: 'path', required: false };

describe('afterKeyword', () => {
  it.each([
    ['github', ''],
    ['GitHub flint', ' flint'],
    ['  gh x', ' x'],
    ['github  ', '  '],
    ['githubx', null],
    ['git', null],
    ['', null],
  ])('%j gives %j', (input, expected) => {
    // Act
    const rest = afterKeyword(['gh', 'github'], input);

    // Assert
    expect(rest).toBe(expected);
  });

  it('prefers the longest keyword and counts characters, not bytes', () => {
    // Act / Assert
    expect(afterKeyword(['git', 'git log'], 'git log main')).toBe(' main');
    expect(afterKeyword(['検索'], '検索 猫')).toBe(' 猫');
    expect(afterKeyword(['検索'], '検索猫')).toBeNull();
  });
});

describe('hint', () => {
  it.each([
    ['github', ' <repo> [path]'],
    ['github ', '<repo> [path]'],
    ['github fl', ' [path]'],
    ['github flint ', '[path]'],
    ['github flint src', ''],
    ['github flint src more', ''],
    ['git', ''],
  ])('%j shows %j', (input, expected) => {
    // Act
    const text = hint(['github'], [repo, path], input);

    // Assert
    expect(text).toBe(expected);
  });

  it('is empty for a command without parameters', () => {
    // Act / Assert
    expect(hint(['github'], [], 'github')).toBe('');
  });
});

describe('completion', () => {
  it.each([
    ['git', 'github '],
    ['github', 'github '],
    ['github ', 'github '],
    ['github flint', null],
  ])('%j with a required value becomes %j', (input, expected) => {
    // Act
    const next = completion(['github', 'gh'], [repo, path], input);

    // Assert
    expect(next).toBe(expected);
  });

  it('lets a command with only optional values run as typed', () => {
    // Act / Assert
    expect(completion(['github'], [path], 'git')).toBeNull();
    expect(completion(['github'], [], 'git')).toBeNull();
  });
});

describe('missing', () => {
  it('lists the required parameters without a value', () => {
    // Arrange
    const params = [repo, { name: 'branch', required: true }, path];

    // Act / Assert
    expect(missing(['github'], params, 'git').map((param) => param.name)).toEqual(['repo', 'branch']);
    expect(missing(['github'], params, 'github flint').map((param) => param.name)).toEqual(['branch']);
    expect(missing(['github'], params, 'github flint main')).toEqual([]);
  });
});
