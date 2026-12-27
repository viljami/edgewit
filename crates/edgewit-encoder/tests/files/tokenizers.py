"""Makes tokenizers.json: small tokenizers, and what Hugging Face's `tokenizers` makes of texts with them.

    python tokenizers.py <directory>

With tokenizers 0.22 and sentencepiece."""

import base64, io, json, sys
import sentencepiece
from sentencepiece import sentencepiece_model_pb2 as proto
from tokenizers import Regex, Tokenizer, models, normalizers, pre_tokenizers, processors

MARKS = ["[PAD]", "[UNK]", "[CLS]", "[SEP]"]
WORDS = "the motor is hot un ##touch ##able ##s a ##b cafe caf ##é ice 東 京 . , ' ! - x ##x 1 ½ [ ] cl ##s ø i ##̇".split()


def charsmap():
    """The table of a model that writes a few characters in another way."""
    open("/tmp/rules.tsv", "w").write("FB01\t66 69\n2460\t31\nFF21\t41\n65 301\tE9\n3000\t20\n")
    model = io.BytesIO()
    sentencepiece.SentencePieceTrainer.train(
        sentence_iterator=iter(["the motor is hot", "a cafe"] * 50),
        model_writer=model,
        vocab_size=24,
        hard_vocab_limit=False,
        normalization_rule_tsv="/tmp/rules.tsv",
        minloglevel=2,
    )
    read = proto.ModelProto()
    read.ParseFromString(model.getvalue())
    return base64.b64encode(read.normalizer_spec.precompiled_charsmap).decode()


def bert(lowercase, **options):
    vocab = {word: at for at, word in enumerate(MARKS + list(dict.fromkeys(WORDS)))}
    made = Tokenizer(models.WordPiece(vocab, unk_token="[UNK]", max_input_chars_per_word=12))
    made.normalizer = normalizers.BertNormalizer(lowercase=lowercase, **options)
    made.pre_tokenizer = pre_tokenizers.BertPreTokenizer()
    made.post_processor = processors.TemplateProcessing(
        single="[CLS] $A [SEP]", special_tokens=[("[CLS]", 2), ("[SEP]", 3)]
    )
    made.add_special_tokens(MARKS)
    made.enable_truncation(12)
    return made


PIECES = [
    ("<s>", 0.0),
    ("<pad>", 0.0),
    ("</s>", 0.0),
    ("<unk>", 0.0),
    ("▁the", -3.0),
    ("▁", -3.5),
    ("m", -6.0),
    ("o", -5.0),
    ("t", -5.0),
    ("or", -4.0),
    ("▁mo", -5.5),
    ("tor", -4.5),
    ("▁motor", -7.0),
    ("h", -6.0),
    ("ot", -4.6),
    ("▁hot", -6.5),
    ("s", -4.0),
    ("e", -4.2),
    ("fi", -6.0),
    ("1", -6.0),
    ("A", -7.0),
    ("é", -7.0),
    ("c", -6.0),
    ("a", -5.0),
    ("f", -6.0),
    ("▁caf", -8.0),
    ("東京", -8.0),
    ('"', -7.0),
    (".", -4.0),
]


def unigram(steps, words):
    made = Tokenizer(models.Unigram(PIECES, unk_id=3, byte_fallback=False))
    made.normalizer = normalizers.Sequence(steps)
    made.pre_tokenizer = words
    made.post_processor = processors.TemplateProcessing(
        single="<s> $A </s>", special_tokens=[("<s>", 0), ("</s>", 2)]
    )
    made.add_special_tokens(["<s>", "<pad>", "</s>", "<unk>"])
    return made


TEXTS = [
    "",
    " ",
    "The motor is hot.",
    "untouchables",
    "UNTOUCHABLE, a-x!",
    "a\tb\nx\r\x00 \u200bx\x85x\ufffd",
    "café Cafe\u0301 CAFÉ",
    "東京 hot東",
    "[SEP] the[CLS]x [cls]",
    "xxxxxxxxxxxxx xx",
    "½ 1",
    "the the the the the the the the the the the the the the",
    "\u0378 İ ø",
    "ﬁt ①Ａ e\u0301",
    "  hot  motor ",
    "zzz hotz z",
    "``the'' motor",
    "▁hot",
    "<s>hot</s> the",
    "東京\u3000the",
    "हिs",
]
table = normalizers.Precompiled(base64.b64decode(charsmap()))
metaspace = pre_tokenizers.Metaspace(replacement="▁", prepend_scheme="always")
KINDS = {
    "bert": bert(True),
    "bert with its accents": bert(True, strip_accents=False),
    "bert as written": bert(False, handle_chinese_chars=False, clean_text=False),
    "multilingual": unigram(
        [table, normalizers.Replace(Regex(" {2,}"), " ")],
        pre_tokenizers.Sequence([pre_tokenizers.WhitespaceSplit(), metaspace]),
    ),
    "albert": unigram(
        [
            normalizers.Replace("``", '"'),
            normalizers.Replace("''", '"'),
            normalizers.NFKD(),
            normalizers.StripAccents(),
            normalizers.Lowercase(),
            table,
        ],
        metaspace,
    ),
    "marks at the first word only": unigram(
        [normalizers.Strip(), normalizers.NFKC()],
        pre_tokenizers.Metaspace(replacement="▁", prepend_scheme="first"),
    ),
    "words in one piece": unigram(
        [normalizers.NFC()], pre_tokenizers.Metaspace(replacement="▁", prepend_scheme="never", split=False)
    ),
}
json.dump(
    {
        name: {
            "tokenizer": json.loads(made.to_str()),
            "texts": [[text, made.encode(text).ids] for text in TEXTS],
        }
        for name, made in KINDS.items()
    },
    open(f"{sys.argv[1]}/tokenizers.json", "w"),
    ensure_ascii=False,
)
