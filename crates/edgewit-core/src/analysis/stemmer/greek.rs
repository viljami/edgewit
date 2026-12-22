//! Greek, after Lucene 10.6: under the Apache licence 2.0, copyright The Apache Software Foundation. The words are in
//! lower case, without accents and with one form of sigma.

use super::rules::{Rule, apply, without};

const VOWELS: &[char] = &['α', 'ε', 'η', 'ι', 'ο', 'υ', 'ω'];
const VOWELS_WITHOUT_Y: &[char] = &['α', 'ε', 'η', 'ι', 'ο', 'ω'];

/// Takes the first of `endings` that fits off a longer word, and puts `back` after some stems.
///
/// A list of words is one text, with spaces between them.
struct Step {
    endings: &'static str,
    back: &'static str,
    /// Letters after which it is put back.
    after: &'static [char],
    /// Whole stems after which it is.
    words: &'static str,
    /// Ends of stems after which it is.
    tails: &'static str,
}

/// Words that lose an ending of their own.
const WORDS: [Rule; 39] = [
    (0, "καθεστωτοσ", "καθεστ"),
    (0, "καθεστωτων", "καθεστ"),
    (0, "γεγονοτοσ", "γεγον"),
    (0, "γεγονοτων", "γεγον"),
    (0, "καθεστωτα", "καθεστ"),
    (0, "τατογιου", "τατο"),
    (0, "τατογιων", "τατο"),
    (0, "γεγονοτα", "γεγον"),
    (0, "καθεστωσ", "καθεστ"),
    (0, "σκαγιου", "σκα"),
    (0, "σκαγιων", "σκα"),
    (0, "ολογιου", "ολο"),
    (0, "ολογιων", "ολο"),
    (0, "κρεατοσ", "κρε"),
    (0, "κρεατων", "κρε"),
    (0, "περατοσ", "περ"),
    (0, "περατων", "περ"),
    (0, "τερατοσ", "τερ"),
    (0, "τερατων", "τερ"),
    (0, "τατογια", "τατο"),
    (0, "γεγονοσ", "γεγον"),
    (0, "φαγιου", "φα"),
    (0, "φαγιων", "φα"),
    (0, "σογιου", "σο"),
    (0, "σογιων", "σο"),
    (0, "σκαγια", "σκα"),
    (0, "ολογια", "ολο"),
    (0, "κρεατα", "κρε"),
    (0, "περατα", "περ"),
    (0, "τερατα", "τερ"),
    (0, "φαγια", "φα"),
    (0, "σογια", "σο"),
    (0, "φωτοσ", "φω"),
    (0, "φωτων", "φω"),
    (0, "κρεασ", "κρε"),
    (0, "περασ", "περ"),
    (0, "τερασ", "τερ"),
    (0, "φωτα", "φω"),
    (0, "φωσ", "φω"),
];

/// Stems that lose `-αδεσ` and `-αδων` whole.
const PEOPLE: &str = "οκ μαμ μαν μπαμπ πατερ γιαγι νταντ κυρ θει πεθερ";

const NOUNS: [Step; 5] = [
    Step {
        endings: "εδεσ εδων",
        back: "εδ",
        after: &[],
        words: "",
        tails: "οπ ιπ εμπ υπ γηπ δαπ κρασπ μιλ",
    },
    Step {
        endings: "ουδεσ ουδων",
        back: "ουδ",
        after: &[],
        words: "",
        tails: "αρκ καλιακ πεταλ λιχ πλεξ σκ σ φλ φρ βελ λουλ χν σπ τραγ φε",
    },
    Step {
        endings: "εωσ εων",
        back: "ε",
        after: &[],
        words: "θ δ ελ γαλ ν π ιδ παρ",
        tails: "",
    },
    Step {
        endings: "ια ιου ιων",
        back: "ι",
        after: VOWELS,
        words: "",
        tails: "",
    },
    Step {
        endings: "ικα ικο ικου ικων",
        back: "ικ",
        after: VOWELS,
        words: "αλ αδ ενδ αμαν αμμοχαλ ηθ ανηθ αντιδ φυσ βρωμ γερ εξωδ καλπ καλλιν καταδ μουλ μπαν μπαγιατ μπολ μποσ \
        νιτ ξικ συνομηλ πετσ πιτσ πικαντ πλιατσ ποστελν πρωτοδ σερτ συναδ τσαμ υποδ φιλον φυλοδ χασ",
        tails: "",
    },
];
const WE_DID: Step = Step {
    endings: "αμε",
    back: "αμ",
    after: &[],
    words: "αναπ αποθ αποκ αποστ βουβ ξεθ ουλ πεθ πικρ ποτ σιχ χ",
    tails: "",
};
const THEY_DID: Step = Step {
    endings: "ανε",
    back: "αν",
    after: VOWELS_WITHOUT_Y,
    words: "βετερ βουλκ βραχμ γ δραδουμ θ καλπουζ καστελ κορμορ λαοπλ μωαμεθ μ μουσουλμ ν ουλ π πελεκ πλ πολισ \
        πορτολ σαρακατσ σουλτ τσαρλατ ορφ τσιγγ τσοπ φωτοστεφ χ ψυχοπλ αγ γαλ γερ δεκ διπλ αμερικαν ουρ πιθ \
        πουριτ σ ζωντ ικ καστ κοπ λιχ λουθηρ μαιντ μελ σιγ σπ στεγ τραγ τσαγ φ ερ αδαπ αθιγγ αμηχ ανικ ανοργ \
        απηγ απιθ ατσιγγ βασ βασκ βαθυγαλ βιομηχ βραχυκ διατ διαφ ενοργ θυσ καπνοβιομηχ καταγαλ κλιβ κοιλαρφ \
        λιβ μεγλοβιομηχ μικροβιομηχ νταβ ξηροκλιβ ολιγοδαμ ολογαλ πενταρφ περηφ περιτρ πλατ πολυδαπ πολυμηχ \
        στεφ ταβ τετ υπερηφ υποκοπ χαμηλοδαπ ψηλοταβ",
    tails: "",
};
const YOU_DID: Step = Step {
    endings: "ετε",
    back: "ετ",
    after: VOWELS_WITHOUT_Y,
    words: "αβαρ βεν εναρ αβρ αδ αθ αν απλ βαρον ντρ σκ κοπ μπορ νιφ παγ παρακαλ σερπ σκελ συρφ τοκ υ δ εμ θαρρ \
        θ",
    tails: "οδ αιρ φορ ταθ διαθ σχ ενδ ευρ τιθ υπερθ ραθ ενθ ροθ σθ πυρ αιν συνδ συν συνθ χωρ πον βρ καθ ευθ εκθ \
        νετ ρον αρκ βαρ βολ ωφελ",
};
const WAS: [Step; 2] = [
    Step {
        endings: "ιεστε",
        back: "ιεστ",
        after: &[],
        words: "π απ συμπ ασυμπ ακαταπ αμεταμφ",
        tails: "",
    },
    Step {
        endings: "εστε",
        back: "εστ",
        after: &[],
        words: "αλ αρ εκτελ ζ μ ξ παρακαλ προ νισ",
        tails: "",
    },
];
const VERBS: [Step; 2] = [
    Step {
        endings: "ηκεσ ηκα ηκε",
        back: "ηκ",
        after: &[],
        words: "διαθ θ παρακαταθ προσθ συνθ",
        tails: "σκωλ σκουλ ναρθ σφ οθ πιθ",
    },
    Step {
        endings: "ουσεσ ουσα ουσε",
        back: "ουσ",
        after: VOWELS,
        words: "φαρμακ χαδ αγκ αναρρ βρομ εκλιπ λαμπιδ λεχ μ πατ ρ λ μεδ μεσαζ υποτειν αμ αιθ ανηκ δεσποζ ενδιαφερ \
        δε δευτερευ καθαρευ πλε τσα",
        tails: "ποδαρ βλεπ πανταχ φρυδ μαντιλ μαλλ κυματ λαχ ληγ φαγ ομ πρωτ",
    },
];
const ATE: Step = Step {
    endings: "αγεσ αγα αγε",
    back: "αγ",
    after: &[],
    words: "αβαστ πολυφ αδηφ παμφ ρ ασπ αφ αμαλ αμαλλι ανυστ απερ ασπαρ αχαρ δερβεν δροσοπ ξεφ νεοπ νομοτ ολοπ \
        ομοτ προστ προσωποπ συμπ συντ τ υποτ χαρ αειπ αιμοστ ανυπ αποτ αρτιπ διατ εν επιτ κροκαλοπ σιδηροπ λ \
        ναυ ουλαμ ουρ π τρ μ",
    tails: "οφ πελ χορτ λλ σφ ρπ φρ πρ λοχ σμην",
};
const MORE_VERBS: [Step; 4] = [
    Step {
        endings: "ησου ησε ησα",
        back: "ησ",
        after: &[],
        words: "ν χερσον δωδεκαν ερημον μεγαλον επταν",
        tails: "",
    },
    Step {
        endings: "ηστε",
        back: "ηστ",
        after: &[],
        words: "ασβ σβ αχρ χρ απλ αειμν δυσχρ ευχρ κοινοχρ παλιμψ",
        tails: "",
    },
    Step {
        endings: "ησουνε ηθουνε ουνε",
        back: "ουν",
        after: &[],
        words: "ν ρ σπι στραβομουτσ κακομουτσ εξων",
        tails: "",
    },
    Step {
        endings: "ησουμε ηθουμε ουμε",
        back: "ουμ",
        after: &[],
        words: "παρασουσ φ χ ωριοπλ αζ αλλοσουσ ασουσ",
        tails: "",
    },
];

/// The endings of words that no other rule shortened, the longest first.
const ENDINGS: &str = "ιοντουσαν ιομασταν ιοσασταν ιουμαστε οντουσαν ιεμαστε ιεσαστε ιομουνα ιοσαστε ιοσουνα ιουνται \
        ιουνταν ηθηκατε ομασταν οσασταν ουμαστε ιομουν ιονταν ιοσουν ηθειτε ηθηκαν ομουνα οσαστε οσουνα \
        ουνται ουνταν ουσατε αγατε ιεμαι ιεται ιεσαι ιοταν ιουμα ηθεισ ηθουν ηκατε ησατε ησουν ομουν ονται \
        ονταν οσουν ουμαι ουσαν αγαν αμαι ασαι αται ειτε εσαι εται ηδεσ ηδων ηθει ηκαν ησαν ησει ησεσ ομαι \
        οταν αει εισ ηθω ησω ουν ουσ αν ασ αω ει εσ ησ οι οσ ου υσ ων";

const COMPARISONS: &str = "εστερ εστατ οτερ οτατ υτερ υτατ ωτερ ωτατ";

pub fn stem(word: &str) -> String {
    let mut word: Vec<char> = word.chars().collect();
    let length = word.len();
    if length < 4 {
        return word.into_iter().collect();
    }
    apply(&mut word, &WORDS);
    children(&mut word);
    for step in &NOUNS {
        step.apply(&mut word);
    }
    past(&mut word);
    participles(&mut word);
    was(&mut word);
    for step in &VERBS {
        step.apply(&mut word);
    }
    ate(&mut word);
    for step in &MORE_VERBS {
        step.apply(&mut word);
    }
    apply(
        &mut word,
        &[(5, "ματων", "μα"), (5, "ματοσ", "μα"), (4, "ματα", "μα")],
    );
    if word.len() == length && !cut(&mut word, ENDINGS) && length > 1 && ends_in(&word, VOWELS) {
        word.pop();
    }
    if let Some(stem) = COMPARISONS
        .split_whitespace()
        .find_map(|ending| without(&word, 0, ending))
    {
        word.truncate(stem);
    }
    word.into_iter().collect()
}

impl Step {
    fn apply(&self, word: &mut Vec<char>) {
        if cut(word, self.endings) && self.keeps(word) {
            word.extend(self.back.chars());
        }
    }

    fn keeps(&self, stem: &[char]) -> bool {
        ends_in(stem, self.after) || is_one_of(stem, self.words) || ends_with(stem, self.tails)
    }
}

/// Takes the first of `endings` that fits off a longer word; whether one does.
fn cut(word: &mut Vec<char>, endings: &str) -> bool {
    let stem = endings
        .split_whitespace()
        .find_map(|ending| without(word, ending.chars().count(), ending));
    if let Some(stem) = stem {
        word.truncate(stem);
    }
    stem.is_some()
}

fn children(word: &mut Vec<char>) {
    if cut(word, "αδεσ αδων") && !ends_with(word, PEOPLE) {
        word.extend(['α', 'δ']);
    }
}

fn past(word: &mut Vec<char>) {
    if is_one_of(word, "αγαμε") {
        word.pop();
    } else {
        cut(word, "ηθηκαμε ουσαμε αγαμε ησαμε ηκαμε");
        WE_DID.apply(word);
    }
    let they = apply(
        word,
        &[
            (8, "ιουντανε", ""),
            (7, "ιοντανε", ""),
            (0, "ουντανε", ""),
            (0, "ηθηκανε", ""),
            (6, "ιοτανε", ""),
            (0, "οντανε", ""),
            (0, "ουσανε", ""),
            (5, "αγανε", ""),
            (0, "ησανε", ""),
            (0, "οτανε", ""),
            (0, "ηκανε", ""),
        ],
    );
    if they && is_one_of(word, "τρ τσ") {
        word.extend("αγαν".chars());
    }
    THEY_DID.apply(word);
    cut(word, "ησετε");
    YOU_DID.apply(word);
}

fn participles(word: &mut Vec<char>) {
    if cut(word, "οντασ ωντασ") {
        if is_one_of(word, "αρχ") {
            word.extend("οντ".chars());
        } else if ends_with(word, "κρε") {
            word.extend("ωντ".chars());
        }
    }
    if cut(word, "ομαστε") && is_one_of(word, "ον") {
        word.extend("ομαστ".chars());
    }
}

fn was(word: &mut Vec<char>) {
    for step in &WAS {
        step.apply(word);
    }
    cut(word, "ηθηκεσ ηθηκα ηθηκε");
}

fn ate(word: &mut Vec<char>) {
    if cut(word, ATE.endings)
        && ATE.keeps(word)
        && !is_one_of(word, "ψοφ ναυλοχ")
        && !ends_with(word, "κολλ")
    {
        word.extend(ATE.back.chars());
    }
}

fn ends_in(word: &[char], letters: &[char]) -> bool {
    word.last().is_some_and(|letter| letters.contains(letter))
}

fn is_one_of(word: &[char], words: &str) -> bool {
    words
        .split_whitespace()
        .any(|other| word.iter().copied().eq(other.chars()))
}

fn ends_with(word: &[char], tails: &str) -> bool {
    tails
        .split_whitespace()
        .any(|tail| without(word, 0, tail).is_some())
}
