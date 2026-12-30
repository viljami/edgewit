//! The body of a `moving_avg`, with the settings of its model.

use edgewit_painless::moving::Season;

use super::{Body, Common};
use crate::{
    aggs::pipeline::{
        Kind, Pipeline,
        averages::{Model, MovingAvg},
    },
    error::{ErrorKind, IndexError},
    java_hash,
    json_tree::{Field, Kind as Json, Node},
    search::given,
};

/// What a body has besides what every pipeline has.
struct Given<'a> {
    window: usize,
    predict: Option<i32>,
    fits: Option<bool>,
    model: Option<&'a str>,
    settings: &'a [Field],
}

pub(super) fn moving_avg(body: &Body<'_>) -> Result<Pipeline, IndexError> {
    let mut common = Common::default();
    let mut given = Given {
        window: 5,
        predict: None,
        fits: None,
        model: None,
        settings: &[],
    };
    for field in body.fields {
        if !given.read(body, field)? && !body.common(&mut common, field)? {
            return Err(unknown(body, field));
        }
    }
    if common.paths.is_empty() {
        return Err(body.missing("buckets_path", "movingAvg "));
    }
    let model = match given.model {
        Some(name) => read_model(body, name, given.settings)?,
        None => Model::Simple,
    };
    if let Model::HoltWinters(season) = model {
        let (window, needed) = (given.window, season.period.wrapping_mul(2));
        if usize::try_from(needed).is_ok_and(|needed| window < needed) {
            return Err(IndexError::illegal_argument(format!(
                "Field [window] must be at least twice as large as the period when using Holt-Winters.  Value provided \
                 was [{window}], which is less than (2*period) == {needed}"
            )));
        }
    }
    let by_default = matches!(model, Model::HoltWinters(_));
    Ok(common.pipeline(Kind::MovingAvg(MovingAvg {
        model,
        window: given.window,
        predict: given
            .predict
            .and_then(|predict| usize::try_from(predict).ok())
            .unwrap_or(0),
        fits: given.fits.unwrap_or(by_default),
    })))
}

impl<'a> Given<'a> {
    /// Takes `field`, if it is one of these.
    fn read(&mut self, body: &Body<'_>, field: &'a Field) -> Result<bool, IndexError> {
        let value = &field.value;
        match (field.name.as_str(), &value.kind) {
            // OpenSearch refuses a text, which Grafana's data source sends.
            ("window", Json::String(number)) if number.parse::<usize>().is_ok_and(|n| n > 0) => {
                self.window = number.parse().unwrap_or(self.window);
            }
            ("window", Json::Number(_)) => {
                let window = usize::try_from(given::int(value)?).ok();
                self.window = window.filter(|window| *window > 0).ok_or_else(|| {
                    // OpenSearch names the other number here.
                    let shown = self.predict.map_or("null".to_owned(), |n| n.to_string());
                    let why = format!(
                        "[window] value must be a positive, non-zero integer.  Value supplied was [{shown}] in [{}].",
                        body.name
                    );
                    IndexError::parsing(why, value.pos)
                })?;
            }
            ("predict", Json::Number(_)) => {
                let predict = given::int(value)?;
                if predict <= 0 {
                    let why = format!(
                        "[predict] value must be a positive integer.  Value supplied was [{predict}] in [{}].",
                        body.name
                    );
                    return Err(IndexError::parsing(why, value.pos));
                }
                self.predict = Some(predict);
            }
            ("minimize", Json::Bool(fits)) => self.fits = Some(*fits),
            ("model", Json::String(name)) => self.model = Some(name),
            ("settings", Json::Object(settings)) => self.settings = settings,
            _ => return Ok(false),
        }
        Ok(true)
    }
}

fn unknown(body: &Body<'_>, field: &Field) -> IndexError {
    let (token, name) = (field.value.token(), body.name);
    let why = match field.value.kind {
        Json::Null => format!("Unexpected token {token} in [{name}]."),
        _ => format!("Unknown key for a {token} in [{name}]: [{}].", field.name),
    };
    IndexError::parsing(why, field.value.pos)
}

/// The model `name` with its `settings`.
fn read_model(body: &Body<'_>, name: &str, settings: &[Field]) -> Result<Model, IndexError> {
    let mut settings = Settings(settings.iter().collect());
    let read = match name {
        "simple" => Ok(Model::Simple),
        "linear" => Ok(Model::Linear),
        "ewma" => settings
            .ratio("alpha", 0.3)
            .map(|alpha| Model::Ewma { alpha }),
        "holt" => settings.holt(),
        "holt_winters" => settings.season(),
        _ => {
            let why = format!("no [moving_avg_model] registered for [{name}]");
            return Err(IndexError::parsing(why, body.node.end));
        }
    };
    let read = read.and_then(|model| settings.is_read().map(|()| model));
    read.map_err(|error| {
        if error.kind == ErrorKind::ParseException {
            return error;
        }
        let why = format!("Could not parse settings for model [{name}].");
        IndexError::parsing(why, body.node.end).with_caused_by(error)
    })
}

/// The settings that nothing has read yet.
struct Settings<'a>(Vec<&'a Field>);

impl<'a> Settings<'a> {
    fn take(&mut self, name: &str) -> Option<&'a Node> {
        let is = |field: &&Field| field.name == name && field.value.kind != Json::Null;
        let at = self.0.iter().rposition(is)?;
        Some(&self.0.remove(at).value)
    }

    fn holt(&mut self) -> Result<Model, IndexError> {
        Ok(Model::Holt {
            alpha: self.ratio("alpha", 0.3)?,
            beta: self.ratio("beta", 0.1)?,
        })
    }

    fn season(&mut self) -> Result<Model, IndexError> {
        let [alpha, beta, gamma] = [
            self.ratio("alpha", 0.3)?,
            self.ratio("beta", 0.1)?,
            self.ratio("gamma", 0.3)?,
        ];
        let period = match self.take("period") {
            None => 1,
            Some(node) if matches!(node.kind, Json::Number(_)) => given::int(node)?,
            Some(node) => return Err(mistyped("period", "an integer", node)),
        };
        let multiplies = match self.take("type") {
            None => false,
            Some(node) => match node.as_str() {
                Some("add") => false,
                Some("mult") => true,
                Some(other) => {
                    return Err(IndexError::of(
                        ErrorKind::ParseException,
                        format!(
                            "failed to parse seasonality type [{other}]. accepted values are [[add, mult]]"
                        ),
                    ));
                }
                None => return Err(mistyped("type", "a String", node)),
            },
        };
        let pads = match self.take("pad").map(|node| (node, &node.kind)) {
            None => multiplies,
            Some((_, Json::Bool(pads))) => *pads,
            Some((node, _)) => return Err(mistyped("pad", "a boolean", node)),
        };
        Ok(Model::HoltWinters(Season {
            alpha,
            beta,
            gamma,
            period,
            multiplies,
            pads,
        }))
    }

    /// A number from 0 to 1.
    fn ratio(&mut self, name: &str, default: f64) -> Result<f64, IndexError> {
        let Some(node) = self.take(name) else {
            return Ok(default);
        };
        if !matches!(node.kind, Json::Number(_)) {
            return Err(mistyped(name, "a double", node));
        }
        let ratio = given::double(node)?;
        if (0.0..=1.0).contains(&ratio) {
            return Ok(ratio);
        }
        let shown = crate::aggs::render::java_double(ratio);
        Err(unread(format!(
            "Parameter [{name}] must be between 0-1 inclusive.  Providedvalue was [{shown}]"
        )))
    }

    /// Refuses what is left.
    fn is_read(&self) -> Result<(), IndexError> {
        let mut names: Vec<&str> = self.0.iter().map(|field| field.name.as_str()).collect();
        if names.is_empty() {
            return Ok(());
        }
        java_hash::in_map_order(&mut names, |name| name);
        Err(unread(format!(
            "Unrecognized parameter(s): [[{}]]",
            names.join(", ")
        )))
    }
}

fn mistyped(name: &str, wanted: &str, node: &Node) -> IndexError {
    let class = match &node.to_value() {
        serde_json::Value::Object(_) => "HashMap",
        value => crate::mapping::java_class(value),
    };
    unread(format!(
        "Parameter [{name}] must be {wanted}, type `{class}` provided instead"
    ))
}

/// Java's `ParseException`, which is no error of OpenSearch's own.
fn unread(why: String) -> IndexError {
    IndexError::of(
        ErrorKind::Thrown(crate::error::Thrown::of("ParseException")),
        why,
    )
}
