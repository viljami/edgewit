//! Generated shapes: a fixed pseudo-random corpus of points, lines, areas with and without holes, rectangles and
//! collections, and a fixed pseudo-random set of `geo_shape` queries over it in each relation. The places have three
//! decimals, so that no two shapes merely touch: there OpenSearch's answer depends on how it cuts an area into triangles.
//!
//! Each snapshot line is one shape and the ids it finds.
//! <https://docs.opensearch.org/3.10/query-dsl/geo-and-xy/geoshape/>

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{
    generated::Random,
    index::delete_index_quietly,
    shapes::{found, index},
};

/// Sixteen directions, counterclockwise from the east, in thousandths.
const DIRECTIONS: [[i64; 2]; 16] = [
    [1000, 0],
    [924, 383],
    [707, 707],
    [383, 924],
    [0, 1000],
    [-383, 924],
    [-707, 707],
    [-924, 383],
    [-1000, 0],
    [-924, -383],
    [-707, -707],
    [-383, -924],
    [0, -1000],
    [383, -924],
    [707, -707],
    [924, -383],
];

/// A place in thousandths of a degree.
type Place = [i64; 2];

fn within(random: &mut Random, reach: i64) -> i64 {
    let below = usize::try_from(2 * reach).unwrap();
    i64::try_from(random.below(below)).unwrap() - reach
}

fn near(random: &mut Random, [x, y]: Place, reach: i64) -> Place {
    [x + within(random, reach), y + within(random, reach)]
}

fn degrees(places: &[Place]) -> Value {
    let text = |thousandths: i64| -> Value {
        let sign = if thousandths < 0 { "-" } else { "" };
        let (whole, rest) = (thousandths.abs() / 1000, thousandths.abs() % 1000);
        serde_json::from_str(&format!("{sign}{whole}.{rest:03}")).unwrap()
    };
    json!(
        places
            .iter()
            .map(|[x, y]| json!([text(*x), text(*y)]))
            .collect::<Vec<_>>()
    )
}

/// A ring around `centre` that does not cross itself, its first place at the end again.
fn ring(random: &mut Random, [x, y]: Place, reach: i64) -> Vec<Place> {
    let mut places = Vec::new();
    for (at, [east, north]) in DIRECTIONS.iter().enumerate() {
        // At least one place in each quarter.
        if at % 4 == 0 || random.chance(40) {
            let far = reach * 2 / 5 + (within(random, reach) + reach) * 3 / 10;
            places.push([x + far * east / 1000, y + far * north / 1000]);
        }
    }
    places.push(places[0]);
    places
}

fn area(random: &mut Random, centre: Place, reach: i64) -> Value {
    let mut outer = ring(random, centre, reach);
    if random.chance(30) {
        outer.reverse();
    }
    if random.chance(30) {
        let [x, y] = centre;
        let [west, east, south, north] = [x - reach, x + reach, y - reach, y + reach];
        let square = [
            [west, south],
            [east, south],
            [east, north],
            [west, north],
            [west, south],
        ];
        return json!([
            degrees(&square),
            degrees(&ring(random, centre, reach * 7 / 10))
        ]);
    }
    json!([degrees(&outer)])
}

fn shape(random: &mut Random) -> Value {
    let centre = near(random, [0, 0], 10_000);
    let reach = 5_000 + within(random, 4_000);
    let mut line = |count| {
        let places: Vec<Place> = (0..count).map(|_| near(random, centre, reach)).collect();
        degrees(&places)
    };
    match centre[0].rem_euclid(9) {
        0 => json!({"type": "point", "coordinates": line(1)[0]}),
        1 => json!({"type": "multipoint", "coordinates": line(3)}),
        2 => json!({"type": "linestring", "coordinates": line(4)}),
        3 => json!({"type": "multilinestring", "coordinates": [line(2), line(3)]}),
        4 => {
            let other = near(random, centre, 2 * reach);
            json!({"type": "multipolygon", "coordinates": [area(random, centre, reach), area(random, other, reach)]})
        }
        5 => {
            let [x, y] = centre;
            json!({"type": "envelope", "coordinates": degrees(&[[x - reach, y + reach], [x + reach, y - reach]])})
        }
        6 => json!({"type": "geometrycollection", "geometries": [shape(random), shape(random)]}),
        _ => json!({"type": "polygon", "coordinates": area(random, centre, reach)}),
    }
}

#[tokio::test]
async fn generated_shapes_match_opensearch() {
    let mut random = Random(0x5eed_0187);
    let ids: Vec<String> = (0..150).map(|id| id.to_string()).collect();
    let documents: Vec<_> = ids
        .iter()
        .map(|id| (id.as_str(), json!({"s": shape(&mut random)})))
        .collect();
    let name = index(json!({"s": {"type": "geo_shape"}}), documents).await;
    let mut lines = Vec::new();
    for at in 0..30 {
        let shape = if at % 6 == 0 {
            let centre = near(&mut random, [0, 0], 10_000);
            let radius = format!("{}km", random.between(50, 700));
            json!({"type": "circle", "coordinates": degrees(&[centre])[0], "radius": radius})
        } else {
            shape(&mut random)
        };
        for relation in ["intersects", "disjoint", "within", "contains"] {
            let query = json!({"geo_shape": {"s": {"shape": shape, "relation": relation}}});
            lines.push(format!(
                "{relation} {shape} => {}",
                found(&name, &query).await
            ));
        }
    }
    delete_index_quietly(&name).await;
    assert_json_snapshot!(lines);
}
