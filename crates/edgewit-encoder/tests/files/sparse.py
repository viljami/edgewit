"""Makes the models of the tests that find words, a few KB each with random weights, and sparse.json: what PyTorch says to
them.

    python /elsewhere/sparse.py <directory with the files of models.py>

(tokenizers.py here would hide the library of that name.)

With what models.py needs. The end of each model is that of the ones that OpenSearch publishes:
https://github.com/opensearch-project/opensearch-py-ml/blob/main/opensearch_py_ml/ml_models/sparse_encoding_model.py"""

import io, json, sys, warnings, zipfile

warnings.filterwarnings("ignore")
import torch
from tokenizers import Tokenizer
from transformers import (
    BertConfig,
    BertForMaskedLM,
    DistilBertConfig,
    DistilBertForMaskedLM,
    RobertaConfig,
    RobertaForMaskedLM,
)

OUT = sys.argv[1]
bare = json.loads(zipfile.ZipFile(f"{OUT}/bert-onnx.zip").read("tokenizer.json"))
vocab = bare["model"]["vocab"]
marks = [next(token for token, id in vocab.items() if id == at) for at in range(4)]
bare["added_tokens"] = [
    dict(id=at, content=mark, single_word=False, lstrip=False, rstrip=False, normalized=False, special=True)
    for at, mark in enumerate(marks)
]
TOKENIZER = json.dumps(bare)
tok = Tokenizer.from_str(TOKENIZER)
TEXTS = ["Motor too hot to touch.", "the engine is overheating", "water", "", "the " * 19]
common = dict(vocab_size=tok.get_vocab_size(), pad_token_id=1, bos_token_id=0, eos_token_id=2)
b = dict(hidden_size=8, num_hidden_layers=1, num_attention_heads=2, intermediate_size=12)
# The model, how often the logarithm is taken, and the share of the largest weight below which words are dropped.
KINDS = {
    "bert": (BertForMaskedLM(BertConfig(**common, **b, max_position_embeddings=20)), 1, 0),
    "distilbert": (
        DistilBertForMaskedLM(
            DistilBertConfig(**common, dim=8, n_layers=1, n_heads=2, hidden_dim=12, max_position_embeddings=20)
        ),
        2,
        0.3,
    ),
    "roberta": (
        RobertaForMaskedLM(RobertaConfig(**common, **b, max_position_embeddings=22, type_vocab_size=1)),
        1,
        0.5,
    ),
}


class Sparse(torch.nn.Module):
    def __init__(s, model, logs, ratio):
        super().__init__()
        s.backbone_model, s.logs, s.ratio = model, logs, ratio

    def forward(s, input_ids, attention_mask):
        result = s.backbone_model(input_ids=input_ids, attention_mask=attention_mask, return_dict=False)[0]
        values, _ = torch.max(result * attention_mask.unsqueeze(-1), dim=1)
        if s.logs == 1:
            values = torch.log(1 + torch.relu(values))
        else:
            values = torch.log(1 + torch.log(1 + torch.relu(values)))
        values[:, [0, 1, 2, 3]] = 0
        most = values.max(dim=-1)[0].unsqueeze(1) * s.ratio
        return values * (values > most)


class Named(torch.nn.Module):
    """As OpenSearch calls a script: with named inputs."""

    def __init__(s, whole):
        super().__init__()
        s.whole = whole

    def forward(s, input):
        return {"output": s.whole(input["input_ids"], input["attention_mask"])}


torch.manual_seed(11)
answers = {}
for kind, (model, logs, ratio) in KINDS.items():
    model = model.eval()
    model.config._attn_implementation = "eager"
    with torch.no_grad():
        for p in model.parameters():
            p.mul_(12).add_(0.02 * torch.randn_like(p)) if p.dim() > 1 else p.add_(0.1 * torch.randn_like(p))
    whole = Sparse(model, logs, ratio).eval()

    def inputs(text):
        e = tok.encode(text)
        return torch.tensor([e.ids]), torch.tensor([e.attention_mask])

    ex = inputs(TEXTS[0])
    names = ["input_ids", "attention_mask"]
    graph = io.BytesIO()
    axes = {n: {0: "batch", 1: "sequence"} for n in names}
    torch.onnx.export(whole, ex, graph, input_names=names, output_names=["output"], dynamic_axes=axes, opset_version=17)
    script, small = io.BytesIO(), io.BytesIO()
    named = torch.jit.trace(Named(whole).eval(), dict(zip(names, ex)), strict=False, check_trace=False)
    torch.jit.save(named, script)
    # What only a debugger reads is most of the file.
    with zipfile.ZipFile(script) as old, zipfile.ZipFile(small, "w") as new:
        for n in old.namelist():
            if not n.endswith(".debug_pkl"):
                new.writestr(n, old.read(n))
    for name, data in [("onnx", graph), ("torch", small)]:
        end = {"onnx": "onnx", "torch": "pt"}[name]
        with zipfile.ZipFile(f"{OUT}/sparse-{kind}-{name}.zip", "w", zipfile.ZIP_DEFLATED) as z:
            z.writestr(f"{kind}.{end}", data.getvalue())
            z.writestr("tokenizer.json", TOKENIZER)

    def words(text):
        with torch.no_grad():
            row = whole(*inputs(text))[0]
        return {tok.id_to_token(at): row[at].item() for at in row.nonzero()[:, 0].tolist()}

    answers[kind] = [{"text": text, "words": words(text)} for text in TEXTS]
json.dump(answers, open(f"{OUT}/sparse.json", "w"), indent=1)
