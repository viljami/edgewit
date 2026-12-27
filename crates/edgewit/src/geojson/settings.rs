//! The cluster settings of uploads: how much a shape may have (`plugins.geospatial.geojson.*`).

/// The most points of a line, or of one ring of a polygon.
pub const POINTS: &str = "plugins.geospatial.geojson.max_coordinates_per_geo";

/// The most holes of a polygon.
pub const HOLES: &str = "plugins.geospatial.geojson.max_holes_per_polygon";

/// The most shapes in one of many.
pub const SHAPES: &str = "plugins.geospatial.geojson.max_multi_geometries";

/// How deep a `GeometryCollection` may lie in others.
pub const DEPTH: &str = "plugins.geospatial.geojson.max_geometry_collection_nested_depth";
