"""Makes the models that the tests load, a few KB each with random weights, and answers.json: what PyTorch says to them.

    python models.py <directory>

With Python 3.11, pytorch 2.3, transformers 4.44, sentence-transformers 3.0, onnx and numpy 1."""

import json, sys, zipfile, os, warnings, io

warnings.filterwarnings("ignore")
import torch
from tokenizers import Tokenizer, models, normalizers, pre_tokenizers, processors
from transformers import (
    BertConfig,
    BertModel,
    RobertaConfig,
    RobertaModel,
    DistilBertConfig,
    DistilBertModel,
    MPNetConfig,
    MPNetModel,
    AlbertConfig,
    AlbertModel,
)

OUT = sys.argv[1]
os.makedirs(OUT, exist_ok=True)
WORDS = "the a motor is too hot to touch after an hour smoke alarm battery low engine over ##heat ##ing water in cellar 1 2 . , ?".split()


def tokenizer(cls, sep, pad, unk):
    vocab = {t: i for i, t in enumerate([cls, pad, sep, unk] + WORDS)}
    t = Tokenizer(models.WordPiece(vocab, unk_token=unk))
    t.normalizer = normalizers.BertNormalizer(lowercase=True)
    t.pre_tokenizer = pre_tokenizers.BertPreTokenizer()
    t.post_processor = processors.TemplateProcessing(
        single=f"{cls} $A {sep}", pair=f"{cls} $A {sep} $B:1 {sep}:1", special_tokens=[(cls, 0), (sep, 2)]
    )
    t.enable_truncation(16)
    return t


TEXTS = [
    "Motor too hot to touch.",
    "the engine is overheating",
    "water",
    "",
    "the the the the the the the the the the the the the the the the the the the",
]
V = 4 + len(WORDS)
common = dict(vocab_size=V, pad_token_id=1, bos_token_id=0, eos_token_id=2)
b = dict(hidden_size=8, num_hidden_layers=2, num_attention_heads=2, intermediate_size=12)
KINDS = {
    "bert": (BertConfig(**common, **b, max_position_embeddings=20), BertModel, True),
    "roberta": (
        RobertaConfig(**common, **b, max_position_embeddings=22, type_vocab_size=1, layer_norm_eps=1e-5),
        RobertaModel,
        False,
    ),
    "distilbert": (
        DistilBertConfig(**common, dim=8, n_layers=2, n_heads=2, hidden_dim=12, max_position_embeddings=20),
        DistilBertModel,
        False,
    ),
    "mpnet": (MPNetConfig(**common, **b, max_position_embeddings=22), MPNetModel, False),
    "albert": (AlbertConfig(**common, **b, embedding_size=4, max_position_embeddings=20), AlbertModel, True),
}


class Pooling(torch.nn.Module):
    def __init__(s, mode):
        super().__init__()
        s.mode = mode

    def forward(s, f):
        t, m = f["token_embeddings"], f["attention_mask"]
        if s.mode == "cls":
            f["sentence_embedding"] = t[:, 0]
            return f
        m = m.unsqueeze(-1).expand(t.size()).float()
        f["sentence_embedding"] = torch.sum(t * m, 1) / torch.clamp(m.sum(1), min=1e-9)
        return f


torch.manual_seed(7)
answers = {}
for kind, (config, cls, types) in KINDS.items():
    config._attn_implementation = "sdpa" if kind == "bert" else "eager"
    model = cls(config).eval()
    with torch.no_grad():
        for p in model.parameters():
            p.mul_(12).add_(0.02 * torch.randn_like(p)) if p.dim() > 1 else p.add_(0.1 * torch.randn_like(p))
    tok = tokenizer("[CLS]", "[SEP]", "[PAD]", "[UNK]")
    names = ["input_ids", "attention_mask"] + (["token_type_ids"] if types else [])

    def inputs(text):
        e = tok.encode(text)
        a = [torch.tensor([e.ids]), torch.tensor([e.attention_mask])]
        return dict(zip(names, a + ([torch.tensor([e.type_ids])] if types else [])))

    ex = inputs(TEXTS[0])

    class Plain(torch.nn.Module):
        def __init__(s):
            super().__init__()
            s.m = model

    # ONNX as transformers exported it: the last hidden state, then the pooler's
    axes = {n: {0: "batch", 1: "sequence"} for n in names}
    model.config.return_dict = False
    buf = f"/tmp/{kind}.onnx"
    torch.onnx.export(
        model,
        (ex,),
        buf,
        input_names=names,
        output_names=["output_0"],
        dynamic_axes={**axes, "output_0": {0: "batch", 1: "sequence"}},
        opset_version=17,
    )
    tj = tok.to_str()
    with zipfile.ZipFile(f"{OUT}/{kind}-onnx.zip", "w", zipfile.ZIP_DEFLATED) as z:
        z.write(buf, f"{kind}.onnx")
        z.writestr("tokenizer.json", tj)
    model.config.return_dict = True
    from sentence_transformers import SentenceTransformer
    from sentence_transformers.models import Pooling as P, Normalize, Transformer, Dense

    d = f"/tmp/hf-{kind}"
    model.save_pretrained(d, safe_serialization=True)
    from transformers import PreTrainedTokenizerFast

    PreTrainedTokenizerFast(
        tokenizer_object=tok,
        cls_token="[CLS]",
        sep_token="[SEP]",
        pad_token="[PAD]",
        unk_token="[UNK]",
        model_max_length=16,
        model_input_names=names,
    ).save_pretrained(d)
    t = Transformer(d, max_seq_length=16)
    mode = {"distilbert": "cls"}.get(kind, "mean")
    mods = [t, P(8, pooling_mode=mode)]
    if kind == "distilbert":
        mods.append(Dense(8, 5, activation_function=torch.nn.Tanh()))
    if kind != "roberta":
        mods.append(Normalize())
    st = SentenceTransformer(modules=mods, device="cpu").eval()
    traced = torch.jit.trace(st, ({k: v for k, v in ex.items()},), strict=False, check_trace=False)
    f = f"/tmp/{kind}.pt"
    torch.jit.save(traced, f)
    small = io.BytesIO()
    # What only a debugger reads is most of the file.
    with zipfile.ZipFile(f) as old, zipfile.ZipFile(small, "w") as new:
        for n in old.namelist():
            if not n.endswith(".debug_pkl"):
                new.writestr(n, old.read(n))
    with zipfile.ZipFile(f"{OUT}/{kind}-torch.zip", "w", zipfile.ZIP_DEFLATED) as z:
        z.writestr(f"{kind}.pt", small.getvalue())
        z.writestr("tokenizer.json", tj)
    a = []
    with torch.no_grad():
        for text in TEXTS:
            i = inputs(text)
            h = model(**i).last_hidden_state[0]
            a.append(
                {
                    "text": text,
                    "first": h[0].tolist(),
                    "mean": h.mean(0).tolist(),
                    "sentence": traced(dict(i))["sentence_embedding"][0].tolist(),
                }
            )
    answers[kind] = a
json.dump(answers, open(f"{OUT}/answers.json", "w"), indent=1)
