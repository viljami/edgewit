//! One server `compare` measures, and the URLs and request bodies its API takes.

use crate::{quickwit, workload};

/// Which API a server speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Api {
    /// OpenSearch's own, which Edgewit implements too.
    OpenSearch,
    /// Quickwit's index API plus its Elasticsearch-compatible `_bulk`, `_search` and `_count`.
    Quickwit,
}

/// One server to measure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub name: String,
    pub url: String,
    pub api: Api,
    /// The Docker container it runs in, for memory and disk; `None` skips those.
    pub container: Option<String>,
    /// Its data directory inside the container.
    pub data_dir: String,
    /// Query string appended to every measured `_search`, such as OpenSearch's `?request_cache=false`: repeating
    /// one search 50 times would otherwise measure a cache lookup, not the search.
    pub search_params: String,
}

impl Target {
    /// The three servers `compare` knows, at the ports `bench/compare/docker-compose.yaml` publishes.
    #[must_use]
    pub fn defaults() -> Vec<Self> {
        vec![
            Self {
                name: "edgewit".to_owned(),
                url: "http://localhost:9200".to_owned(),
                api: Api::OpenSearch,
                container: None,
                data_dir: "/data".to_owned(),
                search_params: String::new(),
            },
            Self {
                name: "opensearch".to_owned(),
                url: "http://localhost:9201".to_owned(),
                api: Api::OpenSearch,
                container: None,
                data_dir: "/usr/share/opensearch/data".to_owned(),
                search_params: "?request_cache=false".to_owned(),
            },
            Self {
                name: "quickwit".to_owned(),
                url: "http://localhost:9202".to_owned(),
                api: Api::Quickwit,
                container: None,
                data_dir: "/quickwit/qwdata".to_owned(),
                search_params: String::new(),
            },
        ]
    }

    /// The workload index under the OpenSearch-style API.
    #[must_use]
    pub fn index_url(&self) -> String {
        match self.api {
            Api::OpenSearch => format!("{}/{}", self.url, workload::INDEX),
            Api::Quickwit => format!("{}{}/{}", self.url, quickwit::ELASTIC, workload::INDEX),
        }
    }

    /// The `_search` URL with the target's search parameters.
    #[must_use]
    pub fn search_url(&self) -> String {
        format!("{}/_search{}", self.index_url(), self.search_params)
    }

    /// Where to delete the index, and where and what to send to create it again.
    #[must_use]
    pub fn create_index(&self) -> (String, String, String) {
        match self.api {
            Api::OpenSearch => (self.index_url(), self.index_url(), workload::index_body()),
            Api::Quickwit => (
                format!("{}/api/v1/indexes/{}", self.url, workload::INDEX),
                format!("{}/api/v1/indexes", self.url),
                quickwit::index_body(),
            ),
        }
    }

    /// One corpus line as this server indexes it.
    ///
    /// # Errors
    ///
    /// A line Quickwit's copy cannot parse.
    pub fn document(&self, line: String) -> Result<String, String> {
        match self.api {
            Api::OpenSearch => Ok(line),
            Api::Quickwit => quickwit::document(&line),
        }
    }

    /// A search body as this server reads it.
    #[must_use]
    pub fn search_body(&self, body: &str) -> String {
        match self.api {
            Api::OpenSearch => body.to_owned(),
            Api::Quickwit => quickwit::search_body(body),
        }
    }
}

#[cfg(test)]
mod tests;
