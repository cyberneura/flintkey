//! Unit conversion for the calculator's row (`10 in to cm`, `72 F in C`).
//!
//! Only units with a fixed factor: no currencies (they need rates from the network), no months or years (their
//! length varies). Where a spelling means more than one unit, the choice is in the table below and in the
//! Calculator section of `docs/design.md`.

/// What a unit measures. Only units of the same kind convert into each other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Length,
    Mass,
    Temperature,
    Volume,
    Area,
    Speed,
    Data,
    Time,
}

/// A unit: `base = (value - zero) * factor`, where `base` is the kind's base unit (m, kg, °C, L, m², m/s, byte, s).
#[derive(Debug, PartialEq)]
pub struct Unit {
    kind: Kind,
    /// Shown after the converted value.
    pub symbol: &'static str,
    /// The spellings read. One with a capital letter is read only as written; the others in any case.
    names: &'static [&'static str],
    factor: f64,
    /// The value at which the base unit is zero. Not 0 only for temperatures.
    zero: f64,
}

const fn unit(kind: Kind, symbol: &'static str, factor: f64, names: &'static [&'static str]) -> Unit {
    Unit {
        kind,
        symbol,
        names,
        factor,
        zero: 0.0,
    }
}

const INCH: f64 = 0.0254;
const FOOT: f64 = 0.3048;
const YARD: f64 = 0.9144;
const MILE: f64 = 1609.344;
const POUND: f64 = 0.45359237;
/// The US liquid gallon in litres (231 cubic inches).
const US_GALLON: f64 = 3.785411784;
/// The imperial (UK) gallon in litres.
const UK_GALLON: f64 = 4.54609;
const KIBI: f64 = 1024.0;

use Kind::{Area, Data, Length, Mass, Speed, Temperature, Time, Volume};

#[rustfmt::skip]
const UNITS: &[Unit] = &[
    unit(Length, "nm", 1e-9, &["nm", "nanometer", "nanometers", "nanometre", "nanometres"]),
    unit(Length, "µm", 1e-6, &["um", "µm", "μm", "micron", "microns", "micrometer", "micrometers", "micrometre", "micrometres"]),
    unit(Length, "mm", 1e-3, &["mm", "millimeter", "millimeters", "millimetre", "millimetres"]),
    unit(Length, "cm", 1e-2, &["cm", "centimeter", "centimeters", "centimetre", "centimetres"]),
    unit(Length, "m", 1.0, &["m", "meter", "meters", "metre", "metres"]),
    unit(Length, "km", 1e3, &["km", "kilometer", "kilometers", "kilometre", "kilometres"]),
    unit(Length, "in", INCH, &["in", "inch", "inches"]),
    unit(Length, "ft", FOOT, &["ft", "foot", "feet"]),
    unit(Length, "yd", YARD, &["yd", "yard", "yards"]),
    unit(Length, "mi", MILE, &["mi", "mile", "miles"]),
    unit(Length, "nmi", 1852.0, &["nmi", "nautical mile", "nautical miles"]),

    unit(Mass, "mg", 1e-6, &["mg", "milligram", "milligrams"]),
    unit(Mass, "g", 1e-3, &["g", "gram", "grams"]),
    unit(Mass, "kg", 1.0, &["kg", "kilogram", "kilograms"]),
    unit(Mass, "t", 1e3, &["t", "tonne", "tonnes", "metric ton", "metric tons"]),
    unit(Mass, "oz", POUND / 16.0, &["oz", "ounce", "ounces"]),
    unit(Mass, "lb", POUND, &["lb", "lbs", "pound", "pounds"]),
    unit(Mass, "st", POUND * 14.0, &["st", "stone", "stones"]),
    unit(Mass, "US ton", POUND * 2000.0, &["ton", "tons", "us ton", "us tons", "short ton", "short tons"]),
    unit(Mass, "UK ton", POUND * 2240.0, &["uk ton", "uk tons", "long ton", "long tons"]),

    unit(Temperature, "°C", 1.0, &["c", "°c", "℃", "celsius"]),
    Unit { kind: Temperature, symbol: "°F", names: &["f", "°f", "℉", "fahrenheit"], factor: 5.0 / 9.0, zero: 32.0 },
    Unit { kind: Temperature, symbol: "K", names: &["k", "kelvin", "kelvins"], factor: 1.0, zero: 273.15 },

    unit(Volume, "mL", 1e-3, &["ml", "milliliter", "milliliters", "millilitre", "millilitres", "cc", "cm3"]),
    unit(Volume, "cL", 1e-2, &["cl", "centiliter", "centiliters", "centilitre", "centilitres"]),
    unit(Volume, "dL", 0.1, &["dl", "deciliter", "deciliters", "decilitre", "decilitres"]),
    unit(Volume, "L", 1.0, &["l", "liter", "liters", "litre", "litres"]),
    unit(Volume, "m³", 1e3, &["m3", "cubic meter", "cubic meters", "cubic metre", "cubic metres"]),
    unit(Volume, "in³", INCH * INCH * INCH * 1e3, &["in3", "cu in", "cubic inch", "cubic inches"]),
    unit(Volume, "ft³", FOOT * FOOT * FOOT * 1e3, &["ft3", "cu ft", "cubic foot", "cubic feet"]),
    unit(Volume, "tsp", US_GALLON / 768.0, &["tsp", "teaspoon", "teaspoons"]),
    unit(Volume, "tbsp", US_GALLON / 256.0, &["tbsp", "tablespoon", "tablespoons"]),
    unit(Volume, "fl oz", US_GALLON / 128.0, &["fl oz", "floz", "fluid ounce", "fluid ounces", "us fl oz"]),
    unit(Volume, "cup", US_GALLON / 16.0, &["cup", "cups"]),
    unit(Volume, "pt", US_GALLON / 8.0, &["pt", "pint", "pints", "us pt", "us pint", "us pints"]),
    unit(Volume, "qt", US_GALLON / 4.0, &["qt", "quart", "quarts", "us qt", "us quart", "us quarts"]),
    unit(Volume, "gal", US_GALLON, &["gal", "gallon", "gallons", "us gal", "us gallon", "us gallons"]),
    unit(Volume, "UK fl oz", UK_GALLON / 160.0, &["uk fl oz", "imp fl oz", "imperial fl oz"]),
    unit(Volume, "UK pt", UK_GALLON / 8.0, &["uk pt", "uk pint", "uk pints", "imp pt", "imperial pint", "imperial pints"]),
    unit(Volume, "UK gal", UK_GALLON, &["uk gal", "uk gallon", "uk gallons", "imp gal", "imperial gallon", "imperial gallons"]),

    unit(Area, "mm²", 1e-6, &["mm2", "sq mm"]),
    unit(Area, "cm²", 1e-4, &["cm2", "sq cm"]),
    unit(Area, "m²", 1.0, &["m2", "sq m", "sqm", "square meter", "square meters", "square metre", "square metres"]),
    unit(Area, "km²", 1e6, &["km2", "sq km", "square kilometer", "square kilometers", "square kilometre", "square kilometres"]),
    unit(Area, "in²", INCH * INCH, &["in2", "sq in", "square inch", "square inches"]),
    unit(Area, "ft²", FOOT * FOOT, &["ft2", "sq ft", "sqft", "square foot", "square feet"]),
    unit(Area, "yd²", YARD * YARD, &["yd2", "sq yd", "square yard", "square yards"]),
    unit(Area, "mi²", MILE * MILE, &["mi2", "sq mi", "square mile", "square miles"]),
    unit(Area, "ha", 1e4, &["ha", "hectare", "hectares"]),
    unit(Area, "acre", 4840.0 * YARD * YARD, &["acre", "acres"]),

    unit(Speed, "m/s", 1.0, &["m/s"]),
    unit(Speed, "km/h", 1.0 / 3.6, &["km/h", "kmh", "kph"]),
    unit(Speed, "mph", MILE / 3600.0, &["mph", "mi/h"]),
    unit(Speed, "ft/s", FOOT, &["ft/s"]),
    unit(Speed, "kn", 1852.0 / 3600.0, &["kn", "kt", "kts", "knot", "knots"]),

    // `mb` in any other case than `Mb` is a megabyte: that is what a file size typed in lowercase means.
    unit(Data, "bit", 0.125, &["b", "bit", "bits"]),
    unit(Data, "B", 1.0, &["B", "byte", "bytes"]),
    unit(Data, "kbit", 125.0, &["Kb", "kbit", "kbits", "kilobit", "kilobits"]),
    unit(Data, "Mbit", 125e3, &["Mb", "mbit", "mbits", "megabit", "megabits"]),
    unit(Data, "Gbit", 125e6, &["Gb", "gbit", "gbits", "gigabit", "gigabits"]),
    unit(Data, "Tbit", 125e9, &["Tb", "tbit", "tbits", "terabit", "terabits"]),
    unit(Data, "kB", 1e3, &["kb", "kilobyte", "kilobytes"]),
    unit(Data, "MB", 1e6, &["mb", "megabyte", "megabytes"]),
    unit(Data, "GB", 1e9, &["gb", "gigabyte", "gigabytes"]),
    unit(Data, "TB", 1e12, &["tb", "terabyte", "terabytes"]),
    unit(Data, "PB", 1e15, &["pb", "petabyte", "petabytes"]),
    unit(Data, "KiB", KIBI, &["kib", "kibibyte", "kibibytes"]),
    unit(Data, "MiB", KIBI * KIBI, &["mib", "mebibyte", "mebibytes"]),
    unit(Data, "GiB", KIBI * KIBI * KIBI, &["gib", "gibibyte", "gibibytes"]),
    unit(Data, "TiB", KIBI * KIBI * KIBI * KIBI, &["tib", "tebibyte", "tebibytes"]),
    unit(Data, "PiB", KIBI * KIBI * KIBI * KIBI * KIBI, &["pib", "pebibyte", "pebibytes"]),

    unit(Time, "ns", 1e-9, &["ns", "nanosecond", "nanoseconds"]),
    unit(Time, "µs", 1e-6, &["us", "µs", "μs", "microsecond", "microseconds"]),
    unit(Time, "ms", 1e-3, &["ms", "millisecond", "milliseconds"]),
    unit(Time, "s", 1.0, &["s", "sec", "secs", "second", "seconds"]),
    unit(Time, "min", 60.0, &["min", "mins", "minute", "minutes"]),
    unit(Time, "h", 3600.0, &["h", "hr", "hrs", "hour", "hours"]),
    unit(Time, "d", 86400.0, &["d", "day", "days"]),
    unit(Time, "wk", 604800.0, &["wk", "wks", "week", "weeks"]),
];

/// The unit `text` spells, whole. `m²` and `m^2` are read as `m2`.
fn find(text: &str) -> Option<&'static Unit> {
    let words: Vec<&str> = text.split_whitespace().collect();
    let spelled = words
        .join(" ")
        .replace('²', "2")
        .replace('³', "3")
        .replace("^2", "2")
        .replace("^3", "3");
    let named = |name: &str| UNITS.iter().find(|unit| unit.names.contains(&name));
    named(&spelled).or_else(|| named(&spelled.to_ascii_lowercase()))
}

/// A conversion as typed: the value's text, its unit and the unit asked for.
#[derive(Debug, PartialEq)]
pub struct Request<'a> {
    pub value: &'a str,
    pub from: &'static Unit,
    pub to: &'static Unit,
}

/// The ways to read `text` as `<value> <unit> to|in <unit>`, likeliest first. The value is not read here: it is
/// anything in front of a unit, and only the caller can tell whether it is a number (`log in to g` is not one).
pub fn requests(text: &str) -> impl Iterator<Item = Request<'_>> {
    // `in` is also a unit: the last `to` or `in` with a unit after it is the one that asks (`10 in in cm`).
    words(text)
        .rev()
        .filter(|(_, word)| word.eq_ignore_ascii_case("to") || word.eq_ignore_ascii_case("in"))
        .filter_map(|(at, word)| Some((&text[..at], find(&text[at + word.len()..])?)))
        .flat_map(|(source, to)| {
            // The longest unit first: `5 fl oz` is not `5 fl` ounces.
            source.char_indices().skip(1).filter_map(move |(at, _)| {
                let from = find(&source[at..])?;
                (from.kind == to.kind).then_some(Request {
                    value: &source[..at],
                    from,
                    to,
                })
            })
        })
}

/// The words of `text` with their byte positions.
fn words(text: &str) -> impl DoubleEndedIterator<Item = (usize, &str)> {
    text.split_whitespace()
        .map(move |word| (word.as_ptr() as usize - text.as_ptr() as usize, word))
}

/// `value` of `from` in `to`. Both are of the same kind (see [`requests`]).
pub fn convert(value: f64, from: &Unit, to: &Unit) -> f64 {
    if from == to {
        return value;
    }
    // The ratio first: going through the base unit could overflow where the answer does not (`1e308 km to mi`).
    let converted = (value - from.zero) * (from.factor / to.factor) + to.zero;
    // Taking the zeros off and adding them leaves noise of about 1e-13 where the answer is 0 (`-459.67 F to K`).
    if from.kind == Kind::Temperature && converted.abs() < 1e-12 {
        return 0.0;
    }
    converted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_spelling_means_two_units_and_none_is_unreachable() {
        for unit in UNITS {
            for name in unit.names {
                assert_eq!(find(name), Some(unit), "{name}");
            }
            assert!(
                find(unit.symbol) == Some(unit),
                "the symbol shown is read back: {}",
                unit.symbol
            );
        }
    }

    #[test]
    fn a_unit_with_a_capital_is_read_as_written_and_the_rest_in_any_case() {
        assert_eq!(find("KM").unwrap().symbol, "km");
        assert_eq!(find("Fl  Oz").unwrap().symbol, "fl oz");
        assert_eq!(find("Mb").unwrap().symbol, "Mbit");
        for bytes in ["mb", "MB", "mB"] {
            assert_eq!(find(bytes).unwrap().symbol, "MB", "{bytes}");
        }
        assert_eq!(find("b").unwrap().symbol, "bit");
        assert_eq!(find("B").unwrap().symbol, "B");
        assert_eq!(find("m^2"), find("m²"));
        assert_eq!(find(""), None);
        assert_eq!(find("usd"), None);
    }
}
