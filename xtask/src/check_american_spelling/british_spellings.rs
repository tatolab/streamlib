// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

//! The British spellings the gate refuses, each with the American spelling it takes instead.

/// How a British spelling is found inside a run of text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WhereItIsFound {
    /// Anywhere, inside a longer identifier or word too: `colour_space`, `ColourGrade`,
    /// `recoloured`. No American word holds one of these.
    AnywhereInAWord,
    /// Only as a whole word or one part of an identifier: `grey` is British, but `programme`
    /// is the start of `programmer`.
    AsAWholeWordOrIdentifierPart,
}

/// One British spelling, in lowercase, and the American spelling of the same word.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct BritishSpelling {
    pub(super) british: String,
    pub(super) american: String,
    pub(super) found: WhereItIsFound,
}

/// The spellings found anywhere in a word, British first.
const FOUND_ANYWHERE_IN_A_WORD: &[(&str, &str)] = &[
    ("colour", "color"),
    ("behaviour", "behavior"),
    ("favour", "favor"),
    ("neighbour", "neighbor"),
    ("honour", "honor"),
    ("flavour", "flavor"),
    ("harbour", "harbor"),
    ("humour", "humor"),
    ("rumour", "rumor"),
    ("labour", "labor"),
    ("vapour", "vapor"),
    ("armour", "armor"),
    ("savour", "savor"),
    ("odour", "odor"),
    ("centred", "centered"),
    ("centring", "centering"),
    ("centre", "center"),
    ("fibre", "fiber"),
    ("theatre", "theater"),
    ("calibre", "caliber"),
    ("spectre", "specter"),
    ("sombre", "somber"),
    ("metred", "metered"),
    ("metre", "meter"),
    ("litre", "liter"),
    ("licencing", "licensing"),
    ("licence", "license"),
    ("defence", "defense"),
    ("offence", "offense"),
    ("pretence", "pretense"),
    ("cancelled", "canceled"),
    ("cancelling", "canceling"),
    ("labelled", "labeled"),
    ("labelling", "labeling"),
    ("travelled", "traveled"),
    ("travelling", "traveling"),
    ("traveller", "traveler"),
    ("signalled", "signaled"),
    ("signalling", "signaling"),
    ("modelled", "modeled"),
    ("modelling", "modeling"),
    ("levelled", "leveled"),
    ("levelling", "leveling"),
    ("fuelled", "fueled"),
    ("fuelling", "fueling"),
    ("totalled", "totaled"),
    ("channelled", "channeled"),
    ("tunnelled", "tunneled"),
    ("judgement", "judgment"),
    ("acknowledgement", "acknowledgment"),
    ("catalogued", "cataloged"),
    ("cataloguing", "cataloging"),
    ("catalogue", "catalog"),
    ("analogue", "analog"),
    ("dialogue", "dialog"),
    ("artefact", "artifact"),
    ("aluminium", "aluminum"),
    ("greyscale", "grayscale"),
];

/// The spellings found only as a whole word or identifier part, British first.
const FOUND_AS_A_WHOLE_WORD: &[(&str, &str)] = &[
    ("grey", "gray"),
    ("greys", "grays"),
    ("greyed", "grayed"),
    ("greyish", "grayish"),
    ("greying", "graying"),
    ("greyer", "grayer"),
    ("programme", "program"),
    ("programmes", "programs"),
    ("tyre", "tire"),
    ("tyres", "tires"),
    ("whilst", "while"),
    ("amongst", "among"),
    ("analyse", "analyze"),
    ("analysed", "analyzed"),
    ("analysing", "analyzing"),
    ("analyser", "analyzer"),
    ("analysers", "analyzers"),
    ("paralyse", "paralyze"),
    ("paralysed", "paralyzed"),
    ("catalyse", "catalyze"),
    ("catalysed", "catalyzed"),
    ("fulfil", "fulfill"),
    ("fulfils", "fulfills"),
    ("fulfilment", "fulfillment"),
    ("enrol", "enroll"),
    ("enrolment", "enrollment"),
    ("instalment", "installment"),
    ("skilful", "skillful"),
    ("wilful", "willful"),
    ("ageing", "aging"),
    ("cheque", "check"),
    ("plough", "plow"),
    ("sceptical", "skeptical"),
    ("spelt", "spelled"),
    ("misspelt", "misspelled"),
    ("learnt", "learned"),
    ("spilt", "spilled"),
    ("spoilt", "spoiled"),
    ("dreamt", "dreamed"),
];

/// The stems that take `-ise` in British spelling and `-ize` in American, each found anywhere in
/// a word with one of [`ISE_ENDINGS`]: `normalise`, `deserialised`, `optimiser`.
const ISE_STEMS: &[&str] = &[
    "normal",
    "initial",
    "serial",
    "optim",
    "recogn",
    "organ",
    "synchron",
    "real",
    "final",
    "minim",
    "maxim",
    "custom",
    "priorit",
    "summar",
    "visual",
    "util",
    "author",
    "special",
    "material",
    "categor",
    "emphas",
    "apolog",
    "central",
    "standard",
    "sanit",
    "token",
    "quant",
    "parameter",
    "parametr",
    "character",
    "general",
    "local",
    "memor",
    "virtual",
    "capital",
    "stabil",
    "equal",
    "linear",
    "raster",
    "vector",
    "discret",
    "random",
    "digital",
    "legal",
    "modern",
    "critic",
    "sympath",
    "polar",
    "harmon",
    "jeopard",
    "neutral",
    "rational",
    "regular",
    "scrutin",
    "subsid",
    "symbol",
    "theor",
    "trivial",
    "uniform",
];

/// The British `-ise` endings an [`ISE_STEMS`] stem takes, longest first.
const ISE_ENDINGS: &[&str] = &[
    "isational",
    "isations",
    "isation",
    "ising",
    "ised",
    "ises",
    "isers",
    "iser",
    "isable",
    "ise",
];

/// Every British spelling the gate refuses.
pub(super) fn every_british_spelling() -> Vec<BritishSpelling> {
    let mut spellings: Vec<BritishSpelling> = Vec::new();
    for (british, american) in FOUND_ANYWHERE_IN_A_WORD {
        spellings.push(BritishSpelling {
            british: (*british).to_owned(),
            american: (*american).to_owned(),
            found: WhereItIsFound::AnywhereInAWord,
        });
    }
    for (british, american) in FOUND_AS_A_WHOLE_WORD {
        spellings.push(BritishSpelling {
            british: (*british).to_owned(),
            american: (*american).to_owned(),
            found: WhereItIsFound::AsAWholeWordOrIdentifierPart,
        });
    }
    for stem in ISE_STEMS {
        for ending in ISE_ENDINGS {
            spellings.push(BritishSpelling {
                british: format!("{stem}{ending}"),
                american: format!("{stem}{}", ending.replacen("is", "iz", 1)),
                found: WhereItIsFound::AnywhereInAWord,
            });
        }
    }
    spellings
}
