//! What the relatives of BERT call the parts of a layer.

/// The names of the parts of a layer, in the order in which they are used.
#[derive(Debug)]
pub struct Family {
    /// What is before the number of a layer.
    pub layers: &'static str,
    /// Whether all layers are the same one.
    pub is_shared: bool,
    /// What each piece looks for, what it has to offer, and what it passes on.
    pub query: &'static str,
    pub key: &'static str,
    pub value: &'static str,
    /// What brings the answers of all heads together.
    pub together: &'static str,
    pub first_norm: &'static str,
    pub up: &'static str,
    pub down: &'static str,
    pub second_norm: &'static str,
}

/// BERT, and with the same names `RoBERTa` and ELECTRA.
const BERT: Family = Family {
    layers: "encoder.layer.",
    is_shared: false,
    query: "attention.self.query",
    key: "attention.self.key",
    value: "attention.self.value",
    together: "attention.output.dense",
    first_norm: "attention.output.LayerNorm",
    up: "intermediate.dense",
    down: "output.dense",
    second_norm: "output.LayerNorm",
};

const MPNET: Family = Family {
    query: "attention.attn.q",
    key: "attention.attn.k",
    value: "attention.attn.v",
    together: "attention.attn.o",
    first_norm: "attention.LayerNorm",
    ..BERT
};

const DISTILBERT: Family = Family {
    layers: "transformer.layer.",
    is_shared: false,
    query: "attention.q_lin",
    key: "attention.k_lin",
    value: "attention.v_lin",
    together: "attention.out_lin",
    first_norm: "sa_layer_norm",
    up: "ffn.lin1",
    down: "ffn.lin2",
    second_norm: "output_layer_norm",
};

const ALBERT: Family = Family {
    layers: "encoder.albert_layer_groups.0.albert_layers.",
    is_shared: true,
    query: "attention.query",
    key: "attention.key",
    value: "attention.value",
    together: "attention.dense",
    first_norm: "attention.LayerNorm",
    up: "ffn",
    down: "ffn_output",
    second_norm: "full_layer_layer_norm",
};

/// The families.
pub const FAMILIES: [Family; 4] = [BERT, MPNET, DISTILBERT, ALBERT];
