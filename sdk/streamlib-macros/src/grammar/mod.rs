// Copyright (c) 2025 Tatolab LLC
// SPDX-License-Identifier: GPL-3.0-only

use streamlib_node_schema::{
    AudioWindowContract, NodePortSchema, NodeScheduling, NodeSchema, NodeSchemaExecution,
    RuntimeConfig, RuntimeOptions, ThreadPriority, pin_type::PinAnnotations,
};
use syn::ext::IdentExt;
use syn::parse::{ParseStream, Parser};
use syn::spanned::Spanned;
use syn::{Attribute, Ident, LitBool, LitInt, LitStr, Path, Token, parenthesized};

mod from_input_grammar;
mod port_grammar;
mod stream_fact_grammar;
mod string_literal_list;
mod value_input_grammar;

pub(crate) use from_input_grammar::{StreamFactReadFromAValueInput, ValueInputNamedByFromInput};
use port_grammar::{DeclaredPort, parse_port};
pub(crate) use value_input_grammar::ValueInputChosenFrom;

/// Which side of a link a port sits on. `delivery_profile` is a consumer-side
/// setting only valid on an `input(...)`; the grammar rejects it on an
/// `output(...)`.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PortDirection {
    Input,
    Output,
}

impl PortDirection {
    fn keyword(self) -> &'static str {
        match self {
            PortDirection::Input => "input",
            PortDirection::Output => "output",
        }
    }

    /// The module the generated port markers for this direction live in.
    pub(crate) fn port_marker_module_ident(self) -> Ident {
        let name = match self {
            PortDirection::Input => "InputLink",
            PortDirection::Output => "OutputLink",
        };
        Ident::new(name, proc_macro2::Span::call_site())
    }

    /// The trait the generated port markers for this direction implement.
    pub(crate) fn port_marker_trait_ident(self) -> Ident {
        let name = match self {
            PortDirection::Input => "InputPortMarker",
            PortDirection::Output => "OutputPortMarker",
        };
        Ident::new(name, proc_macro2::Span::call_site())
    }
}

/// A `description = …` value: CommonMark, stored and served exactly as written.
pub(crate) enum DeclaredDescription {
    /// `description = "…"`.
    Literal(LitStr),
    /// `description = SOME_CONST`, the path of a `const` `&str`.
    Constant(Path),
}

impl DeclaredDescription {
    fn parse(input: ParseStream<'_>) -> syn::Result<Self> {
        if input.peek(LitStr) {
            return Ok(DeclaredDescription::Literal(input.parse()?));
        }
        let fork = input.fork();
        if fork.parse::<Path>().is_ok() && (fork.is_empty() || fork.peek(Token![,])) {
            return Ok(DeclaredDescription::Constant(input.parse()?));
        }
        Err(syn::Error::new(
            input.span(),
            "`description` takes a string literal or the path of a `const` holding one — \
             `description = \"…\"` or `description = MY_NODE_DESCRIPTION`",
        ))
    }

    /// The literal's text; `None` for a `const`, whose value only rustc knows.
    pub(crate) fn literal_text(&self) -> Option<String> {
        match self {
            DeclaredDescription::Literal(literal) => Some(literal.value()),
            DeclaredDescription::Constant(_) => None,
        }
    }

    /// The `&'static str` expression the descriptor is built from. A constant
    /// is bound to a `const` first, so a `static` or a non-`&str` is refused
    /// where it is named.
    pub(crate) fn to_str_expression(&self) -> proc_macro2::TokenStream {
        match self {
            DeclaredDescription::Literal(literal) => quote::quote! { #literal },
            DeclaredDescription::Constant(path) => quote::quote_spanned! { path.span() =>
                {
                    const DECLARED_DESCRIPTION: &str = #path;
                    DECLARED_DESCRIPTION
                }
            },
        }
    }
}

/// The `&'static str` a declaration's optional description builds into; `""`
/// where none is declared.
pub(crate) fn declared_description_str_expression(
    description: Option<&DeclaredDescription>,
) -> proc_macro2::TokenStream {
    match description {
        Some(description) => description.to_str_expression(),
        None => quote::quote! { "" },
    }
}

/// The helper attribute a node type's category, description and conversion are declared in.
const NODE_META_ATTRIBUTE_NAME: &str = "meta";

/// What a category path's levels are separated by, as `Effects/Stylize`.
const NODE_CATEGORY_PATH_SEPARATOR: char = '/';

#[derive(Default)]
pub(crate) struct DeclaredNodeMeta {
    /// The group an editor files the node type under, or a path into a group
    /// inside one, exactly as written.
    pub category: Option<String>,
    /// A string literal or the path of a `const`.
    pub description: Option<DeclaredDescription>,
    /// Whether the node type states that it converts what its one wired input takes into what
    /// its one output gives, as `conversion = true` declares; `None` where it states nothing.
    pub conversion: Option<bool>,
}

impl DeclaredNodeMeta {
    /// Take every `#[meta(...)]` off `attributes`, since rustc knows no such attribute, and read what they declare.
    pub(crate) fn take_from_attributes(attributes: &mut Vec<Attribute>) -> syn::Result<Self> {
        let mut declared = DeclaredNodeMeta::default();
        let mut refusal: Option<syn::Error> = None;
        attributes.retain(|attribute| {
            if !attribute.path().is_ident(NODE_META_ATTRIBUTE_NAME) {
                return true;
            }
            if let Err(refused) =
                attribute.parse_args_with(|input: ParseStream<'_>| declared.read_meta_keys(input))
            {
                match &mut refusal {
                    Some(earlier) => earlier.combine(refused),
                    None => refusal = Some(refused),
                }
            }
            false
        });
        match refusal {
            Some(refusal) => Err(refusal),
            None => Ok(declared),
        }
    }

    fn read_meta_keys(&mut self, input: ParseStream<'_>) -> syn::Result<()> {
        if input.is_empty() {
            return Err(syn::Error::new(
                input.span(),
                "`#[meta()]` declares nothing — it takes `category`, `description`, \
                 `conversion` or several, \
                 `#[meta(category = \"Effects/Stylize\", description = \"…\")]`",
            ));
        }
        while !input.is_empty() {
            let key: Ident = input.parse()?;
            input.parse::<Token![=]>()?;
            match key.to_string().as_str() {
                "category" => {
                    let category: LitStr = input.parse().map_err(|not_a_literal| {
                        syn::Error::new(
                            not_a_literal.span(),
                            "`category` takes a string literal — `category = \"Effects\"`, or a \
                             path into a group inside one, `category = \"Effects/Stylize\"`",
                        )
                    })?;
                    refuse_a_category_with_a_level_that_has_no_name(&category)?;
                    if self.category.replace(category.value()).is_some() {
                        return Err(declared_more_than_once(&key));
                    }
                }
                "description" => {
                    let description = DeclaredDescription::parse(input)?;
                    if self.description.replace(description).is_some() {
                        return Err(declared_more_than_once(&key));
                    }
                }
                "conversion" => {
                    let conversion: LitBool = input.parse().map_err(|not_a_bool| {
                        syn::Error::new(
                            not_a_bool.span(),
                            "`conversion` takes `true` or `false` — `conversion = true` states \
                             that the node converts what its one wired input takes into what its \
                             one output gives",
                        )
                    })?;
                    if self.conversion.replace(conversion.value()).is_some() {
                        return Err(declared_more_than_once(&key));
                    }
                }
                other => {
                    return Err(syn::Error::new(
                        key.span(),
                        format!(
                            "unknown `#[meta(...)]` key `{other}` — expected `category`, \
                             `description` or `conversion`"
                        ),
                    ));
                }
            }
            if !input.is_empty() {
                input.parse::<Token![,]>()?;
            }
        }
        Ok(())
    }
}

fn declared_more_than_once(key: &Ident) -> syn::Error {
    syn::Error::new(
        key.span(),
        format!("`{key}` is declared more than once in this node's `#[meta(...)]`"),
    )
}

fn refuse_a_category_with_a_level_that_has_no_name(category: &LitStr) -> syn::Result<()> {
    if category
        .value()
        .split(NODE_CATEGORY_PATH_SEPARATOR)
        .any(|level| level.trim().is_empty())
    {
        return Err(syn::Error::new(
            category.span(),
            "this category names a group with no name — a category is `\"Effects\"`, or a path \
             whose every level is named, `\"Effects/Stylize\"`",
        ));
    }
    Ok(())
}

/// A parsed input/output port declaration.
pub(crate) struct ParsedPort {
    /// The name as the author wrote it, spanned at the declaration — the
    /// marker type's identifier (`OutputLink::videoOut`).
    pub declared_marker_ident: Ident,
    /// The declared name as every exposed name is cast — what the
    /// descriptor and the marker's `PORT_NAME` carry.
    pub cast_name: String,
    pub description: Option<DeclaredDescription>,
    /// What a person calls the port, as `label = "…"` sets it; `None` where it sets none.
    pub label: Option<syn::LitStr>,
    /// The `delivery_profile` an input port states; `None` on an input with a pin
    /// that reads by its pin's default, and always `None` on an output.
    pub delivery_profile: Option<String>,
    /// The `borrow_quota` an input port declares; `None` takes the engine's
    /// default, and always `None` on an output.
    pub borrow_quota: Option<usize>,
    /// The `audio_window` contract, on the audio inputs that declare one.
    /// `None` everywhere else — this is opt-in, and a port without one is
    /// unchanged in every respect.
    pub audio_window: Option<AudioWindowContract>,
    /// What an output states of its stream as the annotations of its pin: a Texture's
    /// `frame_rate`, an Audio's `rate` and `dtype`, a Tensor's `residency`.
    pub annotations: PinAnnotations,
    /// The pin type the port declares with `pin_type = …`; `None` when an input chooses it.
    pub pin_type: Option<streamlib_node_schema::pin_type::PinType>,
    /// The value input whose chosen pin type the port carries, as `pin_type = from_input(…)`
    /// names it; `None` when the port states its type itself.
    pub pin_type_chosen_by: Option<ValueInputNamedByFromInput>,
    /// Each fact of the port's stream read from a value input, as `rate = from_input(…)` or
    /// `frame_rate = from_input(…)` names it.
    pub stream_facts_read_from_value_inputs: Vec<StreamFactReadFromAValueInput>,
    /// How long a value set live on the input lives, as `lifetime = …` declares it; kept when
    /// it declares none, and always kept on an output.
    pub lifetime: streamlib_node_schema::NodeValueLifetime,
    /// The flow the port states with `flow = …`; `None` reads in its pin
    /// type's default flow.
    pub flow: Option<streamlib_node_schema::pin_type::PinFlow>,
    /// The names the port had before, as `former_names = [...]` states them, each cast as every
    /// exposed name is.
    pub former_names: Vec<String>,
    /// Whether the input may hold no value, as `may_be_unset = true` states; always false on an
    /// output.
    pub may_be_unset: bool,
    /// Whether the input takes a value set on it as well as a wire, as `takes_a_value = true`
    /// states; always false on an output.
    pub takes_a_value: bool,
}

/// A value input of a node written as one function, as `input("name", value = T, default = …)`
/// declares it: a value its node reads with `.get()`, holding its default until it is set.
pub(crate) struct ParsedValueInput {
    /// The name as the author wrote it, spanned at the declaration — the identifier of the
    /// node function's parameter that reads it.
    pub declared_ident: Ident,
    /// The declared name as every exposed name is cast — what the descriptor carries.
    pub cast_name: String,
    pub description: Option<DeclaredDescription>,
    /// What a person calls the input, as `label = "…"` sets it; `None` where it sets none.
    pub label: Option<syn::LitStr>,
    /// The type of the value it holds, as `value = …` states it.
    pub value_type: syn::Type,
    /// The value it holds until it is set, as `default = …` states it.
    pub default: syn::Expr,
    /// What its value is chosen from: any value of its type, the names `options = […]` lists, or
    /// the bundles its stream declares, as `among_the_bundles_its_stream_declares = true` states.
    pub chosen_from: ValueInputChosenFrom,
}

pub(crate) struct ParsedNodeAttr {
    /// The author's type name — what an instance's display name defaults to.
    pub node_class_short_name: String,
    /// The description the node's `#[meta(...)]` declares.
    pub description: Option<DeclaredDescription>,
    /// The category the node's `#[meta(...)]` declares, exactly as written.
    pub category: Option<String>,
    /// Whether the node's `#[meta(...)]` states that it is a conversion.
    pub conversion: bool,
    pub execution: NodeSchemaExecution,
    pub scheduling: Option<ThreadPriority>,
    /// Whether this is one of the runtime's built-in nodes, typed
    /// `tatolab.stream:<node name>` rather than by its module path.
    pub built_in_node: bool,
    pub paced_by_real_time: bool,
    pub inputs: Vec<ParsedPort>,
    /// The value inputs, each read by one of the node function's parameters.
    pub value_inputs: Vec<ParsedValueInput>,
    pub outputs: Vec<ParsedPort>,
}

impl ParsedNodeAttr {
    pub(crate) fn to_node_schema(&self) -> NodeSchema {
        let to_port = |p: &ParsedPort| NodePortSchema {
            name: p.cast_name.clone(),
            description: p
                .description
                .as_ref()
                .and_then(DeclaredDescription::literal_text),
            delivery_profile: p.delivery_profile.clone(),
            borrow_quota: p.borrow_quota,
            audio_window: p.audio_window.clone(),
            annotations: p.annotations.clone(),
            pin_type: p.pin_type.clone(),
            pin_type_from_input: p
                .pin_type_chosen_by
                .as_ref()
                .map(|chosen_by| chosen_by.cast_name.clone()),
            lifetime: p.lifetime,
            flow: p.flow,
            former_names: p.former_names.clone(),
            may_be_unset: p.may_be_unset,
            takes_a_value: p.takes_a_value,
        };

        NodeSchema {
            name: self.node_class_short_name.clone(),
            description: self
                .description
                .as_ref()
                .and_then(DeclaredDescription::literal_text),
            runtime: RuntimeConfig {
                language: Default::default(),
                options: RuntimeOptions::default(),
                env: Default::default(),
            },
            entrypoint: None,
            execution: self.execution.clone(),
            scheduling: self.scheduling.map(|priority| NodeScheduling { priority }),
            paced_by_real_time: self.paced_by_real_time,
            config: None,
            state: Vec::new(),
            inputs: self.inputs.iter().map(to_port).collect(),
            outputs: self.outputs.iter().map(to_port).collect(),
        }
    }
}

pub(crate) fn parse2(
    attr: proc_macro2::TokenStream,
    node_meta: DeclaredNodeMeta,
    node_ident: &Ident,
) -> syn::Result<ParsedNodeAttr> {
    let node_name = node_ident.to_string();
    let parser = move |input: ParseStream<'_>| parse_body(input, node_meta, &node_name);
    parser.parse2(attr)
}

fn parse_body(
    input: ParseStream<'_>,
    node_meta: DeclaredNodeMeta,
    node_name: &str,
) -> syn::Result<ParsedNodeAttr> {
    let mut execution: Option<NodeSchemaExecution> = None;
    let mut scheduling: Option<ThreadPriority> = None;
    let mut built_in_node = false;
    let mut paced_by_real_time = false;
    let mut inputs: Vec<ParsedPort> = Vec::new();
    let mut value_inputs: Vec<ParsedValueInput> = Vec::new();
    let mut outputs: Vec<ParsedPort> = Vec::new();

    reject_positional_identity(input)?;

    while !input.is_empty() {
        // `parse_any` so keyword-like keys (`type`) are accepted as raw idents.
        let key = Ident::parse_any(input)?;
        match key.to_string().as_str() {
            "built_in_node" => built_in_node = true,
            "paced_by_real_time" => paced_by_real_time = true,
            meta_key @ ("description" | "category") => {
                return Err(syn::Error::new(
                    key.span(),
                    format!(
                        "`{meta_key}` describes the node type, so it is declared in the \
                         `#[meta(...)]` under `#[node(...)]`, \
                         `#[meta({meta_key} = \"…\")]`, never here"
                    ),
                ));
            }
            "execution" => {
                input.parse::<Token![=]>()?;
                execution = Some(parse_execution(input)?);
            }
            "scheduling" => {
                input.parse::<Token![=]>()?;
                let mode: Ident = input.parse()?;
                scheduling = Some(match mode.to_string().as_str() {
                    "realtime" => ThreadPriority::RealTime,
                    "high" => ThreadPriority::High,
                    "normal" => ThreadPriority::Normal,
                    other => {
                        return Err(syn::Error::new(
                            mode.span(),
                            format!(
                                "unknown scheduling priority `{other}` — \
                                 expected `realtime`, `high`, or `normal`"
                            ),
                        ));
                    }
                });
            }
            retired @ ("config" | "config_field" | "settings") => {
                return Err(syn::Error::new(
                    key.span(),
                    format!(
                        "`{retired}` is retired: a node declares each value it reads as an \
                         input of its function, `input(\"name\", value = <type>, default = …)` \
                         beside a parameter `name: Input<type>`, and reads it with `.get()` in a \
                         `computed(…)` value or its per-frame function"
                    ),
                ));
            }
            "unsafe_send" => {
                return Err(syn::Error::new(
                    key.span(),
                    "`unsafe_send` is retired: a node function's per-frame function and every \
                     computed value it declares are `Send`",
                ));
            }
            "type" => {
                return Err(syn::Error::new(key.span(), class_path_rule()));
            }
            "input" => match parse_port(input, PortDirection::Input)? {
                DeclaredPort::Port(port) => inputs.push(port),
                DeclaredPort::Value(value_input) => value_inputs.push(value_input),
            },
            "output" => match parse_port(input, PortDirection::Output)? {
                DeclaredPort::Port(port) => outputs.push(port),
                DeclaredPort::Value(value_input) => {
                    return Err(syn::Error::new(
                        value_input.declared_ident.span(),
                        format!(
                            "output `{}` declares a value — an output writes what its node \
                             sends, and holds no value of its own",
                            value_input.cast_name
                        ),
                    ));
                }
            },
            other => {
                return Err(syn::Error::new(
                    key.span(),
                    format!(
                        "unknown `#[node(...)]` key `{other}` — expected one of {}",
                        rendered_attribute_keys()
                    ),
                ));
            }
        }

        if !input.is_empty() {
            input.parse::<Token![,]>()?;
        }
    }

    refuse_ports_that_cast_alike(
        inputs
            .iter()
            .chain(&outputs)
            .map(|port| (&port.declared_marker_ident, port.cast_name.as_str()))
            .chain(
                value_inputs.iter().map(|value_input| {
                    (&value_input.declared_ident, value_input.cast_name.as_str())
                }),
            ),
    )?;

    let execution = execution.ok_or_else(|| {
        syn::Error::new(
            input.span(),
            "missing required `execution` — declare `execution = reactive`, \
             `execution = manual`, or `execution = continuous(interval_ms = N)`",
        )
    })?;

    Ok(ParsedNodeAttr {
        node_class_short_name: node_name.to_string(),
        description: node_meta.description,
        category: node_meta.category,
        conversion: node_meta.conversion.unwrap_or(false),
        execution,
        scheduling,
        built_in_node,
        paced_by_real_time,
        inputs,
        value_inputs,
        outputs,
    })
}

/// Every port, input or output, needs a name of its own once cast — the rule
/// bare `@node` holds a Python class to.
fn refuse_ports_that_cast_alike<'port>(
    ports: impl IntoIterator<Item = (&'port Ident, &'port str)>,
) -> syn::Result<()> {
    let mut declared_marker_ident_by_cast_name = std::collections::HashMap::new();
    for (declared_marker_ident, cast_name) in ports {
        let Some(first_declared_marker_ident) =
            declared_marker_ident_by_cast_name.insert(cast_name, declared_marker_ident)
        else {
            continue;
        };
        let refusal = if first_declared_marker_ident == declared_marker_ident {
            format!(
                "the port name `{declared_marker_ident}` is declared more than once — every \
                 port, input or output, needs its own name"
            )
        } else {
            format!(
                "the ports `{first_declared_marker_ident}` and `{declared_marker_ident}` both cast \
                 to `{cast_name}` — a port name is lowercased with its accents dropped and \
                 anything outside a-z 0-9 - . _ ~ turned into '-', so two ports need names that \
                 stay apart once cast"
            )
        };
        return Err(syn::Error::new(declared_marker_ident.span(), refusal));
    }
    Ok(())
}

/// Parse an `execution = ...` right-hand side.
fn parse_execution(input: ParseStream<'_>) -> syn::Result<NodeSchemaExecution> {
    let mode: Ident = input.parse()?;
    match mode.to_string().as_str() {
        "reactive" => Ok(NodeSchemaExecution::Reactive),
        "manual" => Ok(NodeSchemaExecution::Manual),
        "continuous" => {
            let mut interval_ms = 0u32;
            if input.peek(syn::token::Paren) {
                let content;
                parenthesized!(content in input);
                if !content.is_empty() {
                    let key: Ident = content.parse()?;
                    if key != "interval_ms" {
                        return Err(syn::Error::new(
                            key.span(),
                            format!(
                                "unknown `continuous(...)` key `{key}` — expected `interval_ms`"
                            ),
                        ));
                    }
                    content.parse::<Token![=]>()?;
                    let lit: LitInt = content.parse()?;
                    interval_ms = lit.base10_parse()?;
                }
            }
            Ok(NodeSchemaExecution::Continuous { interval_ms })
        }
        other => Err(syn::Error::new(
            mode.span(),
            format!(
                "unknown execution mode `{other}` — expected `reactive`, `manual`, or `continuous`"
            ),
        )),
    }
}

/// Every key the attribute takes — the one list both error messages render, so
/// adding or retiring a key cannot leave one of them lying.
const NODE_ATTRIBUTE_KEYS: &[&str] = &[
    "execution",
    "scheduling",
    "built_in_node",
    "paced_by_real_time",
    "input",
    "output",
];

fn rendered_attribute_keys() -> String {
    NODE_ATTRIBUTE_KEYS
        .iter()
        .map(|key| format!("`{key}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The refusal every authored-identity spelling lands on.
fn class_path_rule() -> String {
    format!(
        "`#[node(...)]` declares no identity. A node is named by the import path of \
         the type it is — `my_app::filters::BlurNode` — captured by the macro at the \
         expansion site and never authored. Remove it; {} are the keys the attribute takes.",
        rendered_attribute_keys()
    )
}

/// Reject the leading positional `"@org/package/Type"` the attribute used to
/// take, naming the class-path rule.
///
/// Without this the author sees syn's bare `expected identifier` and has
/// nothing to act on.
fn reject_positional_identity(input: ParseStream<'_>) -> syn::Result<()> {
    if input.peek(LitStr) {
        return Err(syn::Error::new(
            input.fork().parse::<LitStr>()?.span(),
            class_path_rule(),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
