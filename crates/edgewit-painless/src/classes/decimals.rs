//! Numbers written with a fixed count of digits, rounded as Java's `Formatter` does it.

/// The digits of `of`, which is not less than 0, and where its decimal point stands among them.
fn digits(of: f64) -> (Vec<u8>, i32) {
    let shown = format!("{of:e}");
    let (number, exponent) = shown.split_once('e').unwrap_or((&shown, "0"));
    let digits = number
        .bytes()
        .filter(u8::is_ascii_digit)
        .map(|digit| digit - b'0')
        .collect();
    (digits, exponent.parse::<i32>().unwrap_or(0) + 1)
}

/// Keeps `count` digits, rounded away from 0 at a half. Says whether a digit came before the others.
fn round(digits: &mut Vec<u8>, count: usize) -> bool {
    let goes_up = digits.get(count).is_some_and(|digit| *digit >= 5);
    digits.resize(count, 0);
    if !goes_up {
        return false;
    }
    for digit in digits.iter_mut().rev() {
        if *digit < 9 {
            *digit += 1;
            return false;
        }
        *digit = 0;
    }
    digits.insert(0, 1);
    true
}

fn text(digits: &[u8]) -> String {
    digits
        .iter()
        .map(|digit| char::from(b'0' + digit))
        .collect()
}

/// `%.nf`
pub(super) fn plain(of: f64, places: usize) -> String {
    let (mut digits, point) = digits(of);
    // Digits before the first one, so that there is always one before the point.
    let before = usize::try_from(1 - point).unwrap_or(0);
    let mut padded = vec![0; before];
    padded.append(&mut digits);
    let mut whole = usize::try_from(point).unwrap_or(0).max(1);
    if round(&mut padded, whole + places) {
        whole += 1;
    }
    let digits = text(&padded);
    if places == 0 {
        return digits;
    }
    format!("{}.{}", &digits[..whole], &digits[whole..])
}

/// `%.ne`
pub(super) fn scientific(of: f64, places: usize) -> String {
    let (mut digits, point) = digits(of);
    let mut exponent = if of > 0.0 { point - 1 } else { 0 };
    if round(&mut digits, places + 1) {
        exponent += 1;
    }
    let digits = text(&digits[..=places]);
    let sign = if exponent < 0 { '-' } else { '+' };
    let exponent = exponent.abs();
    if places == 0 {
        return format!("{digits}e{sign}{exponent:02}");
    }
    format!("{}.{}e{sign}{exponent:02}", &digits[..1], &digits[1..])
}

/// `%.ng`
pub(super) fn general(of: f64, precision: usize) -> String {
    let precision = precision.max(1);
    let (mut digits, point) = digits(of);
    let point = point + i32::from(round(&mut digits, precision));
    if of > 0.0 && (point < -3 || i64::from(point) > i64::try_from(precision).unwrap_or(0)) {
        return scientific(of, precision - 1);
    }
    let whole = if of > 0.0 { point } else { 1 };
    let places = i64::try_from(precision).unwrap_or(0) - i64::from(whole);
    plain(of, usize::try_from(places).unwrap_or(0))
}

/// A comma after every third digit before the point.
pub(super) fn grouped(of: &str) -> String {
    let whole = of
        .find(|letter: char| !letter.is_ascii_digit())
        .unwrap_or(of.len());
    let mut grouped = String::new();
    for (at, digit) in of[..whole].chars().enumerate() {
        if at > 0 && (whole - at).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    grouped + &of[whole..]
}
