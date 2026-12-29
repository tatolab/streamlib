// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use std::fmt;

use super::{PinType, VectorComponentCount, built_in_pin_type};

/// The type as a refusal names it: its label, then what narrows it, as `Vector of 3`.
impl fmt::Display for PinType {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let label = built_in_pin_type(self.built_in_name()).label;
        match self {
            Self::Integer {
                exact_size: Some(exact_size),
            } => write!(formatter, "{label} ({})", exact_size.variant_name()),
            Self::Float {
                exact_size: Some(exact_size),
            } => write!(formatter, "{label} ({})", exact_size.variant_name()),
            Self::Menu { option_names } => {
                write!(formatter, "{label} ({})", option_names.join(", "))
            }
            Self::Vector { component_count } => {
                let components = match component_count {
                    VectorComponentCount::Two => 2,
                    VectorComponentCount::Three => 3,
                    VectorComponentCount::Four => 4,
                };
                write!(formatter, "{label} of {components}")
            }
            Self::Texture { pixel_formats } if !pixel_formats.is_empty() => {
                let formats: Vec<_> = pixel_formats
                    .iter()
                    .map(|format| format.wire_name())
                    .collect();
                write!(formatter, "{label} ({})", formats.join(", "))
            }
            Self::EncodedVideo { codecs } | Self::EncodedAudio { codecs } if !codecs.is_empty() => {
                write!(formatter, "{label} ({})", codecs.join(", "))
            }
            Self::Asset { media } if !media.is_empty() => {
                let media: Vec<_> = media.iter().map(|media| media.name()).collect();
                write!(formatter, "{label} ({})", media.join(", "))
            }
            Self::ListOf { element_type } => write!(formatter, "{label} of {element_type}"),
            Self::Bundle { name, members } => {
                let members: Vec<_> = members
                    .iter()
                    .map(|member| format!("{}: {}", member.name, member.member_type))
                    .collect();
                let named = name
                    .as_deref()
                    .map(|name| format!(" `{name}`"))
                    .unwrap_or_default();
                write!(formatter, "{label}{named} ({})", members.join(", "))
            }
            Self::Named { named_pin_type }
            | Self::Connection {
                connection_type: named_pin_type,
                ..
            } => {
                write!(formatter, "{label} `{}`", named_pin_type.as_str())
            }
            _ => formatter.write_str(label),
        }
    }
}

/// `name`, a thing named in a sentence, after `a` or `an`.
pub(super) fn with_its_article(name: &str) -> String {
    let first = name.chars().find(|character| character.is_alphanumeric());
    let article = match first.map(|first| first.to_ascii_lowercase()) {
        Some('a' | 'e' | 'i' | 'o') => "an",
        _ => "a",
    };
    format!("{article} {name}")
}

impl PinType {
    /// The type as one part of a sentence, after its article: its own name, or its built-in
    /// type's, and nothing it states besides.
    pub(super) fn in_a_few_words(&self) -> String {
        with_its_article(&match self {
            Self::ListOf { element_type } => {
                format!("list of {}", element_type.its_name_alone())
            }
            _ => self.its_name_alone(),
        })
    }

    fn its_name_alone(&self) -> String {
        match self {
            Self::Bundle {
                name: Some(name), ..
            } => name.clone(),
            Self::Named { named_pin_type }
            | Self::Connection {
                connection_type: named_pin_type,
                ..
            } => {
                let named = named_pin_type.as_str();
                named.rsplit([':', '.']).next().unwrap_or(named).to_owned()
            }
            _ => built_in_pin_type(self.built_in_name()).label.to_owned(),
        }
    }

    /// What makes this a type that travels as one Bundle frame, in the words a refusal names it
    /// by: each heavy member of a bundle, as "member `picture` is a Texture", or the heavy
    /// element of a List; `None` for any other type.
    pub fn its_heavy_members_in_words(&self) -> Option<String> {
        if !self.holds_a_heavy_member() {
            return None;
        }
        match self {
            Self::Bundle { members, .. } => {
                let heavy: Vec<String> = members
                    .iter()
                    .filter(|member| member.member_type.is_a_heavy_type())
                    .map(|member| format!("member `{}` is a {}", member.name, member.member_type))
                    .collect();
                Some(heavy.join(" and "))
            }
            Self::ListOf { element_type } => Some(format!("each element is a {element_type}")),
            _ => None,
        }
    }
}
