//! `MovingFunctions`, which only the scripts of a `moving_fn` have.

use super::{
    Done, Listed,
    given::{double, int, items, truth},
};
use crate::{
    fault::{Fault, null, thrown},
    moving::{self, Season},
    value::Value,
};

pub(super) const CLASSES: &[Listed] = &[Listed {
    name: "org.opensearch.search.aggregations.pipeline.MovingFunctions",
    within: Some("moving-function"),
    has: &[
        ("static double max(double[])", |_, of| {
            Ok(Value::Double(moving::max(&numbers(of, "array")?)))
        }),
        ("static double min(double[])", |_, of| {
            Ok(Value::Double(moving::min(&numbers(of, "array")?)))
        }),
        ("static double sum(double[])", |_, of| {
            of_all(of, moving::sum)
        }),
        ("static double stdDev(double[],double)", |_, of| {
            let average = double(of, 1)?;
            of_all(of, |values| moving::std_dev(values, average))
        }),
        ("static double unweightedAvg(double[])", |_, of| {
            of_all(of, moving::unweighted_avg)
        }),
        ("static double linearWeightedAvg(double[])", |_, of| {
            of_all(of, moving::linear_weighted_avg)
        }),
        ("static double ewma(double[],double)", |_, of| {
            let alpha = double(of, 1)?;
            of_all(of, |values| moving::ewma(values, alpha))
        }),
        ("static double holt(double[],double,double)", |_, of| {
            let (alpha, beta) = (double(of, 1)?, double(of, 2)?);
            of_all(of, |values| moving::holt(values, alpha, beta))
        }),
        (
            "static double holtWinters(double[],double,double,double,int,boolean)",
            |_, of| holt_winters(of),
        ),
    ],
    ..Listed::PLAIN
}];

/// The numbers of an array, which Java calls by a `name`.
fn numbers(of: &[Value], name: &str) -> Result<Vec<f64>, Fault> {
    if of.first().is_none_or(Value::is_null) {
        let why = format!("Cannot read the array length because \"{name}\" is null");
        return Err(thrown("NullPointerException", why));
    }
    let items = items(of, 0)?;
    let numbers = items.iter().map(|item| item.as_double().ok_or_else(null));
    numbers.collect()
}

fn of_all(of: &[Value], make: impl Fn(&[f64]) -> f64) -> Done {
    Ok(Value::Double(make(&numbers(of, "values")?)))
}

fn holt_winters(of: &[Value]) -> Done {
    let values = numbers(of, "values")?;
    let given = int(of, 4)?;
    let is_known = values.iter().any(|value| !value.is_nan());
    if values.is_empty() || given <= 0 && !is_known {
        return Ok(Value::Double(f64::NAN));
    }
    let Ok(period) = usize::try_from(given) else {
        let why = format!("Index {given} out of bounds for length {}", values.len());
        return Err(thrown("ArrayIndexOutOfBoundsException", why));
    };
    if period == 0 {
        return Err(thrown("ArithmeticException", "/ by zero"));
    }
    let season = Season {
        alpha: double(of, 1)?,
        beta: double(of, 2)?,
        gamma: double(of, 3)?,
        period,
        multiplies: truth(of, 5)?,
    };
    let forecast = season.forecast(&values).ok_or_else(|| {
        let (needed, count) = (given.wrapping_mul(2), values.len());
        let why = format!(
            "Holt-Winters aggregation requires at least (2 * period == 2 * {given} == {needed}) data-points to function.  \
             Only [{count}] were provided."
        );
        thrown("IllegalArgumentException", why)
    })?;
    Ok(Value::Double(forecast))
}
