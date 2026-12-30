//! Values typed after a command's keyword (`github flintkey`), and putting them into the action.
//!
//! The action names a parameter as `{name}`. Each value is written in the way its place needs: percent-encoded in a
//! URL, quoted for the shell in `run`, as is in an app argument and in `cwd`. `${name}` is shell syntax and is left
//! alone, and so is `{word}` when no parameter has that name.

use crate::command::{Action, Os, Param, is_param_name};
use std::collections::{BTreeSet, HashMap};

/// The shell that reads `run`, which decides how a value is quoted in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shell {
    Posix,
    /// Unlike POSIX shells, fish treats `\'` and `\\` inside single quotes as escapes.
    Fish,
    PowerShell,
}

impl Shell {
    /// `run` goes to PowerShell on Windows (also in Windows Terminal), and to the login shell elsewhere (also in a
    /// terminal window, which starts that shell).
    pub fn of(os: Os, login_shell: Option<&str>) -> Shell {
        if os == Os::Windows {
            return Shell::PowerShell;
        }
        match login_shell.and_then(|shell| shell.rsplit('/').next()) {
            Some("fish") => Shell::Fish,
            _ => Shell::Posix,
        }
    }
}

/// Where in shell text a placeholder stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Quote {
    None,
    Single,
    Double,
}

/// The shells that may read `run` of a command for the OSes in `os` (empty means every OS).
fn shells_for(os: &BTreeSet<Os>) -> Vec<Shell> {
    let mut shells = Vec::new();
    if os.is_empty() || os.iter().any(|os| *os != Os::Windows) {
        shells.push(Shell::Posix);
    }
    if os.is_empty() || os.contains(&Os::Windows) {
        shells.push(Shell::PowerShell);
    }
    shells
}

/// Whether the action writes `{name}` anywhere it would be replaced, on one of the OSes in `os` (empty means every
/// OS). In `run`, an escaped placeholder (`\{name}`, or `` `{name} `` in PowerShell) is not replaced.
pub fn uses(action: &Action, name: &str, os: &BTreeSet<Os>) -> bool {
    let mut found = false;
    let mut look = |text: &str, shell: Option<Shell>| {
        fill(text, shell, |placeholder, _, _| {
            found |= placeholder == name;
            None
        });
    };
    match action {
        Action::Url { url } => look(url, None),
        Action::App { args, .. } => args.iter().for_each(|arg| look(arg, None)),
        Action::Script { run, cwd, .. } | Action::Terminal { run, cwd } => {
            for shell in shells_for(os) {
                look(run, Some(shell));
            }
            if let Some(cwd) = cwd {
                look(cwd, None);
            }
        }
    }
    found
}

/// What the shell makes of the text at a position of `run`, as far as [`warnings`] can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Context {
    /// Where [`bind`] quotes a value correctly if it sees the same quotes.
    Quoted(Quote),
    /// Where a value cannot be quoted by `bind`.
    Unquotable(&'static str),
    Comment,
}

/// Warnings about where `run` places a parameter: where [`bind`] cannot quote its value for the shell, or reads the
/// quotes around it differently from the shell (after a comment or a here-document, for example). Text in such a
/// value, like `;` or `$(…)`, may run as a command, or the value may split. The command is still valid; the warnings
/// only help to notice a mistake while writing. The shell is read roughly, as POSIX shells and PowerShell read one
/// script, for the OSes the command is for.
pub fn warnings(command: &crate::Command) -> Vec<String> {
    let (Action::Script { run, .. } | Action::Terminal { run, .. }) = &command.action else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    for shell in shells_for(&command.os) {
        let contexts = match shell {
            Shell::PowerShell => powershell_contexts(run),
            _ => posix_contexts(run),
        };
        let suffix = if shell == Shell::PowerShell {
            " (PowerShell)"
        } else {
            ""
        };
        fill(run, Some(shell), |name, at, quote| {
            // A raw value is unquoted by choice, wherever it stands.
            if !command.params.iter().any(|param| param.name == name && !param.raw) {
                return None;
            }
            let place = match contexts.get(&at).copied() {
                Some(Context::Quoted(real)) if real == quote => return None,
                Some(Context::Unquotable(place)) => place,
                Some(Context::Comment) => "in a comment",
                _ => "where Flintkey reads the quotes differently from the shell",
            };
            let warning = format!(
                "`{{{name}}}` is {place} in `run`{suffix}: Flintkey cannot quote a value there, so text in it such as `;` or `$(…)` may run as a command"
            );
            if !out.contains(&warning) {
                out.push(warning);
            }
            None
        });
    }
    out
}

/// The byte position of every `{` in `run`, with what a POSIX shell makes of it.
fn posix_contexts(run: &str) -> HashMap<usize, Context> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Frame {
        Plain,
        Single,
        Double,
        AnsiC,
        Backquotes,
        /// `$(…)`; `parens` counts the parentheses opened inside, `cases` the `case` commands (whose patterns end
        /// with `)`).
        Substitution {
            parens: u32,
            cases: u32,
        },
        Arithmetic {
            parens: u32,
        },
    }
    let bytes = run.as_bytes();
    let mut contexts = HashMap::new();
    let mut stack = vec![Frame::Plain];
    // The delimiters of here-documents started on the current line; their bodies begin on the next line.
    let mut pending: Vec<(String, bool)> = Vec::new();
    // Where the last `$` that was not escaped stands, so `\$(` does not open a substitution.
    let mut dollar: Option<usize> = None;
    // `bind` follows none of these frames, so a value anywhere inside one is misread, whatever quotes are innermost.
    let context = |stack: &[Frame]| -> Context {
        for (index, frame) in stack.iter().enumerate() {
            match frame {
                Frame::AnsiC => return Context::Unquotable("inside `$'…'`"),
                Frame::Backquotes => return Context::Unquotable("inside backquotes"),
                Frame::Arithmetic { .. } => return Context::Unquotable("inside `$((…))`"),
                Frame::Substitution { .. } if stack[..index].contains(&Frame::Double) => {
                    return Context::Unquotable("inside `$(…)` within double quotes");
                }
                _ => {}
            }
        }
        match stack.last() {
            Some(Frame::Single) => Context::Quoted(Quote::Single),
            Some(Frame::Double) => Context::Quoted(Quote::Double),
            _ => Context::Quoted(Quote::None),
        }
    };
    let word_start =
        |at: usize| at == 0 || matches!(bytes[at - 1], b' ' | b'\t' | b'\n' | b';' | b'(' | b')' | b'|' | b'&');
    let word_at = |at: usize, word: &str| {
        word_start(at)
            && run[at..].starts_with(word)
            && run[at + word.len()..]
                .chars()
                .next()
                .is_none_or(|c| !c.is_alphanumeric() && c != '_')
    };
    // Where a command name stands: `case` there starts a `case` command; as an argument (`grep -w case`) it does not.
    let command_position = |at: usize| {
        let before = run[..at].trim_end_matches([' ', '\t']);
        before.is_empty() || before.ends_with(['(', ';', '|', '&', '\n'])
    };
    let mut at = 0;
    while at < run.len() {
        let c = bytes[at];
        let top = *stack.last().unwrap_or(&Frame::Plain);
        if c == b'{' {
            contexts.insert(at, context(&stack));
        }
        let plain_like = matches!(top, Frame::Plain | Frame::Substitution { .. } | Frame::Backquotes);
        match c {
            b'\\' if top != Frame::Single => {
                if bytes.get(at + 1) == Some(&b'{') {
                    contexts.insert(at + 1, context(&stack));
                }
                at += 2;
                continue;
            }
            b'$' if top != Frame::Single => dollar = Some(at),
            b'\n' if !pending.is_empty() && plain_like => {
                // The bodies of the here-documents started on this line follow, one after another.
                let mut line_start = at + 1;
                for (delimiter, strip_tabs) in std::mem::take(&mut pending) {
                    while line_start < run.len() {
                        let line_end = run[line_start..].find('\n').map_or(run.len(), |end| line_start + end);
                        let line = &run[line_start..line_end];
                        let compared = if strip_tabs {
                            line.trim_start_matches('\t')
                        } else {
                            line
                        };
                        for (offset, _) in line.match_indices('{') {
                            contexts.insert(line_start + offset, Context::Unquotable("in a here-document"));
                        }
                        line_start = (line_end + 1).min(run.len());
                        if compared == delimiter {
                            break;
                        }
                    }
                }
                at = line_start;
                continue;
            }
            b'#' if plain_like && word_start(at) => {
                let end = run[at..].find('\n').map_or(run.len(), |end| at + end);
                for (offset, _) in run[at..end].match_indices('{') {
                    contexts.insert(at + offset, Context::Comment);
                }
                at = end;
                continue;
            }
            b'<' if plain_like && run[at..].starts_with("<<<") => {
                at += 3;
                continue;
            }
            b'<' if plain_like && run[at..].starts_with("<<") => {
                let after = &run[at + 2..];
                let strip_tabs = after.starts_with('-');
                let rest = after.trim_start_matches('-').trim_start_matches([' ', '\t']);
                // The delimiter is one shell word: quotes may hold spaces (`'END OF TEXT'`), and are not part of it.
                let mut delimiter = String::new();
                let mut length = 0;
                let mut quote: Option<char> = None;
                let mut chars = rest.chars();
                while let Some(c) = chars.next() {
                    match (quote, c) {
                        (Some(open), c) if c == open => quote = None,
                        (Some(_), c) => delimiter.push(c),
                        (None, '\'' | '"') => quote = Some(c),
                        (None, '\\') => {
                            if let Some(next) = chars.next() {
                                delimiter.push(next);
                                length += next.len_utf8();
                            }
                        }
                        (None, c) if c.is_whitespace() || matches!(c, ';' | '|' | '&' | '<' | '>' | '(' | ')') => break,
                        (None, c) => delimiter.push(c),
                    }
                    length += c.len_utf8();
                }
                if !delimiter.is_empty() {
                    pending.push((delimiter, strip_tabs));
                }
                at += 2 + (after.len() - rest.len()) + length;
                continue;
            }
            b'\'' if matches!(top, Frame::Single | Frame::AnsiC) => {
                stack.pop();
            }
            b'\'' if plain_like => {
                let ansi = at > 0 && dollar == Some(at - 1);
                stack.push(if ansi { Frame::AnsiC } else { Frame::Single });
            }
            b'"' if top == Frame::Double => {
                stack.pop();
            }
            b'"' if plain_like => stack.push(Frame::Double),
            b'(' if !matches!(top, Frame::Single | Frame::AnsiC) && at > 0 && dollar == Some(at - 1) => {
                if bytes.get(at + 1) == Some(&b'(') {
                    stack.push(Frame::Arithmetic { parens: 0 });
                    at += 2;
                    continue;
                }
                stack.push(Frame::Substitution { parens: 0, cases: 0 });
            }
            b'(' if let Frame::Substitution { parens, cases } = top => {
                stack.pop();
                stack.push(Frame::Substitution {
                    parens: parens + 1,
                    cases,
                });
            }
            b'(' if let Frame::Arithmetic { parens } = top => {
                stack.pop();
                stack.push(Frame::Arithmetic { parens: parens + 1 });
            }
            b')' if let Frame::Substitution { parens, cases } = top => {
                stack.pop();
                if parens > 0 {
                    stack.push(Frame::Substitution {
                        parens: parens - 1,
                        cases,
                    });
                } else if cases > 0 {
                    // A pattern of a `case` command, not the end of the substitution.
                    stack.push(top);
                }
            }
            b')' if let Frame::Arithmetic { parens } = top => {
                stack.pop();
                if parens > 0 {
                    stack.push(Frame::Arithmetic { parens: parens - 1 });
                } else if bytes.get(at + 1) == Some(&b')') {
                    at += 1;
                }
            }
            b'c' if let Frame::Substitution { parens, cases } = top
                && word_at(at, "case")
                && command_position(at) =>
            {
                stack.pop();
                stack.push(Frame::Substitution {
                    parens,
                    cases: cases + 1,
                });
            }
            b'e' if let Frame::Substitution { parens, cases } = top
                && cases > 0
                && word_at(at, "esac") =>
            {
                stack.pop();
                stack.push(Frame::Substitution {
                    parens,
                    cases: cases - 1,
                });
            }
            b'`' if top == Frame::Backquotes => {
                stack.pop();
            }
            b'`' if plain_like || top == Frame::Double => stack.push(Frame::Backquotes),
            _ => {}
        }
        at += 1;
    }
    contexts
}

/// The byte position of every `{` in `run`, with what PowerShell makes of it.
fn powershell_contexts(run: &str) -> HashMap<usize, Context> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Frame {
        Plain,
        Single,
        Double,
        /// `$(…)`, which holds code again; `parens` counts the parentheses opened inside.
        Subexpression {
            parens: u32,
        },
    }
    let mut contexts = HashMap::new();
    let mut stack = vec![Frame::Plain];
    let chars: Vec<(usize, char)> = run.char_indices().collect();
    let context = |stack: &[Frame]| -> Context {
        let quoted_subexpression = stack.iter().enumerate().any(|(index, frame)| {
            matches!(frame, Frame::Subexpression { .. }) && stack[..index].contains(&Frame::Double)
        });
        if quoted_subexpression {
            return Context::Unquotable("inside `$(…)` within double quotes");
        }
        match stack.last() {
            Some(Frame::Single) => Context::Quoted(Quote::Single),
            Some(Frame::Double) => Context::Quoted(Quote::Double),
            _ => Context::Quoted(Quote::None),
        }
    };
    let next_is = |index: usize, wanted: &dyn Fn(char) -> bool| chars.get(index + 1).is_some_and(|(_, c)| wanted(*c));
    let single = |c: char| POWERSHELL_SINGLE.contains(&c);
    let double = |c: char| POWERSHELL_DOUBLE.contains(&c);
    let line_end = |from: usize| run[from..].find('\n').map_or(run.len(), |end| from + end);
    let mut index = 0;
    while index < chars.len() {
        let (at, c) = chars[index];
        let top = *stack.last().unwrap_or(&Frame::Plain);
        if c == '{' {
            contexts.insert(at, context(&stack));
        }
        let code = matches!(top, Frame::Plain | Frame::Subexpression { .. });
        let skip_to = |byte: usize| chars.iter().position(|(at, _)| *at >= byte).unwrap_or(chars.len());
        match c {
            '`' if top != Frame::Single => {
                if next_is(index, &|c| c == '{') {
                    contexts.insert(chars[index + 1].0, context(&stack));
                }
                index += 2;
                continue;
            }
            // A here-string runs from `@"` or `@'` ending a line to a line starting with `"@` or `'@`; what follows
            // the closing mark on that line is code again.
            '@' if code
                && next_is(index, &|c| single(c) || double(c))
                && run[chars[index + 1].0 + chars[index + 1].1.len_utf8()..line_end(at)]
                    .trim()
                    .is_empty() =>
            {
                let mut line_start = (line_end(at) + 1).min(run.len());
                let mut resume = run.len();
                while line_start < run.len() {
                    let end = line_end(line_start);
                    let line = &run[line_start..end];
                    if line.starts_with(['"', '\'']) && line[1..].starts_with('@') {
                        resume = line_start + 2;
                        break;
                    }
                    for (offset, _) in line.match_indices('{') {
                        contexts.insert(line_start + offset, Context::Unquotable("in a here-string"));
                    }
                    line_start = end + 1;
                }
                index = skip_to(resume);
                continue;
            }
            '<' if code && next_is(index, &|c| c == '#') => {
                let end = run[at..].find("#>").map_or(run.len(), |end| at + end + 2);
                for (offset, _) in run[at..end].match_indices('{') {
                    contexts.insert(at + offset, Context::Comment);
                }
                index = skip_to(end);
                continue;
            }
            '#' if code && (index == 0 || chars[index - 1].1.is_whitespace() || chars[index - 1].1 == ';') => {
                let end = line_end(at);
                for (offset, _) in run[at..end].match_indices('{') {
                    contexts.insert(at + offset, Context::Comment);
                }
                index = skip_to(end);
                continue;
            }
            c if single(c) && top == Frame::Single => {
                if next_is(index, &single) {
                    index += 2;
                    continue;
                }
                stack.pop();
            }
            c if double(c) && top == Frame::Double => {
                if next_is(index, &double) {
                    index += 2;
                    continue;
                }
                stack.pop();
            }
            c if single(c) && code => stack.push(Frame::Single),
            c if double(c) && code => stack.push(Frame::Double),
            '$' if top != Frame::Single && next_is(index, &|c| c == '(') => {
                stack.push(Frame::Subexpression { parens: 0 });
                index += 2;
                continue;
            }
            '(' if let Frame::Subexpression { parens } = top => {
                stack.pop();
                stack.push(Frame::Subexpression { parens: parens + 1 });
            }
            ')' if let Frame::Subexpression { parens } = top => {
                stack.pop();
                if parens > 0 {
                    stack.push(Frame::Subexpression { parens: parens - 1 });
                }
            }
            _ => {}
        }
        index += 1;
    }
    contexts
}

/// The text typed after one of `keywords`, if `input` starts with one followed by whitespace or is one. The keyword
/// is compared ignoring case; the longest that fits wins, so `git` and `git log` can both be keywords.
pub fn after_keyword<'a>(keywords: &[String], input: &'a str) -> Option<&'a str> {
    let input = input.trim_start();
    keywords
        .iter()
        .filter_map(|keyword| {
            let length = keyword.chars().count();
            let end = input.char_indices().nth(length).map_or(input.len(), |(index, _)| index);
            let (typed, rest) = input.split_at(end);
            let fits = typed.to_lowercase() == keyword.to_lowercase()
                && typed.chars().count() == length
                && rest.chars().next().is_none_or(char::is_whitespace);
            fits.then_some((length, rest))
        })
        .max_by_key(|(length, _)| *length)
        .map(|(_, rest)| rest.trim())
}

/// Splits what was typed after the keyword into values, one per parameter in order. Words are separated by
/// whitespace, and the last parameter takes the rest of the line, spaces included (`google how to tie a tie`).
/// Only the values typed are returned.
pub fn values(params: &[Param], typed: &str) -> Vec<String> {
    let mut rest = typed.trim();
    let mut out = Vec::new();
    for (index, _) in params.iter().enumerate() {
        if rest.is_empty() {
            break;
        }
        if index + 1 == params.len() {
            out.push(rest.to_string());
            break;
        }
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        out.push(rest[..end].to_string());
        rest = rest[end..].trim_start();
    }
    out
}

/// How the parameters are shown after the keyword: `<repo>` for a required one, `[branch]` for an optional one.
pub fn usage(params: &[Param]) -> String {
    params
        .iter()
        .map(|param| {
            if param.required {
                format!("<{}>", param.name)
            } else {
                format!("[{}]", param.name)
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// The action with every `{name}` replaced by its value. A missing optional value is replaced by nothing (not by
/// `''`, which a program would see as an empty argument). `shell` decides how values are quoted in `run`; a `raw`
/// parameter's value is put in as typed everywhere.
pub fn bind(action: &Action, params: &[Param], values: &[String], shell: Shell) -> Result<Action, String> {
    if params.is_empty() {
        return Ok(action.clone());
    }
    if let Some(missing) = params.iter().skip(values.len()).find(|param| param.required) {
        return Err(format!("type a value for `{}` after the keyword", missing.name));
    }
    let value = |name: &str| -> Option<&str> {
        let index = params.iter().position(|param| param.name == name)?;
        Some(values.get(index).map(String::as_str).unwrap_or_default())
    };
    let raw = |name: &str| params.iter().any(|param| param.name == name && param.raw);
    let plain = |text: &str| fill(text, None, |name, _, _| value(name).map(str::to_string));
    let run = |text: &str| {
        fill(text, Some(shell), |name, _, quote| {
            let value = value(name)?;
            Some(if raw(name) {
                value.to_string()
            } else {
                quoted(value, shell, quote)
            })
        })
    };
    // A folder made only of placeholders that got nothing is no folder, not the empty path (which cannot be entered).
    let cwd = |cwd: &Option<String>| cwd.as_deref().map(plain).filter(|cwd| !cwd.trim().is_empty());
    Ok(match action {
        Action::Url { url } => {
            let host_ends = authority_end(url);
            Action::Url {
                url: fill(url, None, |name, at, _| {
                    let value = value(name)?;
                    Some(if raw(name) {
                        value.to_string()
                    } else {
                        percent_encode(value, at >= host_ends)
                    })
                }),
            }
        }
        Action::App { app, args } => Action::App {
            app: app.clone(),
            // An argument that was only placeholders and got no value is left out, as nothing typed means no argument.
            args: args
                .iter()
                .filter_map(|arg| {
                    let filled = plain(arg);
                    (arg.is_empty() || !filled.is_empty()).then_some(filled)
                })
                .collect(),
        },
        Action::Script {
            run: text,
            cwd: folder,
            env,
        } => Action::Script {
            run: run(text),
            cwd: cwd(folder),
            env: env.clone(),
        },
        Action::Terminal { run: text, cwd: folder } => Action::Terminal {
            run: run(text),
            cwd: cwd(folder),
        },
    })
}

/// The name of the placeholder starting at byte `at` of `text` (`{name}`), unless it is shell syntax (`${name}`).
fn placeholder_at(text: &str, at: usize) -> Option<&str> {
    if text[..at].ends_with('$') {
        return None;
    }
    let after = &text[at + 1..];
    let name = &after[..after.find('}')?];
    is_param_name(name).then_some(name)
}

const POWERSHELL_SINGLE: [char; 5] = ['\'', '\u{2018}', '\u{2019}', '\u{201A}', '\u{201B}'];
const POWERSHELL_DOUBLE: [char; 4] = ['"', '\u{201C}', '\u{201D}', '\u{201E}'];

/// Calls `value` for every `{name}` in `text`, with its byte position and, when `shell` is given, the quotes it stands
/// in, and puts what it returns in its place. `None` keeps the text as written.
///
/// The quotes are followed the way the shell reads one command line: quotes and escapes, not here-documents or
/// comments, where a value is written as if it stood outside quotes.
fn fill(text: &str, shell: Option<Shell>, mut value: impl FnMut(&str, usize, Quote) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut quote = Quote::None;
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if c == '{'
            && let Some(name) = placeholder_at(text, at)
            && let Some(replacement) = value(name, at, quote)
        {
            out.push_str(&replacement);
            for _ in 0..name.len() + 1 {
                chars.next();
            }
            continue;
        }
        out.push(c);
        let Some(shell) = shell else { continue };
        let single = |c: char| match shell {
            Shell::PowerShell => POWERSHELL_SINGLE.contains(&c),
            _ => c == '\'',
        };
        let double = |c: char| match shell {
            Shell::PowerShell => POWERSHELL_DOUBLE.contains(&c),
            _ => c == '"',
        };
        let escape = if shell == Shell::PowerShell { '`' } else { '\\' };
        let escaped = match quote {
            Quote::None | Quote::Double => c == escape,
            Quote::Single => shell == Shell::Fish && c == '\\' && matches!(chars.peek(), Some((_, '\\' | '\''))),
        };
        if escaped {
            if let Some((_, next)) = chars.next() {
                out.push(next);
            }
            continue;
        }
        quote = match quote {
            Quote::None if single(c) => Quote::Single,
            Quote::None if double(c) => Quote::Double,
            // PowerShell writes a quote inside its own kind of quotes by doubling it.
            Quote::Single | Quote::Double
                if shell == Shell::PowerShell
                    && (single(c) && quote == Quote::Single || double(c) && quote == Quote::Double)
                    && chars.peek().is_some_and(|(_, next)| {
                        if quote == Quote::Single {
                            single(*next)
                        } else {
                            double(*next)
                        }
                    }) =>
            {
                if let Some((_, next)) = chars.next() {
                    out.push(next);
                }
                quote
            }
            Quote::Single if single(c) => Quote::None,
            Quote::Double if double(c) => Quote::None,
            unchanged => unchanged,
        };
    }
    out
}

/// `value` written so that `shell` reads it back as it was typed, as one word, where the placeholder stands.
fn quoted(value: &str, shell: Shell, quote: Quote) -> String {
    if value.is_empty() {
        return String::new();
    }
    let escaped = |before: char, special: &dyn Fn(char) -> bool| {
        let mut out = String::new();
        for c in value.chars() {
            if special(c) {
                out.push(before);
            }
            out.push(c);
        }
        out
    };
    match (shell, quote) {
        (Shell::Posix, Quote::None) => format!("'{}'", value.replace('\'', r"'\''")),
        (Shell::Posix, Quote::Single) => value.replace('\'', r"'\''"),
        (Shell::Posix, Quote::Double) => escaped('\\', &|c| matches!(c, '\\' | '"' | '$' | '`')),
        (Shell::Fish, Quote::None) => format!("'{}'", escaped('\\', &|c| matches!(c, '\\' | '\''))),
        (Shell::Fish, Quote::Single) => escaped('\\', &|c| matches!(c, '\\' | '\'')),
        (Shell::Fish, Quote::Double) => escaped('\\', &|c| matches!(c, '\\' | '"' | '$')),
        (Shell::PowerShell, Quote::None) => format!("'{}'", escaped_twice(value, &POWERSHELL_SINGLE)),
        (Shell::PowerShell, Quote::Single) => escaped_twice(value, &POWERSHELL_SINGLE),
        (Shell::PowerShell, Quote::Double) => escaped('`', &|c| c == '`' || c == '$' || POWERSHELL_DOUBLE.contains(&c)),
    }
}

/// Doubles each of `quotes`, which is how PowerShell writes a quote inside quotes of the same kind.
fn escaped_twice(value: &str, quotes: &[char]) -> String {
    let mut out = String::new();
    for c in value.chars() {
        if quotes.contains(&c) {
            out.push(c);
        }
        out.push(c);
    }
    out
}

/// Where the host part of a URL ends (`https://example.com|/path`). 0 when it has none (`mailto:`).
fn authority_end(url: &str) -> usize {
    match url.find("://") {
        Some(index) => {
            let start = index + 3;
            url[start..].find(['/', '?', '#']).map_or(url.len(), |end| start + end)
        }
        None => 0,
    }
}

/// Everything outside the unreserved set is encoded. After the host, `/` is kept so a value can be a path
/// (`github org/repo`); in the host it is encoded, so a value cannot change which site is opened.
fn percent_encode(value: &str, keep_slash: bool) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') || (keep_slash && byte == b'/') {
            out.push(char::from(byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::Os;
    use std::collections::BTreeMap;

    fn param(name: &str, required: bool) -> Param {
        Param {
            name: name.into(),
            required,
            raw: false,
        }
    }

    fn keywords(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| word.to_string()).collect()
    }

    #[test]
    fn text_after_the_keyword_is_found_ignoring_case_and_needs_a_space() {
        // Arrange
        let words = keywords(&["gh", "GitHub"]);

        // Act / Assert
        assert_eq!(after_keyword(&words, "github"), Some(""));
        assert_eq!(after_keyword(&words, "GITHUB  flintkey  "), Some("flintkey"));
        assert_eq!(after_keyword(&words, "  gh x"), Some("x"));
        assert_eq!(after_keyword(&words, "githubx"), None);
        assert_eq!(after_keyword(&words, "git"), None);
    }

    #[test]
    fn the_longest_keyword_that_fits_wins_and_non_ascii_keywords_work() {
        // Arrange
        let words = keywords(&["git", "git log", "検索"]);

        // Act / Assert
        assert_eq!(after_keyword(&words, "git log main"), Some("main"));
        assert_eq!(after_keyword(&words, "git status"), Some("status"));
        assert_eq!(after_keyword(&words, "検索 猫"), Some("猫"));
        assert_eq!(after_keyword(&words, "検索猫"), None);
    }

    #[test]
    fn words_go_to_parameters_in_order_and_the_last_takes_the_rest() {
        // Arrange
        let params = [param("site", true), param("query", false)];

        // Act / Assert
        assert_eq!(values(&params, ""), Vec::<String>::new());
        assert_eq!(values(&params, " blog "), vec!["blog"]);
        assert_eq!(values(&params, "blog  how to  tie"), vec!["blog", "how to  tie"]);
        assert_eq!(values(&[param("q", false)], "a b"), vec!["a b"]);
        assert_eq!(values(&[], "a b"), Vec::<String>::new());
    }

    #[test]
    fn usage_marks_required_and_optional_parameters() {
        // Act
        let text = usage(&[param("repo", true), param("branch", false)]);

        // Assert
        assert_eq!(text, "<repo> [branch]");
    }

    #[test]
    fn url_values_are_percent_encoded_and_keep_slashes_only_after_the_host() {
        // Arrange
        let action = Action::Url {
            url: "https://example.com/{repo}?q={q}".into(),
        };
        let params = [param("repo", true), param("q", false)];

        // Act
        let bound = bind(
            &action,
            &params,
            &["org/re po".into(), "a&b=c #猫".into()],
            Shell::Posix,
        )
        .unwrap();

        // Assert
        assert_eq!(
            bound,
            Action::Url {
                url: "https://example.com/org/re%20po?q=a%26b%3Dc%20%23%E7%8C%AB".into()
            }
        );
    }

    #[test]
    fn a_value_in_the_host_cannot_change_the_site() {
        // Arrange
        let action = Action::Url {
            url: "https://{team}.example.com/{page}".into(),
        };
        let params = [param("team", true), param("page", false)];

        // Act
        let bound = bind(&action, &params, &["dev/x".into(), "a/b".into()], Shell::Posix).unwrap();

        // Assert
        assert_eq!(
            bound,
            Action::Url {
                url: "https://dev%2Fx.example.com/a/b".into()
            }
        );
    }

    #[test]
    fn missing_optional_values_become_nothing_and_missing_required_ones_are_refused() {
        // Arrange
        let action = Action::Url {
            url: "https://github.com/example/{repo}".into(),
        };

        // Act
        let optional = bind(&action, &[param("repo", false)], &[], Shell::Posix);
        let required = bind(&action, &[param("repo", true)], &[], Shell::Posix);

        // Assert
        assert_eq!(
            optional,
            Ok(Action::Url {
                url: "https://github.com/example/".into()
            })
        );
        assert_eq!(required, Err("type a value for `repo` after the keyword".into()));
    }

    #[test]
    fn shell_values_are_quoted_for_the_os_and_shell_syntax_is_left_alone() {
        // Arrange
        let action = Action::Script {
            run: "echo {name} ${name} {other} {a,b} $HOME/{dir}".into(),
            cwd: Some("~/work/{dir}".into()),
            env: BTreeMap::new(),
        };
        let params = [param("name", true), param("dir", false)];
        let values = ["it's; rm -rf ~".to_string(), "my dir".to_string()];

        // Act
        let unix = bind(&action, &params, &values, Shell::Posix).unwrap();
        let windows = bind(&action, &params, &values, Shell::PowerShell).unwrap();

        // Assert
        assert_eq!(
            unix,
            Action::Script {
                run: "echo 'it'\\''s; rm -rf ~' ${name} {other} {a,b} $HOME/'my dir'".into(),
                cwd: Some("~/work/my dir".into()),
                env: BTreeMap::new(),
            }
        );
        let Action::Script { run, .. } = windows else { panic!() };
        assert_eq!(run, "echo 'it''s; rm -rf ~' ${name} {other} {a,b} $HOME/'my dir'");
    }

    fn run_of(action: Action) -> String {
        match action {
            Action::Script { run, .. } | Action::Terminal { run, .. } => run,
            other => panic!("{other:?}"),
        }
    }

    fn script(run: &str) -> Action {
        Action::Script {
            run: run.into(),
            cwd: None,
            env: BTreeMap::new(),
        }
    }

    fn raw(name: &str) -> Param {
        Param {
            raw: true,
            ..param(name, false)
        }
    }

    #[test]
    fn raw_values_in_run_are_written_as_typed_in_every_quote_and_shell() {
        // Arrange
        let action = script(r#"github {args} "{args}" '{args}' {v}"#);
        let params = [param("v", true), raw("args")];
        let values = ["x y".to_string(), "my-repo 123 $HOME".to_string()];

        // Act
        let found: Vec<String> = [Shell::Posix, Shell::Fish, Shell::PowerShell]
            .into_iter()
            .map(|shell| run_of(bind(&action, &params, &values, shell).unwrap()))
            .collect();

        // Assert
        assert_eq!(
            found,
            [
                r#"github my-repo 123 $HOME "my-repo 123 $HOME" 'my-repo 123 $HOME' 'x y'"#,
                r#"github my-repo 123 $HOME "my-repo 123 $HOME" 'my-repo 123 $HOME' 'x y'"#,
                r#"github my-repo 123 $HOME "my-repo 123 $HOME" 'my-repo 123 $HOME' 'x y'"#,
            ]
        );
    }

    #[test]
    fn a_missing_raw_value_leaves_nothing() {
        // Act
        let bound = bind(&script("github {args}"), &[raw("args")], &[], Shell::Posix).unwrap();

        // Assert
        assert_eq!(run_of(bound), "github ");
    }

    #[test]
    fn raw_values_in_url_are_not_percent_encoded() {
        // Arrange
        let action = Action::Url {
            url: "https://example.com/search?{query}&page={page}".into(),
        };
        let params = [raw("query"), param("page", false)];

        // Act
        let bound = bind(&action, &params, &["q=a&sort=new".into(), "2 3".into()], Shell::Posix).unwrap();

        // Assert
        assert_eq!(
            bound,
            Action::Url {
                url: "https://example.com/search?q=a&sort=new&page=2%203".into()
            }
        );
    }

    #[test]
    fn posix_values_are_quoted_for_the_quotes_they_stand_in() {
        // Arrange
        let action = script(r#"echo {v} "say {v}" 'say {v}' \"{v}"#);
        let value = r#"a 'b' "c" $HOME `d` \e"#.to_string();

        // Act
        let run = run_of(bind(&action, &[param("v", true)], &[value], Shell::Posix).unwrap());

        // Assert: what `sh` gets back for each word is checked in `posix_shell_reads_the_values_back`.
        assert_eq!(
            run,
            r#"echo 'a '\''b'\'' "c" $HOME `d` \e' "say a 'b' \"c\" \$HOME \`d\` \\e" 'say a '\''b'\'' "c" $HOME `d` \e' \"'a '\''b'\'' "c" $HOME `d` \e'"#
        );
    }

    #[cfg(unix)]
    #[test]
    fn posix_shell_reads_the_values_back() {
        // Arrange
        let value = r#"a 'b' "c" $HOME `d` \e"#;
        let action = script(r#"printf '%s\n' {v} "say {v}" 'say {v}' x{v}y \"{v}"#);

        // Act
        let run = run_of(bind(&action, &[param("v", true)], &[value.to_string()], Shell::Posix).unwrap());
        let output = std::process::Command::new("/bin/sh")
            .args(["-c", &run])
            .output()
            .unwrap();

        // Assert
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            format!("{value}\nsay {value}\nsay {value}\nx{value}y\n\"{value}\n")
        );
    }

    #[test]
    fn fish_escapes_backslashes_and_quotes_inside_single_quotes() {
        // Arrange
        let action = script(r#"echo {v} 'x{v}' "y{v}" 'it\'s {v}'"#);

        // Act
        let run = run_of(bind(&action, &[param("v", true)], &[r"a\'b$".into()], Shell::Fish).unwrap());

        // Assert
        assert_eq!(run, r#"echo 'a\\\'b$' 'xa\\\'b$' "ya\\'b\$" 'it\'s a\\\'b$'"#);
    }

    #[test]
    fn powershell_values_are_quoted_for_the_quotes_they_stand_in() {
        // Arrange
        let action = script(r#"Write-Output {v} "x {v}" 'y {v}' 'it''s {v}' "a ""q"" {v}" `"{v}"#);

        // Act
        let run = run_of(
            bind(
                &action,
                &[param("v", true)],
                &[r#"o'k "$x" `"#.into()],
                Shell::PowerShell,
            )
            .unwrap(),
        );

        // Assert
        assert_eq!(
            run,
            r#"Write-Output 'o''k "$x" `' "x o'k `"`$x`" ``" 'y o''k "$x" `' 'it''s o''k "$x" `' "a ""q"" o'k `"`$x`" ``" `"'o''k "$x" `'"#
        );
    }

    #[test]
    fn the_shell_is_chosen_by_os_and_login_shell() {
        // Act / Assert
        assert_eq!(Shell::of(Os::Windows, Some("/usr/bin/fish")), Shell::PowerShell);
        assert_eq!(Shell::of(Os::Macos, Some("/opt/homebrew/bin/fish")), Shell::Fish);
        assert_eq!(Shell::of(Os::Linux, Some("/bin/zsh")), Shell::Posix);
        assert_eq!(Shell::of(Os::Linux, None), Shell::Posix);
    }

    #[test]
    fn a_folder_made_only_of_missing_values_is_no_folder() {
        // Arrange
        let action = Action::Terminal {
            run: "ls".into(),
            cwd: Some("{dir}".into()),
        };

        // Act
        let bound = bind(&action, &[param("dir", false)], &[], Shell::Posix).unwrap();

        // Assert
        assert_eq!(
            bound,
            Action::Terminal {
                run: "ls".into(),
                cwd: None
            }
        );
    }

    #[test]
    fn powershell_quotes_double_typographic_single_quotes_too() {
        // Arrange
        let action = Action::Terminal {
            run: "Write-Output {v}".into(),
            cwd: None,
        };

        // Act
        let bound = bind(&action, &[param("v", true)], &["a’b".into()], Shell::PowerShell).unwrap();

        // Assert
        assert_eq!(
            bound,
            Action::Terminal {
                run: "Write-Output 'a’’b'".into(),
                cwd: None
            }
        );
    }

    #[test]
    fn an_empty_shell_value_leaves_no_empty_argument() {
        // Arrange
        let action = Action::Terminal {
            run: "gh repo view {repo}".into(),
            cwd: None,
        };

        // Act
        let bound = bind(&action, &[param("repo", false)], &[], Shell::Posix).unwrap();

        // Assert
        assert_eq!(
            bound,
            Action::Terminal {
                run: "gh repo view ".into(),
                cwd: None
            }
        );
    }

    #[test]
    fn app_arguments_get_values_as_is_and_unfilled_ones_are_dropped() {
        // Arrange
        let action = Action::App {
            app: "Editor".into(),
            args: vec!["--new".into(), "{file}".into(), "--line={line}".into(), "".into()],
        };
        let params = [param("file", false), param("line", false)];

        // Act
        let none = bind(&action, &params, &[], Shell::Posix).unwrap();
        let one = bind(&action, &params, &["a b.txt".into()], Shell::Posix).unwrap();

        // Assert
        assert_eq!(
            none,
            Action::App {
                app: "Editor".into(),
                args: vec!["--new".into(), "--line=".into(), "".into()],
            }
        );
        assert_eq!(
            one,
            Action::App {
                app: "Editor".into(),
                args: vec!["--new".into(), "a b.txt".into(), "--line=".into(), "".into()],
            }
        );
    }

    #[test]
    fn uses_finds_placeholders_but_not_shell_variables() {
        // Arrange
        let action = Action::Script {
            run: "echo ${repo} {q}".into(),
            cwd: Some("~/{dir}".into()),
            env: BTreeMap::new(),
        };

        // Act / Assert
        assert!(uses(&action, "q", &BTreeSet::new()));
        assert!(uses(&action, "dir", &BTreeSet::new()));
        assert!(!uses(&action, "repo", &BTreeSet::new()));
    }

    #[test]
    fn a_command_without_parameters_is_untouched() {
        // Arrange
        let action = Action::Script {
            run: "echo {x} ${y}".into(),
            cwd: None,
            env: BTreeMap::new(),
        };

        // Act
        let bound = bind(&action, &[], &["ignored".into()], Shell::Posix).unwrap();

        // Assert
        assert_eq!(bound, action);
    }

    fn lint(run: &str, os: &[Os]) -> Vec<String> {
        lint_with(run, os, vec![param("v", true), param("w", false)])
    }

    fn lint_with(run: &str, os: &[Os], params: Vec<Param>) -> Vec<String> {
        let command = crate::Command {
            title: "T".into(),
            enabled: true,
            keywords: vec!["t".into()],
            params,
            help: None,
            help_run: None,
            hotkey: None,
            pin: false,
            icon: None,
            tags: vec![],
            os: os.iter().copied().collect(),
            output: None,
            action: script(run),
        };
        warnings(&command)
    }

    fn posix(run: &str) -> Vec<String> {
        lint(run, &[Os::Macos])
    }

    #[test]
    fn raw_parameters_are_not_warned_about() {
        // Arrange
        let mut params = vec![param("v", true), raw("w")];
        let run = "echo \"$(basename {w})\" `echo {v}`";

        // Act
        let both = lint_with(run, &[Os::Macos], params.clone());
        params[0].raw = true;
        let none = lint_with(run, &[Os::Macos], params);

        // Assert
        assert_eq!(
            both,
            [
                "`{v}` is inside backquotes in `run`: Flintkey cannot quote a value there, so text in it such as `;` or `$(…)` may run as a command"
            ]
        );
        assert!(none.is_empty(), "{none:?}");
    }

    #[test]
    fn values_where_a_posix_shell_cannot_have_them_quoted_are_warned_about() {
        // Act / Assert
        assert_eq!(
            posix(r#"echo "$(basename "{v}")""#),
            [
                "`{v}` is inside `$(…)` within double quotes in `run`: Flintkey cannot quote a value there, so text in it such as `;` or `$(…)` may run as a command"
            ]
        );
        for (run, place) in [
            ("echo `echo {v}`", "inside backquotes"),
            ("echo \"x `echo {v}` y\"", "inside backquotes"),
            ("echo $'{v}'", "inside `$'…'`"),
            (r"echo $'\{v}'", "inside `$'…'`"),
            ("echo $(( {v} + 1 ))", "inside `$((…))`"),
            ("cat <<EOF\nhello {v}\nEOF\necho {w}", "in a here-document"),
            ("cat <<-'END' | sort\n\t{v}\n\tEND\n", "in a here-document"),
            ("cat <<'END OF TEXT'\nEND\n{v}\nEND OF TEXT\n", "in a here-document"),
            ("ls # {v}", "in a comment"),
            ("(:)# {v}", "in a comment"),
            (
                r#"printf '%s\n' "$(case x in x) printf '%s' "{v}" ;; esac)""#,
                "inside `$(…)` within double quotes",
            ),
            (
                "# user's note\nprintf '<%s>\\n' {v}",
                "where Flintkey reads the quotes differently from the shell",
            ),
            ("(:)# user's note\nprintf '%s\\n' `printf %s {v}`", "inside backquotes"),
        ] {
            let found = posix(run);
            assert_eq!(found.len(), 1, "run: {run:?} gave {found:?}");
            assert!(found[0].contains(place), "run: {run:?} gave {found:?}");
        }
    }

    #[test]
    fn values_a_posix_shell_reads_as_bind_quotes_them_are_not_warned_about() {
        for run in [
            "echo {v}",
            r#"echo "say {v}" 'it {v}' x{v}y"#,
            r#"echo "$(date)" {v} "$HOME/{v}""#,
            "cd $(dirname {v}) && open $(git -C ~/src/{v} remote get-url origin)",
            "echo $((1 + 2)) {v}",
            "cat <<<{v}",
            "cat <<<EOF\nprintf '%s\\n' {v}",
            "cat <<EOF\nnothing\nEOF\necho {v}",
            "echo a#{v}",
            r#"printf '%s\n' "\$(note {v})""#,
            r#"printf '%s\n' "$(grep -w case config.txt)" {v}"#,
            "echo ${v} '$(' {v}",
        ] {
            assert_eq!(posix(run), Vec::<String>::new(), "run: {run:?}");
        }
    }

    #[test]
    fn powershell_is_read_with_its_own_rules_for_windows_commands() {
        // Act / Assert
        let windows = |run: &str| lint(run, &[Os::Windows]);
        for run in [
            "Write-Output \"Name:`t{v}\"",
            "Get-ChildItem `\n  -Path {v}",
            "Write-Output 'it''s {v}' \"a \"\"q\"\" {v}\"",
            "Write-Output $(Get-Item {v})",
            "code C:\\src\\{v}",
            "@'\nalpha\n'@ | Select-String -Pattern {v}",
            "echo user@'x' {v}",
        ] {
            assert_eq!(windows(run), Vec::<String>::new(), "run: {run:?}");
        }
        assert!(windows("Write-Output \"$(Get-Item {v})\"")[0].contains("inside `$(…)` within double quotes"));
        assert!(windows("$t = @\"\n{v}\n\"@\nWrite-Output $t")[0].contains("in a here-string"));
        assert!(windows("<# {v} #> Write-Output x")[0].contains("in a comment"));
        assert_eq!(windows("Write-Output `\"{v}"), Vec::<String>::new());
    }

    #[test]
    fn a_command_for_every_os_is_read_both_ways() {
        // Act
        let found = lint("echo `echo {v}`", &[]);

        // Assert: backquotes are an escape in PowerShell, so only the POSIX reading is a problem.
        assert_eq!(found.len(), 1);
        assert!(!found[0].contains("(PowerShell)"));
        assert!(lint("Write-Output \"$(Get-Item {v})\"", &[])[1].contains("(PowerShell)"));
    }

    #[test]
    fn only_declared_parameters_in_run_are_warned_about_once_each() {
        // Act
        let found = posix("echo `x {v} {other} {v}`");

        // Assert
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn an_escaped_placeholder_in_run_is_a_use_only_where_a_target_shell_replaces_it() {
        // Arrange
        let mac: BTreeSet<Os> = [Os::Macos].into();
        let windows: BTreeSet<Os> = [Os::Windows].into();

        // Act / Assert
        assert!(!uses(&script(r"echo \{v}"), "v", &mac));
        assert!(uses(&script(r"echo \\{v}"), "v", &mac));
        assert!(uses(&script(r"code C:\src\{v}"), "v", &windows));
        assert!(!uses(&script("Write-Output `{v}"), "v", &windows));
        assert!(uses(&script(r"code C:\src\{v}"), "v", &BTreeSet::new()));
    }
}
