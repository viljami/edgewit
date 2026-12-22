"""Writes 1,000 events to a missing index with opensearch-py's bulk helper."""
import sys

from opensearchpy import OpenSearch, helpers

url, index = sys.argv[1:]
client = OpenSearch(url)
events = ({"_index": index, "_source": {"message": f"event {n}", "n": n}} for n in range(1000))
written, _ = helpers.bulk(client, events)
assert written == 1000, written
