/** A value a command takes after its keyword. */
export interface Param {
  name: string;
  required: boolean;
}

const WHITESPACE = /\s/u;

/**
 * The text after one of `keywords` when `input` starts with it followed by whitespace, or is it; `null` otherwise.
 * Ignores case, and the longest keyword that fits wins. The same rule as `params::after_keyword` in the core, except
 * that the text is returned untrimmed, so a trailing space can be seen.
 */
export function afterKeyword(keywords: string[], input: string): string | null {
  const typed = Array.from(input.trimStart());
  let best: { length: number; rest: string } | null = null;
  for (const keyword of keywords) {
    const length = Array.from(keyword).length;
    const head = typed.slice(0, length).join('');
    const next = typed[length];
    const fits =
      typed.length >= length &&
      head.toLowerCase() === keyword.toLowerCase() &&
      (next === undefined || WHITESPACE.test(next));
    if (fits && (best === null || length > best.length)) {
      best = { length, rest: typed.slice(length).join('') };
    }
  }
  return best?.rest ?? null;
}

/** How many values have been started: words separated by whitespace, the last parameter taking the rest. */
function started(params: Param[], rest: string): number {
  const trimmed = rest.trim();
  return trimmed === '' ? 0 : Math.min(trimmed.split(/\s+/u).length, params.length);
}

export function usage(param: Param): string {
  return param.required ? `<${param.name}>` : `[${param.name}]`;
}

/**
 * The faint text shown after what was typed: the parameters still to type (`github` → ` <repo>`). Empty when the
 * input is not this command's keyword, or every value has been started.
 */
export function hint(keywords: string[], params: Param[], input: string): string {
  const rest = afterKeyword(keywords, input);
  if (rest === null || params.length === 0) {
    return '';
  }
  const left = params.slice(started(params, rest));
  if (left.length === 0) {
    return '';
  }
  const text = left.map(usage).join(' ');
  return input === '' || WHITESPACE.test(input.at(-1) ?? '') ? text : ` ${text}`;
}

/** The required parameters that have no value in `input` yet. All of them when the keyword is not typed. */
export function missing(keywords: string[], params: Param[], input: string): Param[] {
  const rest = afterKeyword(keywords, input);
  const typed = rest === null ? 0 : started(params, rest);
  return params.slice(typed).filter((param) => param.required);
}

/**
 * What Enter should do instead of running when a required value is missing: the input to show (the keyword and a
 * space, ready for the value). `null` when the command can run as typed.
 */
export function completion(keywords: string[], params: Param[], input: string): string | null {
  if (missing(keywords, params, input).length === 0 || keywords.length === 0) {
    return null;
  }
  const rest = afterKeyword(keywords, input);
  if (rest === null) {
    return `${keywords[0]} `;
  }
  return WHITESPACE.test(input.at(-1) ?? '') ? input : `${input} `;
}
