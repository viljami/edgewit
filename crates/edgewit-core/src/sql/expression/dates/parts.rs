//! `EXTRACT(part FROM date)`: a part of a date, or several after each other as one number (`DAY_HOUR`: `3110`).

use jiff::civil::DateTime;

use super::super::eval::Bad;

/// The part of `at` that `name` names, or `None` for a name that is no part.
pub fn extract(name: &str, at: DateTime) -> Option<i64> {
    let micros = i64::from(at.subsec_nanosecond() / 1000);
    let (day, hour, minute, second) = (
        i64::from(at.day()),
        i64::from(at.hour()),
        i64::from(at.minute()),
        i64::from(at.second()),
    );
    let clock = [day, hour, minute, second];
    // The parts of the clock from one to another, two digits each.
    let joined = |parts: &[i64]| parts.iter().fold(0, |sum, part| sum * 100 + part);
    let fine = |parts: &[i64]| joined(parts) * 1_000_000 + micros;
    let month = i64::from(at.month());
    Some(match name.to_ascii_uppercase().as_str() {
        "MICROSECOND" => micros,
        "SECOND" => second,
        "MINUTE" => minute,
        "HOUR" => hour,
        "DAY" => day,
        "WEEK" => i64::from(at.date().iso_week_date().week()),
        "MONTH" => month,
        "QUARTER" => (month + 2) / 3,
        "YEAR" => i64::from(at.year()),
        "SECOND_MICROSECOND" => fine(&clock[3..]),
        "MINUTE_MICROSECOND" => fine(&clock[2..]),
        "HOUR_MICROSECOND" => fine(&clock[1..]),
        "DAY_MICROSECOND" => fine(&clock),
        "MINUTE_SECOND" => joined(&clock[2..]),
        "HOUR_SECOND" => joined(&clock[1..]),
        "DAY_SECOND" => joined(&clock),
        "HOUR_MINUTE" => joined(&clock[1..3]),
        "DAY_MINUTE" => joined(&clock[..3]),
        "DAY_HOUR" => joined(&clock[..2]),
        "YEAR_MONTH" => i64::from(at.year()) * 100 + month,
        _ => return None,
    })
}

/// The error for a name that is no unit of time.
pub fn unknown(name: &str) -> Bad {
    Bad {
        kind: "IllegalArgumentException",
        message: format!(
            "No enum constant com.alibaba.druid.sql.dialect.mysql.ast.expr.MySqlIntervalUnit.{}",
            name.to_ascii_uppercase()
        ),
    }
}

#[cfg(test)]
mod tests;
