# Local shortcuts. CI runs the same scripts (.github/scripts/), so a green `make check` predicts green CI.
.PHONY: check lint deny test image e2e oracle roles clean

OPENSEARCH_VERSION ?= $(shell grep -m1 "OPENSEARCH_VERSION:" .github/workflows/ci.yml | cut -d '"' -f2)
export OPENSEARCH_VERSION
BASE ?= origin/factory

check: lint deny test

lint:
	.github/scripts/lint.sh

deny:
	cargo deny check bans licenses advisories sources
	cargo deny check --config deny-dev.toml sources

test:
	cargo test --workspace --exclude edgewit-e2e --locked

image:
	docker build -t edgewit:local .

# Run the e2e suite against the local image.
e2e: image
	docker rm -f edgewit-e2e >/dev/null 2>&1 || true
	docker run -d --name edgewit-e2e -p 9200:9200 edgewit:local
	EDGEWIT_URL=http://localhost:9200 cargo test -p edgewit-e2e --locked; \
	  status=$$?; docker rm -f edgewit-e2e >/dev/null; exit $$status

# Run the compat tests against real OpenSearch (proves the tests describe real OpenSearch behavior).
oracle:
	docker rm -f opensearch-oracle >/dev/null 2>&1 || true
	docker run -d --name opensearch-oracle -p 9201:9200 -e discovery.type=single-node \
	  -e DISABLE_SECURITY_PLUGIN=true -e DISABLE_INSTALL_DEMO_CONFIG=true \
	  -e OPENSEARCH_JAVA_OPTS="-Xms512m -Xmx512m" opensearchproject/opensearch:$(OPENSEARCH_VERSION)
	until curl -fs http://localhost:9201/_cluster/health >/dev/null; do sleep 2; done
	EDGEWIT_URL=http://localhost:9201 cargo test -p edgewit-e2e --test compat --locked; \
	  status=$$?; docker rm -f opensearch-oracle >/dev/null; exit $$status

# Check role boundaries of the commits on this branch.
roles:
	.github/scripts/roles.py ci $(BASE) HEAD

clean:
	cargo clean
