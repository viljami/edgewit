//! The `coordinates` of `GeoJSON`: a place, or lists of them at some depth.

use serde_json::Value;

use super::Place;
use crate::error::IndexError;

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Coordinates {
    Place(Place),
    List(Vec<Self>),
}

impl Coordinates {
    /// Reads them as both of OpenSearch's parsers do.
    ///
    /// # Errors
    ///
    /// OpenSearch's for what is no number, more than three of them, or places with and without a height.
    pub(super) fn read(value: &Value) -> Result<Self, IndexError> {
        let items = value.as_array().ok_or_else(not_numbers)?;
        match items.first() {
            Some(Value::Null) => {
                return Err(IndexError::illegal_argument(
                    "coordinates cannot contain NULL values)",
                ));
            }
            Some(Value::Array(_)) | None => {}
            Some(_) => return place(items).map(Self::Place),
        }
        let mut list = Vec::with_capacity(items.len());
        for item in items {
            let next = Self::read(item)?;
            if list
                .first()
                .is_some_and(|first: &Self| first.has_height() != next.has_height())
            {
                return Err(IndexError::parse(
                    "Exception parsing coordinates: number of dimensions do not match",
                ));
            }
            list.push(next);
        }
        Ok(Self::List(list))
    }

    fn has_height(&self) -> Option<bool> {
        match self {
            Self::Place(place) => Some(place.z.is_some()),
            Self::List(items) => items.first().and_then(Self::has_height),
        }
    }
}

fn not_numbers() -> IndexError {
    IndexError::parse("geo coordinates must be numbers")
}

fn place(items: &[Value]) -> Result<Place, IndexError> {
    let mut numbers = items.iter().map(|item| match item {
        Value::Number(number) => number.as_f64(),
        _ => None,
    });
    let mut next = || numbers.next().flatten().ok_or_else(not_numbers);
    let (x, y) = (next()?, next()?);
    match items.get(2..) {
        Some([]) | None => Ok(Place { x, y, z: None }),
        Some([_]) => Ok(Place {
            x,
            y,
            z: Some(next()?),
        }),
        Some(_) => Err(IndexError::parse(
            "geo coordinates greater than 3 dimensions are not supported",
        )),
    }
}
