//! One server `compare` measures, and the URLs and request bodies its API takes.

use crate::{
    quickwit,
    workload::{self, Layout},
};

/// Which API a server speaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Api {
    /// OpenSearch's own, which Edgewit implements too, and Elasticsearch for what `compare` sends.
    OpenSearch,
    /// Quickwit's index API plus its Elasticsearch-compatible `_bulk`, `_search` and `_count`.
    Quickwit,
}

/// One server to measure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub name: String,
    /// Its base URL, or one for each node of a cluster to spread requests over.
    pub nodes: Vec<String>,
    pub api: Api,
    /// The Docker container it runs in, for memory and disk; `None` skips those.
    pub container: Option<String>,
    /// Its data directory inside the container.
    pub data_dir: String,
    /// Query string appended to every measured `_search`, such as `?request_cache=false`: repeating one
    /// search 50 times would otherwise measure a cache lookup, not the search.
    pub search_params: String,
}

impl Target {
    /// The four servers `compare` knows, at the ports `bench/compare/docker-compose.yaml` publishes.
    #[must_use]
    pub fn defaults() -> Vec<Self> {
        vec![
            Self {
                name: "edgewit".to_owned(),
                nodes: vec!["http://localhost:9200".to_owned()],
                api: Api::OpenSearch,
                container: None,
                data_dir: "/data".to_owned(),
                search_params: "?request_cache=false".to_owned(),
            },
            Self {
                name: "opensearch".to_owned(),
                nodes: vec!["http://localhost:9201".to_owned()],
                api: Api::OpenSearch,
                container: None,
                data_dir: "/usr/share/opensearch/data".to_owned(),
                search_params: "?request_cache=false".to_owned(),
            },
            Self {
                name: "quickwit".to_owned(),
                nodes: vec!["http://localhost:9202".to_owned()],
                api: Api::Quickwit,
                container: None,
                data_dir: "/quickwit/qwdata".to_owned(),
                search_params: String::new(),
            },
            Self {
                name: "elasticsearch".to_owned(),
                nodes: vec!["http://localhost:9203".to_owned()],
                api: Api::OpenSearch,
                container: None,
                data_dir: "/usr/share/elasticsearch/data".to_owned(),
                search_params: "?request_cache=false".to_owned(),
            },
        ]
    }

    /// The first node, for requests that go to one.
    #[must_use]
    pub fn url(&self) -> &str {
        self.nodes.first().map_or("", String::as_str)
    }

    /// The workload index under the OpenSearch-style API of `node`.
    #[must_use]
    pub fn index_url(&self, node: &str) -> String {
        match self.api {
            Api::OpenSearch => format!("{node}/{}", workload::INDEX),
            Api::Quickwit => format!("{node}{}/{}", quickwit::ELASTIC, workload::INDEX),
        }
    }

    /// The `_search` URL of `node` with the target's search parameters.
    #[must_use]
    pub fn search_url(&self, node: &str) -> String {
        format!("{}/_search{}", self.index_url(node), self.search_params)
    }

    /// Where to delete the index, and where and what to send to create it again.
    #[must_use]
    pub fn create_index(&self, layout: Layout) -> (String, String, String) {
        match self.api {
            Api::OpenSearch => {
                let url = self.index_url(self.url());
                (url.clone(), url, workload::index_body(layout))
            }
            Api::Quickwit => (
                format!("{}/api/v1/indexes/{}", self.url(), workload::INDEX),
                format!("{}/api/v1/indexes", self.url()),
                quickwit::index_body(layout.kind),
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
