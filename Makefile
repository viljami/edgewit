# Local shortcuts. CI runs the same scripts (.github/scripts/), so a green `make check` predicts green CI.
.PHONY: check lint deny test mutants image e2e oracle oracle-sliced roles clean conductor conductor-status conductor-test

OPENSEARCH_VERSION ?= $(shell grep -m1 "OPENSEARCH_VERSION:" .github/workflows/ci.yml | cut -d '"' -f2)
export OPENSEARCH_VERSION
BASE ?= origin/main

check: lint deny test

lint:
	.github/scripts/lint.sh

deny:
	cargo deny check bans licenses advisories sources
	.github/scripts/check-sources.sh

test:
	cargo test --workspace --exclude edgewit-e2e --locked

# Which tests are weak: breaks the code in small ways and lists the breaks no test notices. FILES are the source files a
# changed test covers; without them, the code this branch changed.
mutants:
ifdef FILES
	.github/scripts/mutants.sh files $(FILES)
else
	.github/scripts/mutants.sh branch $(BASE)
endif

image:
	docker build -t edgewit:local .

# Run the e2e suite against the local image.
e2e: image
	docker rm -f edgewit-e2e >/dev/null 2>&1 || true
	docker run -d --name edgewit-e2e -p 9200:9200 -e DISABLE_SECURITY_PLUGIN=true edgewit:local
	EDGEWIT_URL=http://localhost:9200 EDGEWIT_IMAGE=edgewit:local cargo test -p edgewit-e2e --locked; \
	  status=$$?; docker rm -f edgewit-e2e >/dev/null; exit $$status

# Run the compat tests against real OpenSearch (proves the tests describe real OpenSearch behavior).
oracle:
	docker rm -f opensearch-oracle >/dev/null 2>&1 || true
	docker run -d --name opensearch-oracle -p 9201:9200 -e discovery.type=single-node \
	  -e search.concurrent.max_slice_count=1 \
	  -e DISABLE_SECURITY_PLUGIN=true -e DISABLE_INSTALL_DEMO_CONFIG=true \
	  -e OPENSEARCH_JAVA_OPTS="-Xms512m -Xmx512m" opensearchproject/opensearch:$(OPENSEARCH_VERSION)
	until curl -fs http://localhost:9201/_cluster/health >/dev/null; do sleep 2; done
	EDGEWIT_URL=http://localhost:9201 cargo test -p edgewit-e2e --test compat --locked; \
	  status=$$?; docker rm -f opensearch-oracle >/dev/null; exit $$status

# The concurrent-search compat tests against OpenSearch searching each shard in four slices.
oracle-sliced:
	docker rm -f opensearch-sliced >/dev/null 2>&1 || true
	docker run -d --name opensearch-sliced -p 9203:9200 -e discovery.type=single-node \
	  -e search.concurrent.max_slice_count=4 \
	  -e DISABLE_SECURITY_PLUGIN=true -e DISABLE_INSTALL_DEMO_CONFIG=true \
	  -e OPENSEARCH_JAVA_OPTS="-Xms512m -Xmx512m" opensearchproject/opensearch:$(OPENSEARCH_VERSION)
	until curl -fs http://localhost:9203/_cluster/health >/dev/null; do sleep 2; done
	EDGEWIT_URL=http://localhost:9203 cargo test -p edgewit-e2e --test compat --locked -- agree_with_concurrent_search; \
	  status=$$?; docker rm -f opensearch-sliced >/dev/null; exit $$status

# Check role boundaries of the commits on this branch.
roles:
	.github/scripts/roles.py ci $(BASE) HEAD

clean:
	cargo clean

# agent-studio's `studio` works the GitHub issue queue with the agent roles (docs/workflow.md, "The conductor").
conductor:
	studio run --repo .

conductor-status:
	studio status --repo .

# Unit tests of the role hook and the scripts in .github/scripts.
conductor-test:
	python3 -m unittest discover -s .github/scripts/tests
