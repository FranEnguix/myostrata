//! Rust declarations: items, members, impl blocks, `use` trees, and the names
//! each declaration mentions. Macros are not expanded and `cfg` attributes are
//! not evaluated: every conditional variant is kept as its own declaration.

use tree_sitter::Node;

use super::model::{
    Diagnostic, DiagnosticCode, ImplBlock, Import, ImportName, ImportSource, Member, MemberKind,
    ReferenceKind, Submodule, Symbol, SymbolKind, Visibility,
};
use super::parse::SourceLanguage;
use super::syntax::{
    self, block_doc_text, children, collapse, dedent, named_children, push_children, Context,
    Members,
};

#[derive(Clone, Default)]
struct Scope {
    /// The enclosing inline module, or `None` for the file.
    id: Option<String>,
    names: Vec<String>,
    /// Generic parameter names visible here (they are not references).
    generics: Vec<String>,
}

impl Scope {
    fn module(&self, id: String, name: String) -> Self {
        let mut names = self.names.clone();
        names.push(name);
        Self {
            id: Some(id),
            names,
            generics: Vec::new(),
        }
    }

    fn with_generics(&self, more: impl IntoIterator<Item = String>) -> Self {
        let mut scope = self.clone();
        scope.generics.extend(more);
        scope
    }
}

/// Attributes and documentation attached before an item.
struct Leading {
    start: usize,
    attributes: Vec<String>,
    documentation: Option<String>,
}

pub(super) fn extract(cx: &mut Context<'_>, root: Node<'_>) {
    let mut inner_docs = Vec::new();
    items(cx, root, &Scope::default(), &mut inner_docs);
    cx.model.documentation = join_docs(&inner_docs);
}

fn items(cx: &mut Context<'_>, list: Node<'_>, scope: &Scope, inner_docs: &mut Vec<String>) {
    for node in named_children(list) {
        match node.kind() {
            "struct_item" => structure(cx, node, scope, SymbolKind::Struct),
            "union_item" => structure(cx, node, scope, SymbolKind::Union),
            "enum_item" => enumeration(cx, node, scope),
            "trait_item" => trait_item(cx, node, scope),
            "type_item" => type_alias(cx, node, scope),
            "function_item" | "function_signature_item" => function(cx, node, scope),
            "const_item" => value_item(cx, node, scope, SymbolKind::Constant),
            "static_item" => value_item(cx, node, scope, SymbolKind::Static),
            "mod_item" => module(cx, node, scope),
            "impl_item" => impl_block(cx, node, scope),
            "use_declaration" => use_declaration(cx, node, scope),
            "extern_crate_declaration" => extern_crate(cx, node, scope),
            "foreign_mod_item" => {
                if let Some(body) = node.child_by_field_name("body") {
                    items(cx, body, scope, &mut Vec::new());
                }
            }
            "macro_invocation" => macro_diagnostic(cx, node),
            "line_comment" | "block_comment" => {
                if node.child_by_field_name("inner").is_some() {
                    if let Some(doc) = comment_doc(cx, node) {
                        inner_docs.push(doc);
                    }
                }
            }
            "inner_attribute_item" => {
                if let Some(doc) = doc_attribute(cx, node) {
                    inner_docs.push(doc);
                }
            }
            _ => {}
        }
    }
}

// --- Items -----------------------------------------------------------------

fn structure(cx: &mut Context<'_>, node: Node<'_>, scope: &Scope, kind: SymbolKind) {
    let Some(name) = name_of(cx, node) else {
        return;
    };
    let body = node.child_by_field_name("body");
    let mut symbol = new_symbol(cx, node, scope, kind, name, body);
    let scope = generic_scope(cx, node, scope, &mut symbol);
    let id = symbol.id.clone();
    bounds(cx, node, &id, None, &scope);
    let mut members = Members::default();
    if let Some(body) = body {
        fields(cx, body, &id, None, &scope, &mut members);
    }
    symbol.members = members.list;
    cx.model.symbols.push(symbol);
}

fn enumeration(cx: &mut Context<'_>, node: Node<'_>, scope: &Scope) {
    let Some(name) = name_of(cx, node) else {
        return;
    };
    let body = node.child_by_field_name("body");
    let mut symbol = new_symbol(cx, node, scope, SymbolKind::Enum, name, body);
    let scope = generic_scope(cx, node, scope, &mut symbol);
    let id = symbol.id.clone();
    bounds(cx, node, &id, None, &scope);
    let mut members = Members::default();
    for variant in body.map(named_children).unwrap_or_default() {
        if variant.kind() != "enum_variant" {
            continue;
        }
        let Some(variant_name) = name_of(cx, variant) else {
            continue;
        };
        let lead = leading(cx, variant);
        let member_id = members.next_id(MemberKind::Variant.tag(), &variant_name);
        if let Some(fields_node) = variant.child_by_field_name("body") {
            let mut ignored = Members::default();
            fields(cx, fields_node, &id, Some(&member_id), &scope, &mut ignored);
        }
        members.list.push(Member {
            id: member_id,
            kind: MemberKind::Variant,
            name: variant_name,
            signature: header(cx, variant, None),
            visibility: Visibility::Public,
            visibility_modifier: None,
            modifiers: Vec::new(),
            is_static: false,
            is_abstract: false,
            attributes: lead.attributes,
            spans: vec![cx.src.span(lead.start, variant.end_byte())],
            documentation: lead.documentation,
            completeness: syntax::completeness(variant),
        });
    }
    symbol.members = members.list;
    cx.model.symbols.push(symbol);
}

/// Fields of a struct, union or variant. References from a variant's fields
/// are attributed to the variant (`variant`).
fn fields(
    cx: &mut Context<'_>,
    body: Node<'_>,
    owner: &str,
    variant: Option<&str>,
    scope: &Scope,
    members: &mut Members,
) {
    match body.kind() {
        "field_declaration_list" => {
            for field in named_children(body) {
                if field.kind() != "field_declaration" {
                    continue;
                }
                let Some(name) = name_of(cx, field) else {
                    continue;
                };
                let lead = leading(cx, field);
                let id = members.next_id(MemberKind::Field.tag(), &name);
                if let Some(ty) = field.child_by_field_name("type") {
                    let member = variant.unwrap_or(id.as_str());
                    type_refs(
                        cx,
                        ty,
                        owner,
                        Some(member),
                        ReferenceKind::Field,
                        &scope.generics,
                    );
                }
                let (visibility, visibility_modifier) = visibility(cx, field);
                members.list.push(Member {
                    id,
                    kind: MemberKind::Field,
                    name,
                    signature: header(cx, field, None),
                    visibility,
                    visibility_modifier,
                    modifiers: Vec::new(),
                    is_static: false,
                    is_abstract: false,
                    attributes: lead.attributes,
                    spans: vec![cx.src.span(lead.start, field.end_byte())],
                    documentation: lead.documentation,
                    completeness: syntax::completeness(field),
                });
            }
        }
        "ordered_field_declaration_list" => {
            // Tuple fields have no wrapper node: visibility and attributes are
            // siblings of each field type.
            let mut cursor = body.walk();
            let mut pending_start = None;
            let mut pending_visibility: Option<Node<'_>> = None;
            let mut attributes = Vec::new();
            let mut index = 0usize;
            for child in body.children(&mut cursor) {
                match child.kind() {
                    "attribute_item" => {
                        pending_start.get_or_insert(child.start_byte());
                        attributes.push(cx.src.collapsed(child));
                    }
                    "visibility_modifier" => {
                        pending_start.get_or_insert(child.start_byte());
                        pending_visibility = Some(child);
                    }
                    "," | "(" | ")" | "line_comment" | "block_comment" => {}
                    _ if child.is_named() => {
                        let name = index.to_string();
                        index += 1;
                        let id = members.next_id(MemberKind::Field.tag(), &name);
                        let member = variant.unwrap_or(id.as_str());
                        type_refs(
                            cx,
                            child,
                            owner,
                            Some(member),
                            ReferenceKind::Field,
                            &scope.generics,
                        );
                        let (visibility, visibility_modifier) = match pending_visibility.take() {
                            Some(modifier) => visibility_of(cx, modifier),
                            None => (Visibility::Private, None),
                        };
                        let start = pending_start.take().unwrap_or(child.start_byte());
                        members.list.push(Member {
                            id,
                            kind: MemberKind::Field,
                            name,
                            signature: cx.src.collapsed(child),
                            visibility,
                            visibility_modifier,
                            modifiers: Vec::new(),
                            is_static: false,
                            is_abstract: false,
                            attributes: std::mem::take(&mut attributes),
                            spans: vec![cx.src.span(start, child.end_byte())],
                            documentation: None,
                            completeness: syntax::completeness(child),
                        });
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

fn trait_item(cx: &mut Context<'_>, node: Node<'_>, scope: &Scope) {
    let Some(name) = name_of(cx, node) else {
        return;
    };
    let body = node.child_by_field_name("body");
    let mut symbol = new_symbol(cx, node, scope, SymbolKind::Trait, name, body);
    let scope = generic_scope(cx, node, scope, &mut symbol).with_generics(["Self".to_owned()]);
    let id = symbol.id.clone();
    if let Some(supertraits) = node.child_by_field_name("bounds") {
        for bound in named_children(supertraits) {
            match base_path(cx, bound) {
                Some(path) if !is_local(&path, &scope.generics) => {
                    cx.reference(&id, None, ReferenceKind::Extends, path, bound);
                    if let Some(arguments) = bound.child_by_field_name("type_arguments") {
                        type_refs(
                            cx,
                            arguments,
                            &id,
                            None,
                            ReferenceKind::Bound,
                            &scope.generics,
                        );
                    }
                }
                _ => type_refs(cx, bound, &id, None, ReferenceKind::Bound, &scope.generics),
            }
        }
    }
    bounds(cx, node, &id, None, &scope);
    let mut members = Members::default();
    for item in body.map(named_children).unwrap_or_default() {
        associated_item(cx, item, &id, &scope, AssociatedIn::Trait, &mut members);
    }
    symbol.members = members.list;
    cx.model.symbols.push(symbol);
}

fn type_alias(cx: &mut Context<'_>, node: Node<'_>, scope: &Scope) {
    let Some(name) = name_of(cx, node) else {
        return;
    };
    let mut symbol = new_symbol(cx, node, scope, SymbolKind::TypeAlias, name, None);
    let scope = generic_scope(cx, node, scope, &mut symbol);
    let id = symbol.id.clone();
    bounds(cx, node, &id, None, &scope);
    if let Some(target) = node.child_by_field_name("type") {
        type_refs(cx, target, &id, None, ReferenceKind::Alias, &scope.generics);
    }
    cx.model.symbols.push(symbol);
}

fn function(cx: &mut Context<'_>, node: Node<'_>, scope: &Scope) {
    let Some(name) = name_of(cx, node) else {
        return;
    };
    let body = node.child_by_field_name("body");
    let mut symbol = new_symbol(cx, node, scope, SymbolKind::Function, name, body);
    symbol.modifiers = function_modifiers(cx, node);
    let scope = generic_scope(cx, node, scope, &mut symbol);
    let id = symbol.id.clone();
    signature_refs(cx, node, &id, None, &scope);
    if let Some(body) = body {
        body_refs(cx, body, &id, None, &scope.generics);
    }
    cx.model.symbols.push(symbol);
}

fn value_item(cx: &mut Context<'_>, node: Node<'_>, scope: &Scope, kind: SymbolKind) {
    let Some(name) = name_of(cx, node) else {
        return;
    };
    let value = node.child_by_field_name("value");
    let mut symbol = new_symbol(cx, node, scope, kind, name, value);
    if children(node)
        .iter()
        .any(|child| child.kind() == "mutable_specifier")
    {
        symbol.modifiers.push("mut".to_owned());
    }
    let id = symbol.id.clone();
    if let Some(ty) = node.child_by_field_name("type") {
        type_refs(cx, ty, &id, None, ReferenceKind::Signature, &scope.generics);
    }
    if let Some(value) = value {
        body_refs(cx, value, &id, None, &scope.generics);
    }
    cx.model.symbols.push(symbol);
}

fn module(cx: &mut Context<'_>, node: Node<'_>, scope: &Scope) {
    let Some(name) = name_of(cx, node) else {
        return;
    };
    let Some(body) = node.child_by_field_name("body") else {
        // `mod name;`: the module's items live in another file.
        let lead = leading(cx, node);
        let (visibility, visibility_modifier) = visibility(cx, node);
        let path_attribute = lead
            .attributes
            .iter()
            .find_map(|attribute| path_attribute(attribute));
        let span = cx.src.span(lead.start, node.end_byte());
        cx.model.submodules.push(Submodule {
            scope: scope.id.clone(),
            name,
            visibility,
            visibility_modifier,
            path_attribute,
            attributes: lead.attributes,
            documentation: lead.documentation,
            span,
        });
        return;
    };
    let mut symbol = new_symbol(
        cx,
        node,
        scope,
        SymbolKind::Module,
        name.clone(),
        Some(body),
    );
    let inner = scope.module(symbol.id.clone(), name);
    let mut inner_docs = Vec::new();
    // Push the module before its items so parents precede children.
    let index = cx.model.symbols.len();
    cx.model.symbols.push(symbol.clone());
    items(cx, body, &inner, &mut inner_docs);
    if let Some(doc) = join_docs(&inner_docs) {
        symbol.documentation = Some(match symbol.documentation.take() {
            Some(outer) => format!("{outer}\n\n{doc}"),
            None => doc,
        });
        cx.model.symbols[index] = symbol;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AssociatedIn {
    Trait,
    InherentImpl,
    TraitImpl,
}

fn impl_block(cx: &mut Context<'_>, node: Node<'_>, scope: &Scope) {
    let Some(self_node) = node.child_by_field_name("type") else {
        return;
    };
    let trait_node = node.child_by_field_name("trait");
    let body = node.child_by_field_name("body");
    let lead = leading(cx, node);
    let self_type = base_path(cx, self_node).unwrap_or_else(|| vec![cx.src.collapsed(self_node)]);
    let trait_path =
        trait_node.map(|t| base_path(cx, t).unwrap_or_else(|| vec![cx.src.collapsed(t)]));
    let label = match trait_node {
        Some(t) => format!(
            "{} for {}",
            cx.src.collapsed(t),
            cx.src.collapsed(self_node)
        ),
        None => cx.src.collapsed(self_node),
    };
    let id = cx.symbol_id(scope.id.as_deref(), "impl", &label);
    let (type_parameters, generics) = generics_of(cx, node);
    let scope = scope
        .with_generics(generics)
        .with_generics(["Self".to_owned()]);
    if let (Some(t), Some(path)) = (trait_node, trait_path.as_ref()) {
        if !is_local(path, &scope.generics) {
            cx.reference(&id, None, ReferenceKind::Implements, path.clone(), t);
        }
        if let Some(arguments) = t.child_by_field_name("type_arguments") {
            type_refs(
                cx,
                arguments,
                &id,
                None,
                ReferenceKind::Use,
                &scope.generics,
            );
        }
    }
    if let Some(arguments) = generic_arguments(self_node) {
        type_refs(
            cx,
            arguments,
            &id,
            None,
            ReferenceKind::Use,
            &scope.generics,
        );
    }
    bounds(cx, node, &id, None, &scope);
    let within = if trait_node.is_some() {
        AssociatedIn::TraitImpl
    } else {
        AssociatedIn::InherentImpl
    };
    let mut members = Members::default();
    for item in body.map(named_children).unwrap_or_default() {
        associated_item(cx, item, &id, &scope, within, &mut members);
    }
    let negative = children(node).iter().any(|child| child.kind() == "!");
    let span = cx.src.span(lead.start, node.end_byte());
    cx.model.impls.push(ImplBlock {
        id,
        scope: scope.names.clone(),
        self_type,
        trait_path,
        negative,
        signature: header(cx, node, body),
        type_parameters,
        attributes: lead.attributes,
        documentation: lead.documentation,
        span,
        members: members.list,
        completeness: syntax::completeness(node),
    });
}

/// A function, constant or type inside a trait or impl.
fn associated_item(
    cx: &mut Context<'_>,
    item: Node<'_>,
    owner: &str,
    scope: &Scope,
    within: AssociatedIn,
    members: &mut Members,
) {
    let kind = match item.kind() {
        "function_item" | "function_signature_item" => MemberKind::Method,
        "const_item" => MemberKind::Constant,
        "associated_type" | "type_item" => MemberKind::AssociatedType,
        "macro_invocation" => {
            macro_diagnostic(cx, item);
            return;
        }
        _ => return,
    };
    let Some(name) = name_of(cx, item) else {
        return;
    };
    let lead = leading(cx, item);
    let id = members.next_id(kind.tag(), &name);
    let body = match kind {
        MemberKind::Method => item.child_by_field_name("body"),
        MemberKind::Constant => item.child_by_field_name("value"),
        _ => None,
    };
    let (_, own_generics) = generics_of(cx, item);
    let inner = scope.with_generics(own_generics);
    let (visibility, visibility_modifier) = match within {
        AssociatedIn::InherentImpl => visibility(cx, item),
        // Trait items and trait impl items are as visible as the trait.
        AssociatedIn::Trait | AssociatedIn::TraitImpl => (Visibility::Public, None),
    };
    let mut modifiers = Vec::new();
    let mut is_static = false;
    let mut is_abstract = false;
    match kind {
        MemberKind::Method => {
            modifiers = function_modifiers(cx, item);
            is_static = !item.child_by_field_name("parameters").is_some_and(|p| {
                named_children(p)
                    .iter()
                    .any(|n| n.kind() == "self_parameter")
            });
            is_abstract = within == AssociatedIn::Trait && body.is_none();
            signature_refs(cx, item, owner, Some(&id), &inner);
            if let Some(body) = body {
                body_refs(cx, body, owner, Some(&id), &inner.generics);
            }
        }
        MemberKind::Constant => {
            is_static = true;
            is_abstract = within == AssociatedIn::Trait && body.is_none();
            if let Some(ty) = item.child_by_field_name("type") {
                type_refs(
                    cx,
                    ty,
                    owner,
                    Some(&id),
                    ReferenceKind::Signature,
                    &inner.generics,
                );
            }
            if let Some(value) = body {
                body_refs(cx, value, owner, Some(&id), &inner.generics);
            }
        }
        MemberKind::AssociatedType => {
            is_static = true;
            let default = item.child_by_field_name("type");
            is_abstract = within == AssociatedIn::Trait && default.is_none();
            if let Some(ty) = default {
                type_refs(
                    cx,
                    ty,
                    owner,
                    Some(&id),
                    ReferenceKind::Alias,
                    &inner.generics,
                );
            }
            if let Some(b) = item.child_by_field_name("bounds") {
                type_refs(
                    cx,
                    b,
                    owner,
                    Some(&id),
                    ReferenceKind::Bound,
                    &inner.generics,
                );
            }
        }
        _ => {}
    }
    let signature = header(cx, item, body);
    members.list.push(Member {
        id,
        kind,
        name,
        signature,
        visibility,
        visibility_modifier,
        modifiers,
        is_static,
        is_abstract,
        attributes: lead.attributes,
        spans: vec![cx.src.span(lead.start, item.end_byte())],
        documentation: lead.documentation,
        completeness: syntax::completeness(item),
    });
}

// --- Imports ---------------------------------------------------------------

fn use_declaration(cx: &mut Context<'_>, node: Node<'_>, scope: &Scope) {
    let Some(argument) = node.child_by_field_name("argument") else {
        return;
    };
    let reexport = named_children(node)
        .first()
        .is_some_and(|first| first.kind() == "visibility_modifier");
    let span = cx.src.node_span(node);
    let mut imports = Vec::new();
    use_tree(cx, argument, &[], &mut imports);
    for (segments, name, alias) in imports {
        cx.model.imports.push(Import {
            scope: scope.id.clone(),
            source: ImportSource::Path { segments },
            name,
            alias,
            reexport,
            span,
        });
    }
}

type UseBinding = (Vec<String>, ImportName, Option<String>);

fn use_tree(cx: &Context<'_>, node: Node<'_>, prefix: &[String], out: &mut Vec<UseBinding>) {
    match node.kind() {
        "use_list" => {
            for child in named_children(node) {
                use_tree(cx, child, prefix, out);
            }
        }
        "scoped_use_list" => {
            let mut inner = prefix.to_vec();
            if let Some(path) = node.child_by_field_name("path") {
                inner.extend(path_segments(cx.src.text(path)));
            }
            if let Some(list) = node.child_by_field_name("list") {
                use_tree(cx, list, &inner, out);
            }
        }
        "use_wildcard" => {
            let mut source = prefix.to_vec();
            if let Some(path) = named_children(node).first() {
                source.extend(path_segments(cx.src.text(*path)));
            }
            out.push((source, ImportName::Glob, None));
        }
        "use_as_clause" => {
            let alias = node
                .child_by_field_name("alias")
                .map(|a| strip_raw(cx.src.text(a)).to_owned());
            if let Some(path) = node.child_by_field_name("path") {
                if let Some((source, name)) =
                    split_use_path(prefix, path_segments(cx.src.text(path)))
                {
                    out.push((source, ImportName::Item { name }, alias));
                }
            }
        }
        "identifier" | "scoped_identifier" | "self" | "crate" | "super" => {
            if let Some((source, name)) = split_use_path(prefix, path_segments(cx.src.text(node))) {
                out.push((source, ImportName::Item { name }, None));
            }
        }
        _ => {}
    }
}

/// Splits a full use path into its source prefix and imported name; a final
/// `self` (`use a::b::{self}`) imports the module `b` itself.
fn split_use_path(prefix: &[String], segments: Vec<String>) -> Option<(Vec<String>, String)> {
    let mut full = prefix.to_vec();
    full.extend(segments);
    if full.last().is_some_and(|last| last == "self") && full.len() > 1 {
        full.pop();
    }
    let name = full.pop()?;
    Some((full, name))
}

fn extern_crate(cx: &mut Context<'_>, node: Node<'_>, scope: &Scope) {
    let Some(name) = name_of(cx, node) else {
        return;
    };
    let alias = node
        .child_by_field_name("alias")
        .map(|a| strip_raw(cx.src.text(a)).to_owned());
    let reexport = named_children(node)
        .first()
        .is_some_and(|first| first.kind() == "visibility_modifier");
    let span = cx.src.node_span(node);
    cx.model.imports.push(Import {
        scope: scope.id.clone(),
        source: ImportSource::Path {
            segments: Vec::new(),
        },
        name: ImportName::Item { name },
        alias,
        reexport,
        span,
    });
}

// --- References ------------------------------------------------------------

/// Generic bounds and `where` clauses of an item.
fn bounds(cx: &mut Context<'_>, node: Node<'_>, from: &str, member: Option<&str>, scope: &Scope) {
    if let Some(parameters) = node.child_by_field_name("type_parameters") {
        for parameter in named_children(parameters) {
            if let Some(b) = parameter.child_by_field_name("bounds") {
                type_refs(cx, b, from, member, ReferenceKind::Bound, &scope.generics);
            }
            if let Some(default) = parameter.child_by_field_name("default_type") {
                type_refs(
                    cx,
                    default,
                    from,
                    member,
                    ReferenceKind::Bound,
                    &scope.generics,
                );
            }
        }
    }
    for clause in children(node) {
        if clause.kind() == "where_clause" {
            type_refs(
                cx,
                clause,
                from,
                member,
                ReferenceKind::Bound,
                &scope.generics,
            );
        }
    }
}

/// Parameter and return types, generic bounds and `where` clauses.
fn signature_refs(
    cx: &mut Context<'_>,
    node: Node<'_>,
    from: &str,
    member: Option<&str>,
    scope: &Scope,
) {
    if let Some(parameters) = node.child_by_field_name("parameters") {
        for parameter in named_children(parameters) {
            if let Some(ty) = parameter.child_by_field_name("type") {
                type_refs(
                    cx,
                    ty,
                    from,
                    member,
                    ReferenceKind::Signature,
                    &scope.generics,
                );
            }
        }
    }
    if let Some(ty) = node.child_by_field_name("return_type") {
        type_refs(
            cx,
            ty,
            from,
            member,
            ReferenceKind::Signature,
            &scope.generics,
        );
    }
    bounds(cx, node, from, member, scope);
}

/// Every named type inside a type expression.
fn type_refs(
    cx: &mut Context<'_>,
    node: Node<'_>,
    from: &str,
    member: Option<&str>,
    kind: ReferenceKind,
    generics: &[String],
) {
    let mut stack = vec![node];
    while let Some(node) = stack.pop() {
        match node.kind() {
            "type_identifier" | "scoped_type_identifier" => {
                let path = path_segments(cx.src.text(node));
                if !is_local(&path, generics) {
                    cx.reference(from, member, kind, path, node);
                }
            }
            "type_binding" => {
                // `Item = T`: `Item` names an associated type, not a type.
                if let Some(ty) = node.child_by_field_name("type") {
                    stack.push(ty);
                }
            }
            "lifetime" | "primitive_type" | "macro_invocation" | "line_comment"
            | "block_comment" => {}
            _ => push_children(&mut stack, node),
        }
    }
}

/// Construction, path calls and named types inside a function body or value.
fn body_refs(
    cx: &mut Context<'_>,
    node: Node<'_>,
    from: &str,
    member: Option<&str>,
    generics: &[String],
) {
    let mut stack = vec![node];
    while let Some(node) = stack.pop() {
        match node.kind() {
            "struct_expression" => {
                if let Some(name) = node.child_by_field_name("name") {
                    let target = name
                        .child_by_field_name("type")
                        .filter(|_| name.kind() == "generic_type_with_turbofish")
                        .unwrap_or(name);
                    let path = path_segments(cx.src.text(target));
                    if !is_local(&path, generics) {
                        cx.reference(from, member, ReferenceKind::Construction, path, name);
                    }
                }
                if let Some(body) = node.child_by_field_name("body") {
                    stack.push(body);
                }
            }
            "call_expression" => {
                if let Some(function) = node.child_by_field_name("function") {
                    let (callee, arguments) = if function.kind() == "generic_function" {
                        (
                            function.child_by_field_name("function"),
                            function.child_by_field_name("type_arguments"),
                        )
                    } else {
                        (Some(function), None)
                    };
                    match callee {
                        Some(callee)
                            if matches!(callee.kind(), "identifier" | "scoped_identifier") =>
                        {
                            let path = path_segments(cx.src.text(callee));
                            if !is_local(&path, generics) {
                                cx.reference(from, member, ReferenceKind::Call, path, callee);
                            }
                        }
                        Some(callee) => stack.push(callee),
                        None => {}
                    }
                    if let Some(arguments) = arguments {
                        stack.push(arguments);
                    }
                }
                if let Some(arguments) = node.child_by_field_name("arguments") {
                    stack.push(arguments);
                }
            }
            "scoped_identifier" | "type_identifier" | "scoped_type_identifier" => {
                let path = path_segments(cx.src.text(node));
                if !is_local(&path, generics) {
                    cx.reference(from, member, ReferenceKind::Use, path, node);
                }
            }
            "type_binding" => {
                if let Some(ty) = node.child_by_field_name("type") {
                    stack.push(ty);
                }
            }
            "macro_invocation" | "line_comment" | "block_comment" | "attribute_item" => {}
            _ => push_children(&mut stack, node),
        }
    }
}

/// Whether a path names a generic parameter, `Self` or nothing at all.
fn is_local(path: &[String], generics: &[String]) -> bool {
    match path.first() {
        None => true,
        Some(first) => first == "Self" || generics.iter().any(|g| g == first),
    }
}

/// The path of a type used as an impl target or bound, without generic
/// arguments (`a::B<T>` is `["a", "B"]`).
fn base_path(cx: &Context<'_>, node: Node<'_>) -> Option<Vec<String>> {
    match node.kind() {
        "type_identifier" | "scoped_type_identifier" => Some(path_segments(cx.src.text(node))),
        "generic_type" => node
            .child_by_field_name("type")
            .and_then(|t| base_path(cx, t)),
        "reference_type" => node
            .child_by_field_name("type")
            .and_then(|t| base_path(cx, t)),
        _ => None,
    }
}

fn generic_arguments(node: Node<'_>) -> Option<Node<'_>> {
    match node.kind() {
        "generic_type" => node.child_by_field_name("type_arguments"),
        "reference_type" => node.child_by_field_name("type").and_then(generic_arguments),
        _ => None,
    }
}

/// Splits a path as written into segments, dropping generic arguments,
/// whitespace and raw-identifier prefixes.
fn path_segments(text: &str) -> Vec<String> {
    let mut depth = 0usize;
    let mut cleaned = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '<' => depth += 1,
            '>' => depth = depth.saturating_sub(1),
            ch if depth == 0 && !ch.is_whitespace() => cleaned.push(ch),
            _ => {}
        }
    }
    cleaned
        .split("::")
        .filter(|segment| !segment.is_empty())
        .map(|segment| strip_raw(segment).to_owned())
        .collect()
}

fn strip_raw(name: &str) -> &str {
    name.strip_prefix("r#").unwrap_or(name)
}

// --- Shared pieces ---------------------------------------------------------

fn name_of(cx: &Context<'_>, node: Node<'_>) -> Option<String> {
    let name = node.child_by_field_name("name")?;
    if name.is_missing() {
        return None;
    }
    let text = strip_raw(cx.src.text(name));
    (!text.is_empty()).then(|| text.to_owned())
}

fn new_symbol(
    cx: &mut Context<'_>,
    node: Node<'_>,
    scope: &Scope,
    kind: SymbolKind,
    name: String,
    body: Option<Node<'_>>,
) -> Symbol {
    let lead = leading(cx, node);
    let id = cx.symbol_id(scope.id.as_deref(), kind.tag(), &name);
    let (visibility, visibility_modifier) = visibility(cx, node);
    Symbol {
        id,
        language: SourceLanguage::Rust,
        kind,
        name,
        scope: scope.names.clone(),
        parent: scope.id.clone(),
        signature: header(cx, node, body),
        visibility,
        visibility_modifier,
        modifiers: Vec::new(),
        stereotypes: Vec::new(),
        is_abstract: false,
        type_parameters: Vec::new(),
        attributes: lead.attributes,
        spans: vec![cx.src.span(lead.start, node.end_byte())],
        documentation: lead.documentation,
        members: Vec::new(),
        completeness: syntax::completeness(node),
    }
}

/// Records the item's generic parameters and returns the scope they extend.
fn generic_scope(cx: &Context<'_>, node: Node<'_>, scope: &Scope, symbol: &mut Symbol) -> Scope {
    let (parameters, names) = generics_of(cx, node);
    symbol.type_parameters = parameters;
    scope.with_generics(names)
}

/// Display text and names of an item's generic parameters (lifetimes have no
/// name that could be mistaken for a type).
fn generics_of(cx: &Context<'_>, node: Node<'_>) -> (Vec<String>, Vec<String>) {
    let mut display = Vec::new();
    let mut names = Vec::new();
    if let Some(parameters) = node.child_by_field_name("type_parameters") {
        for parameter in named_children(parameters) {
            if matches!(
                parameter.kind(),
                "line_comment" | "block_comment" | "attribute_item"
            ) {
                continue;
            }
            display.push(cx.src.collapsed(parameter));
            if matches!(parameter.kind(), "type_parameter" | "const_parameter") {
                if let Some(name) = parameter.child_by_field_name("name") {
                    names.push(cx.src.text(name).to_owned());
                }
            }
        }
    }
    (display, names)
}

fn visibility(cx: &Context<'_>, node: Node<'_>) -> (Visibility, Option<String>) {
    named_children(node)
        .into_iter()
        .find(|child| child.kind() == "visibility_modifier")
        .map(|modifier| visibility_of(cx, modifier))
        .unwrap_or((Visibility::Private, None))
}

fn visibility_of(cx: &Context<'_>, modifier: Node<'_>) -> (Visibility, Option<String>) {
    let text = collapse(cx.src.text(modifier))
        .replace("( ", "(")
        .replace(" )", ")");
    let visibility = if text == "pub" {
        Visibility::Public
    } else {
        Visibility::Restricted
    };
    (visibility, Some(text))
}

fn function_modifiers(cx: &Context<'_>, node: Node<'_>) -> Vec<String> {
    named_children(node)
        .into_iter()
        .filter(|child| child.kind() == "function_modifiers")
        .flat_map(children)
        .map(|modifier| cx.src.collapsed(modifier))
        .collect()
}

/// The declaration header: from after the visibility modifier to the start of
/// `body` (or the end), without a trailing `=` or `;`.
fn header(cx: &Context<'_>, node: Node<'_>, body: Option<Node<'_>>) -> String {
    let start = children(node)
        .into_iter()
        .find(|child| child.kind() == "visibility_modifier")
        .map_or(node.start_byte(), |modifier| modifier.end_byte());
    let end = body.map_or(node.end_byte(), |body| body.start_byte());
    let text = cx.src.text.get(start..end.max(start)).unwrap_or("");
    let text = text
        .trim_end()
        .trim_end_matches(';')
        .trim_end()
        .trim_end_matches('=');
    collapse(text)
}

/// Attributes and outer doc comments directly before `node`. Plain comments
/// between them are skipped; an inner doc comment ends the run.
fn leading(cx: &Context<'_>, node: Node<'_>) -> Leading {
    let mut start = node.start_byte();
    let mut attributes = Vec::new();
    let mut docs = Vec::new();
    let mut previous = node.prev_sibling();
    while let Some(sibling) = previous {
        match sibling.kind() {
            "attribute_item" => {
                start = sibling.start_byte();
                if let Some(doc) = doc_attribute(cx, sibling) {
                    docs.push(doc);
                } else {
                    attributes.push(cx.src.collapsed(sibling));
                }
            }
            "line_comment" | "block_comment" => {
                if sibling.child_by_field_name("inner").is_some() {
                    break;
                }
                if sibling.child_by_field_name("outer").is_some() {
                    start = sibling.start_byte();
                    if let Some(doc) = comment_doc(cx, sibling) {
                        docs.push(doc);
                    }
                }
            }
            _ => break,
        }
        previous = sibling.prev_sibling();
    }
    attributes.reverse();
    docs.reverse();
    Leading {
        start,
        attributes,
        documentation: join_docs(&docs),
    }
}

/// The text of a doc comment (`///`, `//!`, `/** */`, `/*! */`).
fn comment_doc(cx: &Context<'_>, comment: Node<'_>) -> Option<String> {
    let doc = comment.child_by_field_name("doc");
    let text = doc.map_or("", |doc| cx.src.text(doc));
    Some(if comment.kind() == "block_comment" {
        block_doc_text(text)
    } else {
        text.trim_end_matches(['\n', '\r']).to_owned()
    })
}

/// The string of a `#[doc = "…"]` or `#![doc = "…"]` attribute.
fn doc_attribute(cx: &Context<'_>, item: Node<'_>) -> Option<String> {
    let attribute = named_children(item)
        .into_iter()
        .find(|child| child.kind() == "attribute")?;
    let path = named_children(attribute).into_iter().next()?;
    if cx.src.text(path) != "doc" {
        return None;
    }
    let value = attribute.child_by_field_name("value")?;
    let content: String = named_children(value)
        .into_iter()
        .map(|part| cx.src.text(part))
        .collect();
    (value.kind() == "string_literal").then_some(content)
}

/// Joins doc comment lines and removes their common indentation.
fn join_docs(docs: &[String]) -> Option<String> {
    let joined = docs.join("\n");
    let lines: Vec<&str> = joined.split('\n').collect();
    let text = dedent(&lines);
    (!text.is_empty()).then_some(text)
}

/// The file named by `#[path = "…"]`.
fn path_attribute(attribute: &str) -> Option<String> {
    let inner = attribute.strip_prefix("#[")?.strip_suffix(']')?.trim();
    let value = inner
        .strip_prefix("path")?
        .trim_start()
        .strip_prefix('=')?
        .trim();
    let value = value.strip_prefix('"')?.strip_suffix('"')?;
    Some(value.to_owned())
}

fn macro_diagnostic(cx: &mut Context<'_>, node: Node<'_>) {
    let name = node
        .child_by_field_name("macro")
        .map_or_else(String::new, |m| cx.src.collapsed(m));
    let span = cx.src.node_span(node);
    cx.model.diagnostics.push(Diagnostic {
        code: DiagnosticCode::MacroNotExpanded,
        message: format!("`{name}!` is not expanded; declarations it generates are not shown"),
        span: Some(span),
    });
}
