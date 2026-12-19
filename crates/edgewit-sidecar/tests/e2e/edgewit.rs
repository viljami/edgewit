//! An Edgewit of the test's own, from `EDGEWIT_IMAGE`, that the test can `kill -9`.

use std::{collections::BTreeMap, time::Duration};

use reqwest::Client;
use serde_json::{Value, json};
use tokio::time::{Instant, sleep};

use crate::docker::{Container, free_port};

/// The published Edgewit image; `EDGEWIT_IMAGE` overrides it, for example with a local build.
const IMAGE: &str = "ghcr.io/viljami/edgewit:latest";
const STARTUP: Duration = Duration::from_mins(1);

pub struct Edgewit {
    pub container: Container,
    pub url: String,
    client: Client,
}

impl Edgewit {
    /// Starts Edgewit on a free port and creates `index` with a strict mapping of `n` (long) and `source` (keyword).
    pub async fn start(index: &str) -> Self {
        let port = free_port();
        let container = Container::run(
            "edgewit",
            &[
                "-e".to_owned(),
                format!("EDGEWIT_BIND=127.0.0.1:{port}"),
                "-e".to_owned(),
                "DISABLE_SECURITY_PLUGIN=true".to_owned(),
                std::env::var("EDGEWIT_IMAGE").unwrap_or_else(|_| IMAGE.to_owned()),
            ],
        )
        .await;
        let edgewit = Self {
            container,
            url: format!("http://127.0.0.1:{port}"),
            client: Client::new(),
        };
        edgewit.wait_until_green().await;
        let created = edgewit
            .client
            .put(format!("{}/{index}", edgewit.url))
            .json(&json!({"mappings": {"dynamic": "strict", "properties": {
                "n": {"type": "long"}, "source": {"type": "keyword"},
            }}}))
            .send()
            .await
            .unwrap();
        assert_eq!(created.status(), 200, "{}", created.text().await.unwrap());
        edgewit
    }

    /// `kill -9`, then a start that recovers from the WAL.
    pub async fn crash_and_restart(&self) {
        self.container.kill().await;
        self.container.start().await;
        self.wait_until_green().await;
    }

    async fn wait_until_green(&self) {
        let started = Instant::now();
        loop {
            let health = self
                .client
                .get(format!("{}/_cluster/health", self.url))
                .send()
                .await;
            if let Ok(health) = health
                && health.status() == 200
                && health.json::<Value>().await.unwrap()["status"] != "red"
            {
                return;
            }
            assert!(
                started.elapsed() < STARTUP,
                "Edgewit did not start\n{}",
                self.container.logs().await
            );
            sleep(Duration::from_millis(200)).await;
        }
    }

    /// The searchable document count, after a refresh; `None` while Edgewit does not answer.
    pub async fn count(&self, index: &str) -> Option<u64> {
        self.client
            .post(format!("{}/{index}/_refresh", self.url))
            .send()
            .await
            .ok()?;
        let count = self
            .client
            .get(format!("{}/{index}/_count", self.url))
            .send()
            .await
            .ok()?;
        count.json::<Value>().await.ok()?["count"].as_u64()
    }

    /// Each document's `n` and how many times it was written (its `_version`), by `_id`.
    pub async fn documents(&self, index: &str) -> BTreeMap<String, (i64, u64)> {
        let search = self
            .client
            .post(format!("{}/{index}/_search", self.url))
            .json(&json!({"size": 10_000, "version": true, "query": {"match_all": {}}}))
            .send()
            .await
            .unwrap()
            .json::<Value>()
            .await
            .unwrap();
        search["hits"]["hits"]
            .as_array()
            .unwrap_or_else(|| panic!("{search}"))
            .iter()
            .map(|hit| {
                (
                    hit["_id"].as_str().unwrap().to_owned(),
                    (
                        hit["_source"]["n"].as_i64().unwrap(),
                        hit["_version"].as_u64().unwrap(),
                    ),
                )
            })
            .collect()
    }
}
