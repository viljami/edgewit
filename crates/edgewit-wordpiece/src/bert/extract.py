"""Makes uncased.bin or multilingual.bin from OpenSearch's analyzers `bert-uncased` and `mbert-uncased`:

    python3 extract.py bert-uncased.zip uncased.bin
    python3 extract.py mbert-uncased.zip multilingual.bin

The archives are in ml-algorithms/src/main/resources/analysis/ of github.com/opensearch-project/ml-commons.
"""

import json
import struct
import sys
import zipfile
import zlib

with zipfile.ZipFile(sys.argv[1]) as archive:
    vocabulary = json.loads(archive.read("tokenizer.json"))["model"]["vocab"]
    weights = json.loads(archive.read("idf.json"))

# The number of a piece is that of its line.
pieces = sorted(vocabulary, key=vocabulary.get)
assert [vocabulary[piece] for piece in pieces] == list(range(len(pieces)))
lines = "\n".join(pieces).encode()
numbers = [struct.pack("<f", weights.get(piece, 1.0)) for piece in pieces]
planes = b"".join(bytes(number[at] for number in numbers) for at in range(4))
with open(sys.argv[2], "wb") as out:
    out.write(zlib.compress(struct.pack("<I", len(lines)) + lines + planes, 9))
