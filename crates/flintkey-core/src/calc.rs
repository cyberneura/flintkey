//! The calculator: an arithmetic expression typed in the launcher is answered in a row of its own.
//!
//! Plain `f64` arithmetic with the usual precedence: `+ -`, then `* / %`, then a unary sign, then `^` (also `**`,
//! right-associative, so `-2^2` is `-4` and `2^3^2` is `512`), then `!` (factorial). Functions take one argument in
//! parentheses; angles are in radians. Full-width characters typed through a Japanese input method, `×`, `÷` and
//! `−` are read as their ASCII counterparts.
//!
//! An input is only answered when it is clearly a calculation, so typing a keyword is never taken over: it has to
//! use an operator, a function or `!` (`42`, `-5` and `pi` alone are not answered). Starting the input with `=`
//! answers anything that parses (`=pi`).
//!
//! `<number or calculation> <unit> to|in <unit>` is a calculation too (`10 in to cm`, see [`crate::units`]). Both
//! units have to be there, so `10 in` is not answered while the rest is being typed.

use crate::units;

/// The id of the calculator's row. No command file can have it: `:` is not in file names Flintkey writes.
pub const ID: &str = "calc:result";

/// Longer inputs are not read: nobody types them, and it bounds the work done per key press.
const MAX_INPUT: usize = 256;
/// Nesting deeper than this (parentheses, function arguments, signs, exponents) is not read, so the parser cannot
/// overflow the stack.
const MAX_DEPTH: usize = 64;
/// `170!` is the largest factorial an `f64` holds.
const MAX_FACTORIAL: f64 = 170.0;
/// Results are rounded to this many significant digits, which hides binary noise such as `0.1 + 0.2`.
const SIGNIFICANT_DIGITS: usize = 12;

/// The answer to a calculation.
#[derive(Debug, Clone, PartialEq)]
pub struct Answer {
    /// The expression as read, without the leading `=` and surrounding whitespace.
    pub expression: String,
    pub value: f64,
    /// The value as copied: up to 12 significant digits, without a thousands separator.
    pub text: String,
    /// The unit `value` is in, for a conversion. Shown, not copied.
    pub unit: Option<&'static str>,
}

impl Answer {
    /// The answer as shown: the value, with its unit if it has one.
    pub fn shown(&self) -> String {
        match self.unit {
            Some(unit) => format!("{} {unit}", self.text),
            None => self.text.clone(),
        }
    }
}

/// The answer to `input` when it is a calculation; `None` otherwise (or when the result is not a finite number,
/// such as `1/0`).
pub fn evaluate(input: &str) -> Option<Answer> {
    if input.len() > MAX_INPUT {
        return None;
    }
    let normalized = normalize(input);
    let trimmed = normalized.trim();
    let (forced, expression) = match trimmed.strip_prefix('=') {
        Some(rest) => (true, rest.trim()),
        None => (false, trimmed),
    };
    let (value, unit) = match calculate(expression, forced) {
        Some(value) => (value, None),
        None => conversion(expression).map(|(value, unit)| (value, Some(unit)))?,
    };
    if !value.is_finite() {
        return None;
    }
    Some(Answer {
        expression: expression.to_string(),
        value,
        text: format_number(value),
        unit,
    })
}

/// `10 in to cm`: the converted value and the symbol of its unit.
fn conversion(text: &str) -> Option<(f64, &'static str)> {
    units::requests(text).find_map(|request| {
        // A plain number will do here: the units already say that it is a calculation.
        let value = calculate(request.value, true)?;
        Some((units::convert(value, request.from, request.to), request.to.symbol))
    })
}

/// The value of an arithmetic expression. Unless `forced`, one that calculates nothing (`42`, `pi`) has none.
fn calculate(expression: &str, forced: bool) -> Option<f64> {
    let tokens = tokenize(expression)?;
    let mut parser = Parser {
        tokens: &tokens,
        position: 0,
        depth: 0,
        operations: 0,
    };
    let value = parser.expression()?;
    (parser.position == tokens.len() && (forced || parser.operations > 0)).then_some(value)
}

/// Full-width ASCII (U+FF01–U+FF5E) and the ideographic space become ASCII; `×`, `÷` and `−` become `*`, `/`, `-`.
fn normalize(input: &str) -> String {
    input
        .chars()
        .map(|c| match c {
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            '\u{3000}' => ' ',
            '×' | '∗' => '*',
            '÷' => '/',
            '−' => '-',
            _ => c,
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Number(f64),
    Name(String),
    Plus,
    Minus,
    Times,
    Divide,
    Modulo,
    Power,
    Factorial,
    Open,
    Close,
}

fn tokenize(text: &str) -> Option<Vec<Token>> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        let token = match c {
            _ if c.is_whitespace() => {
                i += 1;
                continue;
            }
            '0'..='9' | '.' => {
                let (number, end) = number(&chars, i)?;
                i = end;
                tokens.push(Token::Number(number));
                continue;
            }
            'π' => Token::Name("pi".to_string()),
            _ if c.is_ascii_alphabetic() => {
                let start = i;
                while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                    i += 1;
                }
                tokens.push(Token::Name(
                    chars[start..i].iter().collect::<String>().to_ascii_lowercase(),
                ));
                continue;
            }
            '+' => Token::Plus,
            '-' => Token::Minus,
            '*' if chars.get(i + 1) == Some(&'*') => {
                i += 2;
                tokens.push(Token::Power);
                continue;
            }
            '*' => Token::Times,
            '/' => Token::Divide,
            '%' => Token::Modulo,
            '^' => Token::Power,
            '!' => Token::Factorial,
            '(' => Token::Open,
            ')' => Token::Close,
            _ => return None,
        };
        tokens.push(token);
        i += 1;
    }
    Some(tokens)
}

/// Reads a number starting at `start`: digits with at most one `.`, then an optional exponent (`1e3`, `2.5E-4`).
/// An `e` not followed by digits is left alone, so `2e` reads as `2` and the constant `e`.
fn number(chars: &[char], start: usize) -> Option<(f64, usize)> {
    let mut i = start;
    let mut dot = false;
    while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
        if chars[i] == '.' {
            if dot {
                return None;
            }
            dot = true;
        }
        i += 1;
    }
    if matches!(chars.get(i), Some('e' | 'E')) {
        let mut j = i + 1;
        if matches!(chars.get(j), Some('+' | '-')) {
            j += 1;
        }
        if chars.get(j).is_some_and(char::is_ascii_digit) {
            while j < chars.len() && chars[j].is_ascii_digit() {
                j += 1;
            }
            i = j;
        }
    }
    let text: String = chars[start..i].iter().collect();
    // `.` alone is not a number.
    let value = text.parse::<f64>().ok()?;
    Some((value, i))
}

struct Parser<'a> {
    tokens: &'a [Token],
    position: usize,
    depth: usize,
    /// Binary operators, function calls and factorials read: whether the input is a calculation at all.
    operations: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<&Token> {
        self.tokens.get(self.position)
    }

    fn eat(&mut self, token: &Token) -> bool {
        if self.peek() == Some(token) {
            self.position += 1;
            true
        } else {
            false
        }
    }

    /// Guards each level of recursion. Every nesting (parentheses, a function's argument, a sign, an exponent) passes
    /// through [`Parser::unary`], which is where it is counted.
    fn enter(&mut self) -> Option<()> {
        self.depth += 1;
        (self.depth <= MAX_DEPTH).then_some(())
    }

    /// `term (('+' | '-') term)*`
    fn expression(&mut self) -> Option<f64> {
        let mut value = self.term()?;
        loop {
            if self.eat(&Token::Plus) {
                value += self.term()?;
            } else if self.eat(&Token::Minus) {
                value -= self.term()?;
            } else {
                break;
            }
            self.operations += 1;
        }
        Some(value)
    }

    /// `unary (('*' | '/' | '%') unary)*`
    fn term(&mut self) -> Option<f64> {
        let mut value = self.unary()?;
        loop {
            if self.eat(&Token::Times) {
                value *= self.unary()?;
            } else if self.eat(&Token::Divide) {
                value /= self.unary()?;
            } else if self.eat(&Token::Modulo) {
                value %= self.unary()?;
            } else {
                break;
            }
            self.operations += 1;
        }
        Some(value)
    }

    /// `('-' | '+') unary | power`. A sign alone does not make a calculation (`-5`).
    fn unary(&mut self) -> Option<f64> {
        self.enter()?;
        let value = if self.eat(&Token::Minus) {
            -self.unary()?
        } else if self.eat(&Token::Plus) {
            self.unary()?
        } else {
            self.power()?
        };
        self.depth -= 1;
        Some(value)
    }

    /// `postfix ('^' unary)?`: right-associative, and the exponent may have a sign (`2^-1`).
    fn power(&mut self) -> Option<f64> {
        let base = self.postfix()?;
        if self.eat(&Token::Power) {
            self.operations += 1;
            let exponent = self.unary()?;
            return Some(base.powf(exponent));
        }
        Some(base)
    }

    /// `primary '!'*`
    fn postfix(&mut self) -> Option<f64> {
        let mut value = self.primary()?;
        while self.eat(&Token::Factorial) {
            self.operations += 1;
            value = factorial(value)?;
        }
        Some(value)
    }

    /// A number, a constant, a function call or an expression in parentheses.
    fn primary(&mut self) -> Option<f64> {
        let token = self.peek()?.clone();
        self.position += 1;
        match token {
            Token::Number(value) => Some(value),
            Token::Open => {
                let value = self.expression()?;
                self.eat(&Token::Close).then_some(value)
            }
            Token::Name(name) => {
                if self.eat(&Token::Open) {
                    let argument = self.expression()?;
                    if !self.eat(&Token::Close) {
                        return None;
                    }
                    self.operations += 1;
                    function(&name, argument)
                } else {
                    constant(&name)
                }
            }
            _ => None,
        }
    }
}

fn constant(name: &str) -> Option<f64> {
    match name {
        "pi" => Some(std::f64::consts::PI),
        "tau" => Some(std::f64::consts::TAU),
        "e" => Some(std::f64::consts::E),
        _ => None,
    }
}

/// A function of one number, by name.
pub type Function = (&'static str, fn(f64) -> f64);

/// The functions. `log` is base 10, `ln` is natural.
pub const FUNCTIONS: &[Function] = &[
    ("sqrt", f64::sqrt),
    ("cbrt", f64::cbrt),
    ("abs", f64::abs),
    ("exp", f64::exp),
    ("ln", f64::ln),
    ("log", f64::log10),
    ("log10", f64::log10),
    ("log2", f64::log2),
    ("sin", f64::sin),
    ("cos", f64::cos),
    ("tan", f64::tan),
    ("asin", f64::asin),
    ("acos", f64::acos),
    ("atan", f64::atan),
    ("sinh", f64::sinh),
    ("cosh", f64::cosh),
    ("tanh", f64::tanh),
    ("floor", f64::floor),
    ("ceil", f64::ceil),
    ("round", f64::round),
    ("trunc", f64::trunc),
];

fn function(name: &str, x: f64) -> Option<f64> {
    FUNCTIONS
        .iter()
        .find(|(known, _)| *known == name)
        .map(|(_, apply)| apply(x))
}

/// `n!` for whole numbers from 0 to 170.
fn factorial(n: f64) -> Option<f64> {
    if n < 0.0 || n.fract() != 0.0 || n > MAX_FACTORIAL {
        return None;
    }
    Some((2..=n as u32).fold(1.0, |product, k| product * f64::from(k)))
}

/// Rounds to 12 significant digits. Plain notation from 1e-6 up to (not including) 1e16, exponent notation outside
/// (`1.5e20`). Never `-0`.
pub fn format_number(value: f64) -> String {
    // Rounding through the exponent form keeps 12 significant digits whatever the magnitude.
    let rounded: f64 = format!("{:.*e}", SIGNIFICANT_DIGITS - 1, value)
        .parse()
        .unwrap_or(value);
    if rounded == 0.0 {
        return "0".to_string();
    }
    let magnitude = rounded.abs();
    if (1e-6..1e16).contains(&magnitude) {
        format!("{rounded}")
    } else {
        format!("{rounded:e}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(input: &str) -> Option<String> {
        evaluate(input).map(|answer| answer.text)
    }

    #[test]
    fn follows_the_usual_precedence() {
        assert_eq!(text("1+2*3").as_deref(), Some("7"));
        assert_eq!(text("(1+2)*3").as_deref(), Some("9"));
        assert_eq!(text("10 - 4 - 3").as_deref(), Some("3"));
        assert_eq!(text("100 / 10 / 5").as_deref(), Some("2"));
        assert_eq!(text("7 % 3").as_deref(), Some("1"));
        assert_eq!(text("2^3^2").as_deref(), Some("512"));
        assert_eq!(text("2**10").as_deref(), Some("1024"));
        assert_eq!(text("-2^2").as_deref(), Some("-4"));
        assert_eq!(text("2^-1").as_deref(), Some("0.5"));
        assert_eq!(text("3 * -2").as_deref(), Some("-6"));
        assert_eq!(text("5!").as_deref(), Some("120"));
        assert_eq!(text("3!!").as_deref(), Some("720"));
    }

    #[test]
    fn has_scientific_functions_and_constants() {
        assert_eq!(text("sqrt(2)").as_deref(), Some("1.41421356237"));
        assert_eq!(text("sin(pi/2)").as_deref(), Some("1"));
        assert_eq!(text("cos(pi)").as_deref(), Some("-1"));
        assert_eq!(text("log(1000)").as_deref(), Some("3"));
        assert_eq!(text("ln(e)").as_deref(), Some("1"));
        assert_eq!(text("log2(8)").as_deref(), Some("3"));
        assert_eq!(text("2*π").as_deref(), Some("6.28318530718"));
        assert_eq!(text("SQRT(16) + PI*0").as_deref(), Some("4"));
        assert_eq!(
            text("floor(2.7) + ceil(2.1) + round(2.5) + abs(-1)").as_deref(),
            Some("9")
        );
        for (name, _) in FUNCTIONS {
            assert!(evaluate(&format!("{name}(1)")).is_some(), "{name}");
        }
    }

    #[test]
    fn reads_numbers_with_decimals_and_exponents() {
        assert_eq!(text(".5 + .25").as_deref(), Some("0.75"));
        assert_eq!(text("1e3 + 2.5E-1").as_deref(), Some("1000.25"));
        assert_eq!(
            text("2e * 1").as_deref(),
            None,
            "a number then a constant with nothing between is not read"
        );
        assert_eq!(text("1.2.3 + 1"), None);
        assert_eq!(text(". + 1"), None);
    }

    #[test]
    fn hides_binary_noise_and_switches_to_exponents_for_extremes() {
        assert_eq!(text("0.1 + 0.2").as_deref(), Some("0.3"));
        assert_eq!(text("1/3").as_deref(), Some("0.333333333333"));
        assert_eq!(text("2^60").as_deref(), Some("1.15292150461e18"));
        assert_eq!(text("1/2^30").as_deref(), Some("9.31322574615e-10"));
        assert_eq!(text("123456789 * 1000").as_deref(), Some("123456789000"));
        assert_eq!(text("-1 * 0").as_deref(), Some("0"));
    }

    #[test]
    fn answers_only_what_is_clearly_a_calculation() {
        // Keywords and plain values stay with the search.
        for input in [
            "",
            "42",
            "-5",
            "+5",
            "(5)",
            "pi",
            "e",
            "github",
            "g foo",
            "c++",
            "1-",
            "2fa",
            "ssh user@host",
        ] {
            assert_eq!(evaluate(input), None, "{input:?}");
        }
        // `=` asks for an answer anyway.
        assert_eq!(text("=pi").as_deref(), Some("3.14159265359"));
        assert_eq!(text(" = 42 ").as_deref(), Some("42"));
        assert_eq!(evaluate("=").map(|answer| answer.text), None);
    }

    #[test]
    fn does_not_answer_results_that_are_not_numbers() {
        for input in ["1/0", "sqrt(-1)", "0/0", "ln(0)", "171!", "2.5!", "(-1)!", "10^400"] {
            assert_eq!(evaluate(input), None, "{input:?}");
        }
        assert_eq!(text("170! / 170!").as_deref(), Some("1"));
    }

    #[test]
    fn rejects_unknown_names_and_broken_syntax() {
        for input in [
            "foo(1)",
            "x + 1",
            "1 + (2",
            "1 + 2)",
            "sqrt 4 + 1",
            "1 + * 2",
            "1 $ 2",
            "()",
        ] {
            assert_eq!(evaluate(input), None, "{input:?}");
        }
    }

    #[test]
    fn reads_full_width_and_typographic_operators() {
        assert_eq!(text("１＋２×３").as_deref(), Some("7"));
        assert_eq!(text("１０÷４").as_deref(), Some("2.5"));
        assert_eq!(text("（１　−　３）＊２").as_deref(), Some("-4"));
        assert_eq!(text("＝ｐｉ").as_deref(), Some("3.14159265359"));
    }

    #[test]
    fn keeps_the_expression_as_typed() {
        let answer = evaluate("  = 1 + 1 ").unwrap();
        assert_eq!(answer.expression, "1 + 1");
        assert_eq!(answer.value, 2.0);
    }

    fn shown(input: &str) -> Option<String> {
        evaluate(input).map(|answer| answer.shown())
    }

    #[test]
    fn converts_units_of_each_kind() {
        for (input, expected) in [
            ("10 in to cm", "25.4 cm"),
            ("5 km in mi", "3.10685596119 mi"),
            ("1 nautical mile to km", "1.852 km"),
            ("150 lb to kg", "68.0388555 kg"),
            ("1 ton to kg", "907.18474 kg"),
            ("1 t to kg", "1000 kg"),
            ("72 F to C", "22.2222222222 °C"),
            ("-40 F to C", "-40 °C"),
            ("-5 c to f", "23 °F"),
            ("32 °F to °C", "0 °C"),
            ("-459.67 F to K", "0 K"),
            ("0 K to C", "-273.15 °C"),
            ("1e308 km to mi", "6.21371192237e307 mi"),
            ("1 gal to l", "3.785411784 L"),
            ("1 uk gal to l", "4.54609 L"),
            ("8 fl oz to cups", "1 cup"),
            ("1 acre to m2", "4046.8564224 m²"),
            ("100 sq ft to m^2", "9.290304 m²"),
            ("100 km/h to mph", "62.1371192237 mph"),
            ("20 knots in km/h", "37.04 km/h"),
            ("1 GB to MB", "1000 MB"),
            ("1 GiB to MiB", "1024 MiB"),
            ("1 gib to gb", "1.073741824 GB"),
            ("100 Mb to MB", "12.5 MB"),
            ("90 min to h", "1.5 h"),
            ("2 weeks in days", "14 d"),
        ] {
            assert_eq!(shown(input).as_deref(), Some(expected), "{input:?}");
        }
        // Only noise is taken for 0 degrees.
        assert!(evaluate("32.000000001 F to C").unwrap().value > 5e-10);
    }

    #[test]
    fn a_conversion_takes_a_calculation_and_the_ways_a_number_is_typed() {
        assert_eq!(shown("(3+2) km to mi"), shown("5 km to mi"));
        assert_eq!(shown("2^2 m to cm").as_deref(), Some("400 cm"));
        assert_eq!(shown("1/4 in to mm").as_deref(), Some("6.35 mm"));
        assert_eq!(shown("10in to cm").as_deref(), Some("25.4 cm"));
        assert_eq!(shown("1e3 m TO KM").as_deref(), Some("1 km"));
        assert_eq!(shown("１０　ｉｎ　ｔｏ　ｃｍ").as_deref(), Some("25.4 cm"));
        assert_eq!(shown("＝−４０ Ｆ to C").as_deref(), Some("-40 °C"));
        // `in` is the word that asks and a unit.
        assert_eq!(shown("10 in in cm").as_deref(), Some("25.4 cm"));
        assert_eq!(shown("25.4 cm in in").as_deref(), Some("10 in"));
        assert_eq!(shown("1 in in in").as_deref(), Some("1 in"));
        // The value alone is copied.
        let answer = evaluate("10 in to cm").unwrap();
        assert_eq!((answer.text.as_str(), answer.unit), ("25.4", Some("cm")));
        assert_eq!(evaluate("1+2").unwrap().shown(), "3");
    }

    #[test]
    fn answers_only_a_whole_conversion_between_like_units() {
        for input in [
            // Still being typed.
            "10 in",
            "5 m",
            "10 in to",
            "10 in to c m",
            "km to mi",
            "to cm",
            // Different kinds, and units that are not known.
            "5 km to kg",
            "5 F to m",
            "1 oz to ml",
            "5 parsec to km",
            "5 km to parsec",
            "100 usd in jpy",
            "1 month to days",
            // Searches with these words in them.
            "log in",
            "log in to g",
            "sign in to c",
            "how to tie a tie",
            "in",
            "to",
            "in to in",
            "to in to",
            "2 in 1",
            // Not a number.
            "1/0 km to mi",
            "(3+ km to mi",
        ] {
            assert_eq!(evaluate(input), None, "{input:?}");
        }
    }

    #[test]
    fn refuses_inputs_too_long_or_too_deeply_nested() {
        let long = format!("1{}", "+1".repeat(200));
        assert_eq!(evaluate(&long), None);
        let deep = format!("{}1{}+1", "(".repeat(70), ")".repeat(70));
        assert_eq!(evaluate(&deep), None);
        let signs = format!("{}1+1", "-".repeat(120));
        assert_eq!(evaluate(&signs), None);
        let nested = format!("{}1{}+1", "(".repeat(60), ")".repeat(60));
        assert_eq!(text(&nested).as_deref(), Some("2"));
    }
}
