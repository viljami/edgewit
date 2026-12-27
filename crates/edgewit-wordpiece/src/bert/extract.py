"""Makes uncased.bin from OpenSearch's analyzer `bert-uncased`:

    python3 extract.py bert-uncased.zip uncased.bin

The archive is ml-algorithms/src/main/resources/analysis/bert-uncased.zip of github.com/opensearch-project/ml-commons.
"""

import json
import struct
import sys
import zipfile
import zlib

with zipfile.ZipFile(sys.argv[1]) as archive:
    vocabulary = json.loads(archive.read("tokenizer.json"))["model"]["vocab"]
    weights = json.loads(archive.read("idf.json"))

# In this order the file is smallest.
pieces = sorted(vocabulary)
lines = "\n".join(pieces).encode()
numbers = [struct.pack("<f", weights.get(piece, 1.0)) for piece in pieces]
planes = b"".join(bytes(number[at] for number in numbers) for at in range(4))
with open(sys.argv[2], "wb") as out:
    out.write(zlib.compress(struct.pack("<I", len(lines)) + lines + planes, 9))
