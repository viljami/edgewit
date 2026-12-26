"""Makes the models of the tests that compare two texts, a few KB each with random weights, and rankers.json: what PyTorch
says to them.

    python /elsewhere/rankers.py <directory with the files of models.py>

(tokenizers.py here would hide the library of that name.)

With what models.py needs."""

import io, json, sys, warnings, zipfile

warnings.filterwarnings("ignore")
import torch
from tokenizers import Tokenizer
from transformers import (
    AlbertConfig,
    AlbertForSequenceClassification,
    BertConfig,
    BertForSequenceClassification,
    DistilBertConfig,
    DistilBertForSequenceClassification,
    ElectraConfig,
    ElectraForSequenceClassification,
    MPNetConfig,
    MPNetForSequenceClassification,
    RobertaConfig,
    RobertaForSequenceClassification,
)

OUT = sys.argv[1]
TOKENIZER = zipfile.ZipFile(f"{OUT}/bert-onnx.zip").read("tokenizer.json").decode()
tok = Tokenizer.from_str(TOKENIZER)
LONG = "the " * 19
PAIRS = [
    ("motor too hot", "the engine is overheating"),
    ("motor too hot", "water in the cellar."),
    ("motor", ""),
    ("smoke alarm", LONG),
    (LONG, "battery low"),
    (LONG, LONG),
]
common = dict(vocab_size=tok.get_vocab_size(), pad_token_id=1, bos_token_id=0, eos_token_id=2)
b = dict(hidden_size=8, num_hidden_layers=1, num_attention_heads=2, intermediate_size=12)
one = dict(num_labels=1)
# The model, whether it has kinds of texts, and whether its answer is brought between 0 and 1.
KINDS = {
    "bert": (BertForSequenceClassification(BertConfig(**common, **b, **one, max_position_embeddings=20)), True, False),
    "roberta": (
        RobertaForSequenceClassification(
            RobertaConfig(**common, **b, num_labels=2, max_position_embeddings=22, type_vocab_size=1)
        ),
        False,
        False,
    ),
    "distilbert": (
        DistilBertForSequenceClassification(
            DistilBertConfig(**common, **one, dim=8, n_layers=1, n_heads=2, hidden_dim=12, max_position_embeddings=20)
        ),
        False,
        False,
    ),
    "mpnet": (MPNetForSequenceClassification(MPNetConfig(**common, **b, **one, max_position_embeddings=22)), False, True),
    "albert": (
        AlbertForSequenceClassification(AlbertConfig(**common, **b, **one, embedding_size=4, max_position_embeddings=20)),
        True,
        False,
    ),
    "electra": (
        ElectraForSequenceClassification(
            ElectraConfig(**common, **b, **one, embedding_size=4, max_position_embeddings=20)
        ),
        True,
        True,
    ),
}


class Logits(torch.nn.Module):
    def __init__(s, model, is_sigmoid):
        super().__init__()
        s.model, s.is_sigmoid = model, is_sigmoid

    def forward(s, *inputs):
        names = ["input_ids", "attention_mask", "token_type_ids"]
        logits = s.model(**dict(zip(names, inputs)), return_dict=False)[0]
        return torch.sigmoid(logits) if s.is_sigmoid else logits


torch.manual_seed(7)
answers = {}
for kind, (model, types, is_sigmoid) in KINDS.items():
    model = model.eval()
    model.config._attn_implementation = "eager"
    with torch.no_grad():
        for p in model.parameters():
            p.mul_(12).add_(0.02 * torch.randn_like(p)) if p.dim() > 1 else p.add_(0.1 * torch.randn_like(p))
    whole = Logits(model, is_sigmoid).eval()

    def inputs(pair):
        e = tok.encode(*pair)
        lists = [e.ids, e.attention_mask] + ([e.type_ids] if types else [])
        return tuple(torch.tensor([each]) for each in lists)

    ex = inputs(PAIRS[0])
    names = ["input_ids", "attention_mask", "token_type_ids"][: len(ex)]
    graph = io.BytesIO()
    axes = {n: {0: "batch", 1: "sequence"} for n in names}
    torch.onnx.export(whole, ex, graph, input_names=names, output_names=["output"], dynamic_axes=axes, opset_version=17)
    script, small = io.BytesIO(), io.BytesIO()
    torch.jit.save(torch.jit.trace(whole, ex, check_trace=False), script)
    # What only a debugger reads is most of the file.
    with zipfile.ZipFile(script) as old, zipfile.ZipFile(small, "w") as new:
        for n in old.namelist():
            if not n.endswith(".debug_pkl"):
                new.writestr(n, old.read(n))
    for name, data in [("onnx", graph), ("torch", small)]:
        end = {"onnx": "onnx", "torch": "pt"}[name]
        with zipfile.ZipFile(f"{OUT}/ranker-{kind}-{name}.zip", "w", zipfile.ZIP_DEFLATED) as z:
            z.writestr(f"{kind}.{end}", data.getvalue())
            z.writestr("tokenizer.json", TOKENIZER)
    with torch.no_grad():
        answers[kind] = [{"pair": pair, "scores": whole(*inputs(pair))[0].tolist()} for pair in PAIRS]
json.dump(answers, open(f"{OUT}/rankers.json", "w"), indent=1)
