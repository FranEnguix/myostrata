//! JavaScript and TypeScript declarations: classes, interfaces, enums, type
//! aliases, namespaces, named functions and bindings, ES module imports and
//! exports, and literal CommonJS `require`/`module.exports` forms. Nothing is
//! evaluated: dynamic imports, prototype mutation and computed exports are
//! not followed, and structural compatibility never implies `implements`.

use std::collections::HashSet;

use tree_sitter::Node;

use super::model::{
    Export, Import, ImportName, ImportSource, Member, MemberKind, ReferenceKind, SourceSpan,
    Symbol, SymbolKind, Visibility,
};
use super::parse::SourceLanguage;
use super::syntax::{
    self, block_doc_text, children, collapse, named_children, push_children, Context, Members,
};

#[derive(Clone, Default)]
struct Scope {
    /// The enclosing namespace, or `None` for the module.
    id: Option<String>,
    names: Vec<String>,
    generics: Vec<String>,
}

/// How a declaration was introduced, for modifiers and span start.
#[derive(Clone, Copy, Default)]
struct Wrapper<'t> {
    /// The outermost node of the declaration (an `export` statement, an
    /// ambient declaration), whose leading JSDoc belongs to it.
    outer: Option<Node<'t>>,
    exported: bool,
    default: bool,
    declare: bool,
}

pub(super) fn extract(cx: &mut Context<'_>, root: Node<'_>) {
    cx.model.documentation = file_documentation(cx, root);
    statements(cx, root, &Scope::default());
    mark_exported(cx);
}

fn statements(cx: &mut Context<'_>, block: Node<'_>, scope: &Scope) {
    for node in named_children(block) {
        statement(cx, node, scope, Wrapper::default());
    }
}

fn statement<'t>(cx: &mut Context<'_>, node: Node<'t>, scope: &Scope, wrapper: Wrapper<'t>) {
    match node.kind() {
        "import_statement" => import_statement(cx, node, scope),
        "export_statement" => export_statement(cx, node, scope),
        "class_declaration" | "abstract_class_declaration" => {
            class(cx, node, scope, wrapper, Naming::OwnOr(None));
        }
        "function_declaration" | "generator_function_declaration" | "function_signature" => {
            function(cx, node, scope, wrapper, Naming::OwnOr(None));
        }
        "lexical_declaration" | "variable_declaration" => {
            variables(cx, node, scope, wrapper);
        }
        "interface_declaration" => interface(cx, node, scope, wrapper),
        "enum_declaration" => enumeration(cx, node, scope, wrapper),
        "type_alias_declaration" => type_alias(cx, node, scope, wrapper),
        "internal_module" | "module" => namespace(cx, node, scope, wrapper),
        "ambient_declaration" => {
            let inner = Wrapper {
                outer: Some(wrapper.outer.unwrap_or(node)),
                declare: true,
                ..wrapper
            };
            for child in named_children(node) {
                if child.kind() == "statement_block" {
                    // `declare global { … }` augments the global scope.
                    global_augmentation(cx, node, child, scope, inner);
                } else {
                    statement(cx, child, scope, inner);
                }
            }
        }
        "expression_statement" => {
            for child in named_children(node) {
                match child.kind() {
                    "internal_module" | "module" => namespace(cx, child, scope, wrapper),
                    "assignment_expression" => commonjs_export(cx, node, child, scope),
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

// --- Modules ---------------------------------------------------------------

fn import_statement(cx: &mut Context<'_>, node: Node<'_>, scope: &Scope) {
    let Some(source) = node
        .child_by_field_name("source")
        .and_then(|s| string_value(cx, s))
    else {
        // `import x = require("y")` (TypeScript).
        if let Some(clause) = named_children(node)
            .into_iter()
            .find(|c| c.kind() == "import_require_clause")
        {
            let alias = named_children(clause)
                .into_iter()
                .find(|c| c.kind() == "identifier")
                .map(|c| cx.src.text(c).to_owned());
            let specifier = clause
                .child_by_field_name("source")
                .and_then(|s| string_value(cx, s));
            if let Some(specifier) = specifier {
                push_import(
                    cx,
                    node,
                    scope,
                    specifier,
                    ImportName::Namespace,
                    alias,
                    false,
                );
            }
        }
        return;
    };
    let clause = named_children(node)
        .into_iter()
        .find(|c| c.kind() == "import_clause");
    let Some(clause) = clause else {
        push_import(cx, node, scope, source, ImportName::Module, None, false);
        return;
    };
    for part in named_children(clause) {
        match part.kind() {
            "identifier" => {
                let alias = Some(cx.src.text(part).to_owned());
                push_import(
                    cx,
                    node,
                    scope,
                    source.clone(),
                    ImportName::Default,
                    alias,
                    false,
                );
            }
            "namespace_import" => {
                let alias = named_children(part)
                    .into_iter()
                    .find(|c| c.kind() == "identifier")
                    .map(|c| cx.src.text(c).to_owned());
                push_import(
                    cx,
                    node,
                    scope,
                    source.clone(),
                    ImportName::Namespace,
                    alias,
                    false,
                );
            }
            "named_imports" => {
                for specifier in named_children(part) {
                    if specifier.kind() != "import_specifier" {
                        continue;
                    }
                    let Some(name) = specifier.child_by_field_name("name") else {
                        continue;
                    };
                    let name = module_export_name(cx, name);
                    let alias = specifier
                        .child_by_field_name("alias")
                        .map(|a| cx.src.text(a).to_owned());
                    let imported = if name == "default" {
                        ImportName::Default
                    } else {
                        ImportName::Item { name }
                    };
                    push_import(cx, node, scope, source.clone(), imported, alias, false);
                }
            }
            _ => {}
        }
    }
}

fn push_import(
    cx: &mut Context<'_>,
    node: Node<'_>,
    scope: &Scope,
    specifier: String,
    name: ImportName,
    alias: Option<String>,
    reexport: bool,
) {
    let alias = match (&name, alias) {
        (ImportName::Item { name }, Some(alias)) if *name == alias => None,
        (_, alias) => alias,
    };
    let span = cx.src.node_span(node);
    cx.model.imports.push(Import {
        scope: scope.id.clone(),
        source: ImportSource::Specifier { specifier },
        name,
        alias,
        reexport,
        span,
    });
}

fn export_statement(cx: &mut Context<'_>, node: Node<'_>, scope: &Scope) {
    let is_default = children(node).iter().any(|c| c.kind() == "default");
    let wrapper = Wrapper {
        outer: Some(node),
        exported: true,
        default: is_default,
        declare: false,
    };
    if let Some(declaration) = node.child_by_field_name("declaration") {
        statement(cx, declaration, scope, wrapper);
        return;
    }
    let source = node
        .child_by_field_name("source")
        .and_then(|s| string_value(cx, s));
    if let Some(value) = node.child_by_field_name("value") {
        default_export(cx, node, value, scope, wrapper);
        return;
    }
    for part in children(node) {
        match part.kind() {
            "export_clause" => {
                for specifier in named_children(part) {
                    if specifier.kind() != "export_specifier" {
                        continue;
                    }
                    let Some(name) = specifier.child_by_field_name("name") else {
                        continue;
                    };
                    let local = module_export_name(cx, name);
                    let exported = specifier
                        .child_by_field_name("alias")
                        .map_or_else(|| local.clone(), |a| module_export_name(cx, a));
                    match &source {
                        Some(specifier_text) => {
                            let imported = if local == "default" {
                                ImportName::Default
                            } else {
                                ImportName::Item { name: local }
                            };
                            push_import(
                                cx,
                                node,
                                scope,
                                specifier_text.clone(),
                                imported,
                                Some(exported),
                                true,
                            );
                        }
                        None => {
                            let span = cx.src.exact_span(specifier);
                            cx.model.exports.push(Export {
                                scope: scope.id.clone(),
                                name: exported,
                                local: Some(local),
                                span,
                            });
                        }
                    }
                }
            }
            "*" => {
                if let Some(specifier) = &source {
                    push_import(
                        cx,
                        node,
                        scope,
                        specifier.clone(),
                        ImportName::Glob,
                        None,
                        true,
                    );
                }
            }
            "namespace_export" => {
                let alias = named_children(part)
                    .into_iter()
                    .next()
                    .map(|a| module_export_name(cx, a));
                if let Some(specifier) = &source {
                    push_import(
                        cx,
                        node,
                        scope,
                        specifier.clone(),
                        ImportName::Namespace,
                        alias,
                        true,
                    );
                }
            }
            _ => {}
        }
    }
}

/// `export default <expression>`: a named or anonymous class or function
/// becomes a declaration; an identifier exports that binding.
fn default_export<'t>(
    cx: &mut Context<'_>,
    node: Node<'t>,
    value: Node<'t>,
    scope: &Scope,
    wrapper: Wrapper<'t>,
) {
    match value.kind() {
        "class" => class(
            cx,
            value,
            scope,
            wrapper,
            Naming::OwnOr(Some("default".to_owned())),
        ),
        "function_expression" | "function" | "generator_function" | "arrow_function" => {
            function(
                cx,
                value,
                scope,
                wrapper,
                Naming::OwnOr(Some("default".to_owned())),
            );
        }
        _ => {
            let span = cx.src.node_span(node);
            let local = dotted(cx, value)
                .filter(|path| path.len() == 1)
                .map(|mut path| path.remove(0));
            cx.model.exports.push(Export {
                scope: scope.id.clone(),
                name: "default".to_owned(),
                local,
                span,
            });
        }
    }
}

/// `module.exports = X`, `module.exports.name = X` and `exports.name = X`.
fn commonjs_export(cx: &mut Context<'_>, statement: Node<'_>, assignment: Node<'_>, scope: &Scope) {
    let (Some(left), Some(right)) = (
        assignment.child_by_field_name("left"),
        assignment.child_by_field_name("right"),
    ) else {
        return;
    };
    let Some(target) = dotted(cx, left) else {
        return;
    };
    let name = match target.as_slice() {
        [module, exports] if module == "module" && exports == "exports" => "default".to_owned(),
        [module, exports, name] if module == "module" && exports == "exports" => name.clone(),
        [exports, name] if exports == "exports" => name.clone(),
        _ => return,
    };
    let wrapper = Wrapper {
        outer: Some(statement),
        exported: true,
        default: name == "default",
        declare: false,
    };
    match right.kind() {
        "class" => class(cx, right, scope, wrapper, Naming::OwnOr(Some(name))),
        "function_expression" | "function" | "arrow_function" | "generator_function" => {
            function(cx, right, scope, wrapper, Naming::OwnOr(Some(name)));
        }
        "object" if name == "default" => {
            for property in named_children(right) {
                let (exported, local) = match property.kind() {
                    "shorthand_property_identifier" => {
                        let text = cx.src.text(property).to_owned();
                        (text.clone(), Some(text))
                    }
                    "pair" => {
                        let key = property
                            .child_by_field_name("key")
                            .map(|k| cx.src.text(k).to_owned());
                        let value = property
                            .child_by_field_name("value")
                            .and_then(|v| dotted(cx, v))
                            .filter(|p| p.len() == 1)
                            .map(|mut p| p.remove(0));
                        match key {
                            Some(key) => (key, value),
                            None => continue,
                        }
                    }
                    _ => continue,
                };
                let span = cx.src.exact_span(property);
                cx.model.exports.push(Export {
                    scope: scope.id.clone(),
                    name: exported,
                    local,
                    span,
                });
            }
        }
        _ => {
            let local = dotted(cx, right)
                .filter(|p| p.len() == 1)
                .map(|mut p| p.remove(0));
            let span = cx.src.node_span(statement);
            cx.model.exports.push(Export {
                scope: scope.id.clone(),
                name,
                local,
                span,
            });
        }
    }
}

/// Declarations named in a local export list are public.
fn mark_exported(cx: &mut Context<'_>) {
    let exported: Vec<(Option<String>, String)> = cx
        .model
        .exports
        .iter()
        .filter_map(|e| e.local.clone().map(|local| (e.scope.clone(), local)))
        .collect();
    for symbol in &mut cx.model.symbols {
        if symbol.visibility == Visibility::Private
            && exported
                .iter()
                .any(|(scope, local)| *scope == symbol.parent && *local == symbol.name)
        {
            symbol.visibility = Visibility::Public;
            symbol.visibility_modifier = Some("export".to_owned());
        }
    }
}

// --- Declarations ----------------------------------------------------------

/// How an unnamed or bound class or function expression is named.
#[derive(Clone)]
enum Naming {
    /// Its own name, if any, else this one (`export default class {}`).
    OwnOr(Option<String>),
    /// The binding's name (`const A = class B {}` is `A`).
    Bound(String),
}

impl Naming {
    fn resolve(self, own: Option<String>) -> Option<String> {
        match self {
            Self::OwnOr(fallback) => own.or(fallback),
            Self::Bound(name) => Some(name),
        }
    }
}

fn class<'t>(
    cx: &mut Context<'_>,
    node: Node<'t>,
    scope: &Scope,
    wrapper: Wrapper<'t>,
    naming: Naming,
) {
    let Some(name) = naming.resolve(name_of(cx, node)) else {
        return;
    };
    let body = node.child_by_field_name("body");
    let mut symbol = new_symbol(cx, node, scope, wrapper, SymbolKind::Class, name);
    if node.kind() == "abstract_class_declaration" {
        symbol.is_abstract = true;
        symbol.modifiers.push("abstract".to_owned());
    }
    symbol.signature = header(cx, node, body);
    let (parameters, generics) = type_parameters(cx, node, &scope.generics);
    symbol.type_parameters = parameters;
    let id = symbol.id.clone();
    bound_refs(cx, node, &id, None, &generics);
    let locals = HashSet::new();
    for decorator in decorators(node, wrapper.outer) {
        symbol.attributes.push(cx.src.collapsed(decorator));
        decorator_ref(cx, decorator, &id, None);
    }
    if let Some(heritage) = named_children(node)
        .into_iter()
        .find(|c| c.kind() == "class_heritage")
    {
        heritage_refs(cx, heritage, &id, &generics, &locals);
    }
    let index = cx.model.symbols.len();
    cx.model.symbols.push(symbol);

    let mut members = Members::default();
    let mut declared = HashSet::new();
    let mut constructor = None;
    for member in body.map(named_children).unwrap_or_default() {
        if member.kind() == "method_definition"
            && member
                .child_by_field_name("name")
                .is_some_and(|n| cx.src.text(n) == "constructor")
        {
            constructor = Some(member);
        }
        class_member(cx, member, &id, &generics, &mut members, &mut declared);
    }
    if cx.model.language == SourceLanguage::JavaScript {
        if let Some(constructor) = constructor {
            this_fields(cx, constructor, &mut members, &mut declared);
        }
    }
    let symbol = &mut cx.model.symbols[index];
    symbol.members = members.list;
    if symbol.members.iter().any(|m| m.is_abstract) {
        symbol.is_abstract = true;
    }
}

fn heritage_refs(
    cx: &mut Context<'_>,
    heritage: Node<'_>,
    id: &str,
    generics: &[String],
    locals: &HashSet<String>,
) {
    for clause in named_children(heritage) {
        match clause.kind() {
            "extends_clause" => {
                for value in named_children(clause) {
                    if value.kind() == "type_arguments" {
                        type_refs(cx, value, id, None, ReferenceKind::Use, generics);
                    } else {
                        extends_value(cx, value, id, generics, locals);
                    }
                }
            }
            "implements_clause" => {
                for ty in named_children(clause) {
                    match type_base(cx, ty) {
                        Some(path) if !is_generic(&path, generics) => {
                            cx.reference(id, None, ReferenceKind::Implements, path, ty);
                            if let Some(arguments) = ty.child_by_field_name("type_arguments") {
                                type_refs(cx, arguments, id, None, ReferenceKind::Use, generics);
                            }
                        }
                        _ => type_refs(cx, ty, id, None, ReferenceKind::Use, generics),
                    }
                }
            }
            // JavaScript: `extends <expression>` directly in the heritage.
            _ => extends_value(cx, clause, id, generics, locals),
        }
    }
}

/// The superclass expression: a name or member path is a generalization;
/// anything else (a mixin call) only contributes the names it calls.
fn extends_value(
    cx: &mut Context<'_>,
    value: Node<'_>,
    id: &str,
    generics: &[String],
    locals: &HashSet<String>,
) {
    match dotted(cx, value) {
        Some(path) => cx.reference(id, None, ReferenceKind::Extends, path, value),
        None => value_refs(cx, value, id, None, locals, generics),
    }
}

fn class_member(
    cx: &mut Context<'_>,
    node: Node<'_>,
    owner: &str,
    generics: &[String],
    members: &mut Members,
    declared: &mut HashSet<String>,
) {
    match node.kind() {
        "method_definition" | "method_signature" | "abstract_method_signature" => {
            method(cx, node, owner, generics, members, true);
        }
        "public_field_definition" | "field_definition" => {
            let Some(name_node) = node
                .child_by_field_name("name")
                .or_else(|| node.child_by_field_name("property"))
            else {
                return;
            };
            let name = property_name(cx, name_node);
            declared.insert(name.clone());
            let id = members.next_id(MemberKind::Field.tag(), &name);
            let annotation = node.child_by_field_name("type");
            if let Some(annotation) = annotation {
                type_refs(
                    cx,
                    annotation,
                    owner,
                    Some(&id),
                    ReferenceKind::Field,
                    generics,
                );
            }
            if let Some(value) = node.child_by_field_name("value") {
                value_refs(cx, value, owner, Some(&id), &HashSet::new(), generics);
            }
            let tokens = modifier_tokens(cx, node);
            let (visibility, visibility_modifier) = member_visibility(cx, node, name_node);
            let optional = children(node).iter().any(|c| c.kind() == "?");
            let signature = format!(
                "{name}{}{}",
                if optional { "?" } else { "" },
                annotation.map_or_else(String::new, |a| cx.src.collapsed(a))
            );
            let mut attributes = Vec::new();
            for decorator in decorators(node, None) {
                attributes.push(cx.src.collapsed(decorator));
                decorator_ref(cx, decorator, owner, Some(&id));
            }
            members.list.push(Member {
                id,
                kind: MemberKind::Field,
                name,
                signature,
                visibility,
                visibility_modifier,
                is_static: tokens.iter().any(|t| t == "static"),
                is_abstract: tokens.iter().any(|t| t == "abstract"),
                modifiers: tokens,
                attributes,
                spans: vec![member_span(cx, node)],
                documentation: jsdoc(cx, node),
                completeness: syntax::completeness(node),
            });
        }
        "index_signature" => signature_member(
            cx,
            node,
            MemberKind::IndexSignature,
            "[index]",
            owner,
            generics,
            members,
        ),
        "class_static_block" => {
            if let Some(body) = node.child_by_field_name("body") {
                let locals = local_names(cx, None, body);
                value_refs(cx, body, owner, None, &locals, generics);
            }
        }
        _ => {}
    }
}

fn method(
    cx: &mut Context<'_>,
    node: Node<'_>,
    owner: &str,
    generics: &[String],
    members: &mut Members,
    in_class: bool,
) {
    let Some(name_node) = node.child_by_field_name("name") else {
        return;
    };
    let name = property_name(cx, name_node);
    let tokens = children(node);
    let kind = if name == "constructor" {
        MemberKind::Constructor
    } else if tokens.iter().any(|t| t.kind() == "get") {
        MemberKind::Getter
    } else if tokens.iter().any(|t| t.kind() == "set") {
        MemberKind::Setter
    } else {
        MemberKind::Method
    };
    let id = members.next_id(kind.tag(), &name);
    let (_, own_generics) = type_parameters(cx, node, generics);
    signature_refs(cx, node, owner, Some(&id), &own_generics);
    let body = node.child_by_field_name("body");
    if let Some(body) = body {
        let locals = local_names(cx, node.child_by_field_name("parameters"), body);
        value_refs(cx, body, owner, Some(&id), &locals, &own_generics);
    }
    let mut modifiers = modifier_tokens(cx, node);
    if in_class && node.kind() == "method_signature" {
        modifiers.push("signature".to_owned());
    }
    let is_abstract =
        node.kind() == "abstract_method_signature" || modifiers.iter().any(|m| m == "abstract");
    let (visibility, visibility_modifier) = member_visibility(cx, node, name_node);
    let mut attributes = Vec::new();
    for decorator in decorators(node, None) {
        attributes.push(cx.src.collapsed(decorator));
        decorator_ref(cx, decorator, owner, Some(&id));
    }
    let signature = text_between(
        cx,
        name_node.start_byte(),
        body.map_or(node.end_byte(), |b| b.start_byte()),
    );
    members.list.push(Member {
        id,
        kind,
        name,
        signature,
        visibility,
        visibility_modifier,
        is_static: modifiers.iter().any(|m| m == "static"),
        is_abstract,
        modifiers,
        attributes,
        spans: vec![member_span(cx, node)],
        documentation: jsdoc(cx, node),
        completeness: syntax::completeness(node),
    });
    // TypeScript parameter properties declare fields.
    if kind == MemberKind::Constructor {
        parameter_properties(cx, node, owner, generics, members);
    }
}

fn parameter_properties(
    cx: &mut Context<'_>,
    constructor: Node<'_>,
    owner: &str,
    generics: &[String],
    members: &mut Members,
) {
    let Some(parameters) = constructor.child_by_field_name("parameters") else {
        return;
    };
    for parameter in named_children(parameters) {
        let tokens = modifier_tokens(cx, parameter);
        let accessibility = named_children(parameter)
            .into_iter()
            .find(|c| c.kind() == "accessibility_modifier");
        if accessibility.is_none() && !tokens.iter().any(|t| t == "readonly") {
            continue;
        }
        let Some(pattern) = parameter.child_by_field_name("pattern") else {
            continue;
        };
        if pattern.kind() != "identifier" {
            continue;
        }
        let name = cx.src.text(pattern).to_owned();
        let id = members.next_id(MemberKind::Field.tag(), &name);
        let annotation = parameter.child_by_field_name("type");
        if let Some(annotation) = annotation {
            type_refs(
                cx,
                annotation,
                owner,
                Some(&id),
                ReferenceKind::Field,
                generics,
            );
        }
        let (visibility, visibility_modifier) = match accessibility {
            Some(modifier) => accessibility_of(cx, modifier),
            None => (Visibility::Public, None),
        };
        members.list.push(Member {
            id,
            kind: MemberKind::Field,
            signature: format!(
                "{name}{}",
                annotation.map_or_else(String::new, |a| cx.src.collapsed(a))
            ),
            name,
            visibility,
            visibility_modifier,
            is_static: false,
            is_abstract: false,
            modifiers: tokens,
            attributes: Vec::new(),
            spans: vec![cx.src.node_span(parameter)],
            documentation: None,
            completeness: syntax::completeness(parameter),
        });
    }
}

/// JavaScript `this.name = …` in a constructor (outside nested functions)
/// declares an instance field.
fn this_fields(
    cx: &mut Context<'_>,
    constructor: Node<'_>,
    members: &mut Members,
    declared: &mut HashSet<String>,
) {
    let Some(body) = constructor.child_by_field_name("body") else {
        return;
    };
    let mut stack = vec![body];
    while let Some(node) = stack.pop() {
        match node.kind() {
            "function_declaration"
            | "function_expression"
            | "function"
            | "class"
            | "class_declaration"
            | "method_definition" => {}
            "assignment_expression" => {
                if let Some(left) = node.child_by_field_name("left") {
                    let object = left.child_by_field_name("object");
                    let property = left.child_by_field_name("property");
                    if let (Some(object), Some(property)) = (object, property) {
                        let name = cx.src.text(property).to_owned();
                        if left.kind() == "member_expression"
                            && object.kind() == "this"
                            && declared.insert(name.clone())
                        {
                            let id = members.next_id(MemberKind::Field.tag(), &name);
                            let statement = node.parent().unwrap_or(node);
                            let private = name.starts_with('#');
                            members.list.push(Member {
                                id,
                                kind: MemberKind::Field,
                                signature: name.clone(),
                                name,
                                visibility: if private {
                                    Visibility::Private
                                } else {
                                    Visibility::Public
                                },
                                visibility_modifier: private.then(|| "#".to_owned()),
                                is_static: false,
                                is_abstract: false,
                                modifiers: Vec::new(),
                                attributes: Vec::new(),
                                spans: vec![cx.src.node_span(statement)],
                                documentation: None,
                                completeness: syntax::completeness(statement),
                            });
                        }
                    }
                }
                if let Some(right) = node.child_by_field_name("right") {
                    stack.push(right);
                }
            }
            _ => push_children(&mut stack, node),
        }
    }
}

fn function<'t>(
    cx: &mut Context<'_>,
    node: Node<'t>,
    scope: &Scope,
    wrapper: Wrapper<'t>,
    naming: Naming,
) {
    let Some(name) = naming.resolve(name_of(cx, node)) else {
        return;
    };
    let body = node.child_by_field_name("body");
    let mut symbol = new_symbol(cx, node, scope, wrapper, SymbolKind::Function, name);
    symbol.signature = header(cx, node, body);
    function_details(cx, node, body, scope, &mut symbol);
    cx.model.symbols.push(symbol);
}

/// Modifiers, generics and references of a function-like node.
fn function_details(
    cx: &mut Context<'_>,
    node: Node<'_>,
    body: Option<Node<'_>>,
    scope: &Scope,
    symbol: &mut Symbol,
) {
    for token in children(node) {
        match token.kind() {
            "async" => symbol.modifiers.push("async".to_owned()),
            "*" => symbol.modifiers.push("*".to_owned()),
            _ => {}
        }
    }
    if node.kind() == "function_signature" {
        symbol.modifiers.push("signature".to_owned());
    }
    let (parameters, generics) = type_parameters(cx, node, &scope.generics);
    symbol.type_parameters = parameters;
    let id = symbol.id.clone();
    signature_refs(cx, node, &id, None, &generics);
    if let Some(body) = body {
        let locals = local_names(cx, node.child_by_field_name("parameters"), body);
        value_refs(cx, body, &id, None, &locals, &generics);
    }
}

/// `const`/`let`/`var` bindings: functions and classes bound to a name become
/// those declarations, literal `require` calls are imports, and other
/// bindings are constants or variables.
fn variables<'t>(cx: &mut Context<'_>, node: Node<'t>, scope: &Scope, wrapper: Wrapper<'t>) {
    let keyword = node
        .child_by_field_name("kind")
        .map_or("var", |k| cx.src.text(k))
        .to_owned();
    for declarator in named_children(node) {
        if declarator.kind() != "variable_declarator" {
            continue;
        }
        let Some(name_node) = declarator.child_by_field_name("name") else {
            continue;
        };
        let value = declarator.child_by_field_name("value");
        if let Some(specifier) = value.and_then(|v| require_specifier(cx, v)) {
            commonjs_import(cx, node, name_node, specifier, scope);
            continue;
        }
        if name_node.kind() != "identifier" {
            continue;
        }
        let name = cx.src.text(name_node).to_owned();
        let declarator_wrapper = Wrapper {
            outer: Some(wrapper.outer.unwrap_or(node)),
            ..wrapper
        };
        match value.map(|v| v.kind()) {
            Some("arrow_function" | "function_expression" | "function" | "generator_function") => {
                let Some(value) = value else { continue };
                let body = value.child_by_field_name("body");
                let mut symbol = new_symbol(
                    cx,
                    declarator,
                    scope,
                    declarator_wrapper,
                    SymbolKind::Function,
                    name.clone(),
                );
                let header_end = body.map_or(value.end_byte(), |b| b.start_byte());
                symbol.signature = format!(
                    "{keyword} {}",
                    text_between(cx, declarator.start_byte(), header_end)
                );
                function_details(cx, value, body, scope, &mut symbol);
                cx.model.symbols.push(symbol);
            }
            Some("class") => {
                let Some(value) = value else { continue };
                class(
                    cx,
                    value,
                    scope,
                    declarator_wrapper,
                    Naming::Bound(name.clone()),
                );
            }
            _ => {
                let kind = if keyword == "const" {
                    SymbolKind::Constant
                } else {
                    SymbolKind::Variable
                };
                let mut symbol = new_symbol(
                    cx,
                    declarator,
                    scope,
                    declarator_wrapper,
                    kind,
                    name.clone(),
                );
                let annotation = declarator.child_by_field_name("type");
                symbol.signature = format!(
                    "{keyword} {name}{}",
                    annotation.map_or_else(String::new, |a| cx.src.collapsed(a))
                );
                let id = symbol.id.clone();
                if let Some(annotation) = annotation {
                    type_refs(
                        cx,
                        annotation,
                        &id,
                        None,
                        ReferenceKind::Signature,
                        &scope.generics,
                    );
                }
                if let Some(value) = value {
                    value_refs(cx, value, &id, None, &HashSet::new(), &scope.generics);
                }
                cx.model.symbols.push(symbol);
            }
        }
    }
}

/// `const x = require("m")` and `const { a, b: c } = require("m")`.
fn commonjs_import(
    cx: &mut Context<'_>,
    statement: Node<'_>,
    pattern: Node<'_>,
    specifier: String,
    scope: &Scope,
) {
    match pattern.kind() {
        "identifier" => {
            let alias = Some(cx.src.text(pattern).to_owned());
            push_import(
                cx,
                statement,
                scope,
                specifier,
                ImportName::Namespace,
                alias,
                false,
            );
        }
        "object_pattern" => {
            for property in named_children(pattern) {
                let (name, alias) = match property.kind() {
                    "shorthand_property_identifier_pattern" => {
                        (cx.src.text(property).to_owned(), None)
                    }
                    "pair_pattern" => {
                        let key = property
                            .child_by_field_name("key")
                            .map(|k| cx.src.text(k).to_owned());
                        let value = property
                            .child_by_field_name("value")
                            .filter(|v| v.kind() == "identifier")
                            .map(|v| cx.src.text(v).to_owned());
                        match key {
                            Some(key) => (key, value),
                            None => continue,
                        }
                    }
                    _ => continue,
                };
                push_import(
                    cx,
                    statement,
                    scope,
                    specifier.clone(),
                    ImportName::Item { name },
                    alias,
                    false,
                );
            }
        }
        _ => {}
    }
}

fn require_specifier(cx: &Context<'_>, value: Node<'_>) -> Option<String> {
    if value.kind() != "call_expression" {
        return None;
    }
    let function = value.child_by_field_name("function")?;
    if function.kind() != "identifier" || cx.src.text(function) != "require" {
        return None;
    }
    let arguments = value.child_by_field_name("arguments")?;
    let [argument] = named_children(arguments)[..] else {
        return None;
    };
    string_value(cx, argument)
}

fn interface<'t>(cx: &mut Context<'_>, node: Node<'t>, scope: &Scope, wrapper: Wrapper<'t>) {
    let Some(name) = name_of(cx, node) else {
        return;
    };
    let body = node.child_by_field_name("body");
    let mut symbol = new_symbol(cx, node, scope, wrapper, SymbolKind::Interface, name);
    symbol.signature = header(cx, node, body);
    let (parameters, generics) = type_parameters(cx, node, &scope.generics);
    symbol.type_parameters = parameters;
    let id = symbol.id.clone();
    bound_refs(cx, node, &id, None, &generics);
    if let Some(clause) = named_children(node)
        .into_iter()
        .find(|c| c.kind() == "extends_type_clause")
    {
        for ty in named_children(clause) {
            match type_base(cx, ty) {
                Some(path) if !is_generic(&path, &generics) => {
                    cx.reference(&id, None, ReferenceKind::Extends, path, ty);
                    if let Some(arguments) = ty.child_by_field_name("type_arguments") {
                        type_refs(cx, arguments, &id, None, ReferenceKind::Use, &generics);
                    }
                }
                _ => type_refs(cx, ty, &id, None, ReferenceKind::Use, &generics),
            }
        }
    }
    let mut members = Members::default();
    for member in body.map(named_children).unwrap_or_default() {
        type_member(cx, member, &id, &generics, &mut members);
    }
    symbol.members = members.list;
    cx.model.symbols.push(symbol);
}

/// A member of an interface or object type.
fn type_member(
    cx: &mut Context<'_>,
    node: Node<'_>,
    owner: &str,
    generics: &[String],
    members: &mut Members,
) {
    match node.kind() {
        "property_signature" => {
            let Some(name_node) = node.child_by_field_name("name") else {
                return;
            };
            let name = property_name(cx, name_node);
            let id = members.next_id(MemberKind::Property.tag(), &name);
            let annotation = node.child_by_field_name("type");
            if let Some(annotation) = annotation {
                type_refs(
                    cx,
                    annotation,
                    owner,
                    Some(&id),
                    ReferenceKind::Field,
                    generics,
                );
            }
            let optional = children(node).iter().any(|c| c.kind() == "?");
            members.list.push(Member {
                id,
                kind: MemberKind::Property,
                signature: format!(
                    "{name}{}{}",
                    if optional { "?" } else { "" },
                    annotation.map_or_else(String::new, |a| cx.src.collapsed(a))
                ),
                name,
                visibility: Visibility::Public,
                visibility_modifier: None,
                modifiers: modifier_tokens(cx, node),
                is_static: false,
                is_abstract: false,
                attributes: Vec::new(),
                spans: vec![member_span(cx, node)],
                documentation: jsdoc(cx, node),
                completeness: syntax::completeness(node),
            });
        }
        "method_signature" => method(cx, node, owner, generics, members, false),
        "index_signature" => {
            signature_member(
                cx,
                node,
                MemberKind::IndexSignature,
                "[index]",
                owner,
                generics,
                members,
            );
        }
        "call_signature" => {
            signature_member(
                cx,
                node,
                MemberKind::CallSignature,
                "()",
                owner,
                generics,
                members,
            );
        }
        "construct_signature" => {
            signature_member(
                cx,
                node,
                MemberKind::Constructor,
                "new",
                owner,
                generics,
                members,
            );
        }
        _ => {}
    }
}

/// Index, call and construct signatures: named by their role.
fn signature_member(
    cx: &mut Context<'_>,
    node: Node<'_>,
    kind: MemberKind,
    name: &str,
    owner: &str,
    generics: &[String],
    members: &mut Members,
) {
    let id = members.next_id(kind.tag(), name);
    let (_, own_generics) = type_parameters(cx, node, generics);
    signature_refs(cx, node, owner, Some(&id), &own_generics);
    for field in ["type", "index_type"] {
        if let Some(ty) = node.child_by_field_name(field) {
            type_refs(
                cx,
                ty,
                owner,
                Some(&id),
                ReferenceKind::Signature,
                &own_generics,
            );
        }
    }
    members.list.push(Member {
        id,
        kind,
        name: name.to_owned(),
        signature: cx
            .src
            .collapsed(node)
            .trim_end_matches([';', ','])
            .trim_end()
            .to_owned(),
        visibility: Visibility::Public,
        visibility_modifier: None,
        modifiers: modifier_tokens(cx, node),
        is_static: false,
        is_abstract: false,
        attributes: Vec::new(),
        spans: vec![member_span(cx, node)],
        documentation: jsdoc(cx, node),
        completeness: syntax::completeness(node),
    });
}

fn enumeration<'t>(cx: &mut Context<'_>, node: Node<'t>, scope: &Scope, wrapper: Wrapper<'t>) {
    let Some(name) = name_of(cx, node) else {
        return;
    };
    let body = node.child_by_field_name("body");
    let mut symbol = new_symbol(cx, node, scope, wrapper, SymbolKind::Enum, name);
    symbol.signature = header(cx, node, body);
    if children(node).iter().any(|c| c.kind() == "const") {
        symbol.modifiers.push("const".to_owned());
    }
    let id = symbol.id.clone();
    let mut members = Members::default();
    for variant in body.map(named_children).unwrap_or_default() {
        let name_node = match variant.kind() {
            "enum_assignment" => variant.child_by_field_name("name"),
            "property_identifier" | "string" => Some(variant),
            _ => None,
        };
        let Some(name_node) = name_node else { continue };
        let name = property_name(cx, name_node);
        let member_id = members.next_id(MemberKind::Variant.tag(), &name);
        if let Some(value) = variant.child_by_field_name("value") {
            value_refs(
                cx,
                value,
                &id,
                Some(&member_id),
                &HashSet::new(),
                &scope.generics,
            );
        }
        members.list.push(Member {
            id: member_id,
            kind: MemberKind::Variant,
            name,
            signature: cx.src.collapsed(variant),
            visibility: Visibility::Public,
            visibility_modifier: None,
            modifiers: Vec::new(),
            is_static: false,
            is_abstract: false,
            attributes: Vec::new(),
            spans: vec![member_span(cx, variant)],
            documentation: jsdoc(cx, variant),
            completeness: syntax::completeness(variant),
        });
    }
    symbol.members = members.list;
    cx.model.symbols.push(symbol);
}

fn type_alias<'t>(cx: &mut Context<'_>, node: Node<'t>, scope: &Scope, wrapper: Wrapper<'t>) {
    let Some(name) = name_of(cx, node) else {
        return;
    };
    let mut symbol = new_symbol(cx, node, scope, wrapper, SymbolKind::TypeAlias, name);
    symbol.signature = cx
        .src
        .collapsed(node)
        .trim_end_matches(';')
        .trim_end()
        .to_owned();
    let (parameters, generics) = type_parameters(cx, node, &scope.generics);
    symbol.type_parameters = parameters;
    let id = symbol.id.clone();
    bound_refs(cx, node, &id, None, &generics);
    if let Some(value) = node.child_by_field_name("value") {
        type_refs(cx, value, &id, None, ReferenceKind::Alias, &generics);
    }
    cx.model.symbols.push(symbol);
}

fn global_augmentation<'t>(
    cx: &mut Context<'_>,
    node: Node<'t>,
    body: Node<'t>,
    scope: &Scope,
    wrapper: Wrapper<'t>,
) {
    let mut symbol = new_symbol(
        cx,
        node,
        scope,
        wrapper,
        SymbolKind::Namespace,
        "global".to_owned(),
    );
    symbol.signature = "declare global".to_owned();
    let id = symbol.id.clone();
    cx.model.symbols.push(symbol);
    let mut names = scope.names.clone();
    names.push("global".to_owned());
    let inner = Scope {
        id: Some(id),
        names,
        generics: scope.generics.clone(),
    };
    statements(cx, body, &inner);
}

fn namespace<'t>(cx: &mut Context<'_>, node: Node<'t>, scope: &Scope, wrapper: Wrapper<'t>) {
    let Some(name_node) = node.child_by_field_name("name") else {
        return;
    };
    let name = match name_node.kind() {
        "string" => string_value(cx, name_node).unwrap_or_default(),
        _ => collapse(cx.src.text(name_node)),
    };
    if name.is_empty() {
        return;
    }
    let body = node.child_by_field_name("body");
    let mut symbol = new_symbol(
        cx,
        node,
        scope,
        wrapper,
        SymbolKind::Namespace,
        name.clone(),
    );
    symbol.signature = header(cx, node, body);
    let id = symbol.id.clone();
    cx.model.symbols.push(symbol);
    if let Some(body) = body {
        let mut names = scope.names.clone();
        names.push(name);
        let inner = Scope {
            id: Some(id),
            names,
            generics: scope.generics.clone(),
        };
        statements(cx, body, &inner);
    }
}

// --- References ------------------------------------------------------------

fn signature_refs(
    cx: &mut Context<'_>,
    node: Node<'_>,
    from: &str,
    member: Option<&str>,
    generics: &[String],
) {
    if let Some(parameters) = node.child_by_field_name("parameters") {
        for parameter in named_children(parameters) {
            if let Some(annotation) = parameter.child_by_field_name("type") {
                type_refs(
                    cx,
                    annotation,
                    from,
                    member,
                    ReferenceKind::Signature,
                    generics,
                );
            }
        }
    }
    if let Some(annotation) = node.child_by_field_name("return_type") {
        type_refs(
            cx,
            annotation,
            from,
            member,
            ReferenceKind::Signature,
            generics,
        );
    }
    bound_refs(cx, node, from, member, generics);
}

/// Constraints and defaults of a declaration's type parameters.
fn bound_refs(
    cx: &mut Context<'_>,
    node: Node<'_>,
    from: &str,
    member: Option<&str>,
    generics: &[String],
) {
    if let Some(parameters) = node.child_by_field_name("type_parameters") {
        for parameter in named_children(parameters) {
            for field in ["constraint", "value"] {
                if let Some(bound) = parameter.child_by_field_name(field) {
                    type_refs(cx, bound, from, member, ReferenceKind::Bound, generics);
                }
            }
        }
    }
}

/// Every named type in a TypeScript type expression.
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
            "type_identifier" | "nested_type_identifier" => {
                let path = split_dotted(cx.src.text(node));
                if !is_generic(&path, generics) {
                    cx.reference(from, member, kind, path, node);
                }
            }
            "predefined_type"
            | "literal_type"
            | "this_type"
            | "type_query"
            | "comment"
            | "string"
            | "template_literal_type" => {}
            _ => push_children(&mut stack, node),
        }
    }
}

/// Calls, `new` expressions, JSX components and named types inside a body or
/// value. Names bound locally are not references; calls through `this`
/// need types to resolve.
fn value_refs(
    cx: &mut Context<'_>,
    node: Node<'_>,
    from: &str,
    member: Option<&str>,
    locals: &HashSet<String>,
    generics: &[String],
) {
    let skip = |path: &[String]| {
        path.first().is_none_or(|first| {
            locals.contains(first) || matches!(first.as_str(), "this" | "super" | "require")
        })
    };
    let mut stack = vec![node];
    while let Some(node) = stack.pop() {
        match node.kind() {
            "call_expression" | "new_expression" => {
                let (field, kind) = if node.kind() == "call_expression" {
                    ("function", ReferenceKind::Call)
                } else {
                    ("constructor", ReferenceKind::Construction)
                };
                if let Some(callee) = node.child_by_field_name(field) {
                    match dotted(cx, callee) {
                        Some(path) => {
                            if !skip(&path) {
                                cx.reference(from, member, kind, path, callee);
                            }
                        }
                        None => stack.push(callee),
                    }
                }
                for extra in ["type_arguments", "arguments"] {
                    if let Some(child) = node.child_by_field_name(extra) {
                        stack.push(child);
                    }
                }
            }
            "jsx_opening_element" | "jsx_self_closing_element" => {
                if let Some(name) = node.child_by_field_name("name") {
                    let path = split_dotted(cx.src.text(name));
                    let component = path
                        .first()
                        .and_then(|first| first.chars().next())
                        .is_some_and(char::is_uppercase);
                    if component && !skip(&path) {
                        cx.reference(from, member, ReferenceKind::Use, path, name);
                    }
                }
                for attribute in named_children(node) {
                    if attribute.kind() != "identifier"
                        && attribute.kind() != "member_expression"
                        && attribute.kind() != "nested_identifier"
                    {
                        stack.push(attribute);
                    }
                }
            }
            "type_identifier" | "nested_type_identifier" => {
                let path = split_dotted(cx.src.text(node));
                if !is_generic(&path, generics) {
                    cx.reference(from, member, ReferenceKind::Use, path, node);
                }
            }
            "comment" | "string" | "regex" | "predefined_type" | "literal_type" => {}
            _ => push_children(&mut stack, node),
        }
    }
}

fn decorator_ref(cx: &mut Context<'_>, decorator: Node<'_>, from: &str, member: Option<&str>) {
    let Some(expression) = named_children(decorator).into_iter().next() else {
        return;
    };
    let target = if expression.kind() == "call_expression" {
        expression.child_by_field_name("function")
    } else {
        Some(expression)
    };
    if let Some(path) = target.and_then(|t| dotted(cx, t)) {
        cx.reference(from, member, ReferenceKind::Decorator, path, decorator);
    }
}

/// Names bound inside a function: parameters, declarations, `catch` and loop
/// bindings, and nested function and class names.
fn local_names(cx: &Context<'_>, parameters: Option<Node<'_>>, body: Node<'_>) -> HashSet<String> {
    let mut names = HashSet::new();
    let add_pattern = |pattern: Node<'_>, names: &mut HashSet<String>| {
        let mut stack = vec![pattern];
        while let Some(node) = stack.pop() {
            match node.kind() {
                "identifier" | "shorthand_property_identifier_pattern" => {
                    names.insert(cx.src.text(node).to_owned());
                }
                "type_annotation" => {}
                _ => push_children(&mut stack, node),
            }
        }
    };
    if let Some(parameters) = parameters {
        for parameter in named_children(parameters) {
            let pattern = parameter
                .child_by_field_name("pattern")
                .unwrap_or(parameter);
            add_pattern(pattern, &mut names);
        }
    }
    let mut stack = vec![body];
    while let Some(node) = stack.pop() {
        match node.kind() {
            "variable_declarator" => {
                if let Some(name) = node.child_by_field_name("name") {
                    add_pattern(name, &mut names);
                }
            }
            "function_declaration" | "class_declaration" | "generator_function_declaration" => {
                if let Some(name) = node.child_by_field_name("name") {
                    names.insert(cx.src.text(name).to_owned());
                }
            }
            "catch_clause" => {
                if let Some(parameter) = node.child_by_field_name("parameter") {
                    add_pattern(parameter, &mut names);
                }
            }
            "for_in_statement" => {
                if let Some(left) = node.child_by_field_name("left") {
                    add_pattern(left, &mut names);
                }
            }
            _ => {}
        }
        push_children(&mut stack, node);
    }
    names
}

// --- Shared pieces ---------------------------------------------------------

fn new_symbol(
    cx: &mut Context<'_>,
    node: Node<'_>,
    scope: &Scope,
    wrapper: Wrapper<'_>,
    kind: SymbolKind,
    name: String,
) -> Symbol {
    let id = cx.symbol_id(scope.id.as_deref(), kind.tag(), &name);
    let outer = wrapper.outer.unwrap_or(node);
    let mut modifiers = Vec::new();
    if wrapper.declare {
        modifiers.push("declare".to_owned());
    }
    if wrapper.default {
        modifiers.push("default".to_owned());
    }
    let (visibility, visibility_modifier) = if wrapper.exported {
        (Visibility::Public, Some("export".to_owned()))
    } else {
        (Visibility::Private, None)
    };
    let documentation = jsdoc(cx, outer);
    let start = leading_doc(cx, outer).map_or(outer.start_byte(), |doc| doc.start_byte());
    let language = cx.model.language;
    Symbol {
        id,
        language,
        kind,
        name,
        scope: scope.names.clone(),
        parent: scope.id.clone(),
        signature: String::new(),
        visibility,
        visibility_modifier,
        modifiers,
        stereotypes: Vec::new(),
        is_abstract: false,
        type_parameters: Vec::new(),
        attributes: Vec::new(),
        spans: vec![cx.src.span(start, outer.end_byte())],
        documentation,
        members: Vec::new(),
        completeness: syntax::completeness(outer),
    }
}

fn member_span(cx: &Context<'_>, node: Node<'_>) -> SourceSpan {
    let start = match leading_doc(cx, node) {
        Some(_) => member_start(node),
        None => decorators(node, None)
            .first()
            .map_or(node.start_byte(), |d| d.start_byte().min(node.start_byte())),
    };
    cx.src.span(start, node.end_byte())
}

/// The JSDoc block directly before `node` or before its decorators.
fn leading_doc<'t>(cx: &Context<'_>, node: Node<'t>) -> Option<Node<'t>> {
    let mut previous = node.prev_sibling();
    while let Some(sibling) = previous {
        match sibling.kind() {
            "decorator" => previous = sibling.prev_sibling(),
            "comment" => return cx.src.text(sibling).starts_with("/**").then_some(sibling),
            _ => return None,
        }
    }
    None
}

/// The start of a member including its JSDoc and preceding decorators.
fn member_start(node: Node<'_>) -> usize {
    let mut start = node.start_byte();
    let mut previous = node.prev_sibling();
    while let Some(sibling) = previous {
        match sibling.kind() {
            "decorator" => start = sibling.start_byte(),
            "comment" => {
                start = sibling.start_byte();
                break;
            }
            _ => break,
        }
        previous = sibling.prev_sibling();
    }
    start
}

fn jsdoc(cx: &Context<'_>, node: Node<'_>) -> Option<String> {
    let comment = leading_doc(cx, node)?;
    let text = cx.src.text(comment);
    let inner = text.strip_prefix("/**")?.strip_suffix("*/")?;
    let doc = block_doc_text(inner);
    (!doc.is_empty()).then_some(doc)
}

/// A leading `/** … */` block marked `@file`, `@fileoverview`, `@module` or
/// `@packageDocumentation`.
fn file_documentation(cx: &Context<'_>, root: Node<'_>) -> Option<String> {
    let first = named_children(root).into_iter().next()?;
    if first.kind() != "comment" {
        return None;
    }
    let text = cx.src.text(first);
    let inner = text.strip_prefix("/**")?.strip_suffix("*/")?;
    let marked = ["@file", "@fileoverview", "@module", "@packageDocumentation"]
        .iter()
        .any(|tag| inner.contains(tag));
    marked.then(|| block_doc_text(inner))
}

fn name_of(cx: &Context<'_>, node: Node<'_>) -> Option<String> {
    let name = node.child_by_field_name("name")?;
    let text = cx.src.text(name);
    (!name.is_missing() && !text.is_empty()).then(|| text.to_owned())
}

/// A property name as written; quoted names lose their quotes.
fn property_name(cx: &Context<'_>, node: Node<'_>) -> String {
    match node.kind() {
        "string" => string_value(cx, node).unwrap_or_default(),
        _ => collapse(cx.src.text(node)),
    }
}

fn module_export_name(cx: &Context<'_>, node: Node<'_>) -> String {
    property_name(cx, node)
}

/// Accessibility for a class member: TypeScript modifiers, `#private` names,
/// otherwise public.
fn member_visibility(
    cx: &Context<'_>,
    node: Node<'_>,
    name: Node<'_>,
) -> (Visibility, Option<String>) {
    if let Some(modifier) = named_children(node)
        .into_iter()
        .find(|c| c.kind() == "accessibility_modifier")
    {
        return accessibility_of(cx, modifier);
    }
    if name.kind() == "private_property_identifier" {
        return (Visibility::Private, Some("#".to_owned()));
    }
    (Visibility::Public, None)
}

fn accessibility_of(cx: &Context<'_>, modifier: Node<'_>) -> (Visibility, Option<String>) {
    let text = cx.src.text(modifier).to_owned();
    let visibility = match text.as_str() {
        "private" => Visibility::Private,
        "protected" => Visibility::Protected,
        _ => Visibility::Public,
    };
    (visibility, Some(text))
}

/// Keyword modifiers of a member as written.
fn modifier_tokens(cx: &Context<'_>, node: Node<'_>) -> Vec<String> {
    children(node)
        .into_iter()
        .filter(|c| {
            matches!(
                c.kind(),
                "static" | "readonly" | "abstract" | "async" | "override" | "declare" | "*"
            ) || c.kind() == "override_modifier"
        })
        .map(|c| cx.src.text(c).to_owned())
        .collect()
}

/// Decorators that apply to `node`: those on its `export` statement, those
/// written before it in a class body, and its own.
fn decorators<'t>(node: Node<'t>, outer: Option<Node<'t>>) -> Vec<Node<'t>> {
    let own = |n: Node<'t>| -> Vec<Node<'t>> {
        named_children(n)
            .into_iter()
            .filter(|c| c.kind() == "decorator")
            .collect()
    };
    let mut list = Vec::new();
    if let Some(outer) = outer.filter(|o| *o != node) {
        list.extend(own(outer));
    }
    let mut before = Vec::new();
    let mut previous = node.prev_sibling();
    while let Some(sibling) = previous {
        match sibling.kind() {
            "decorator" => before.push(sibling),
            "comment" => {}
            _ => break,
        }
        previous = sibling.prev_sibling();
    }
    before.reverse();
    list.extend(before);
    list.extend(own(node));
    list
}

/// Display text and names of declared type parameters, plus the generic names
/// in scope inside the declaration.
fn type_parameters(
    cx: &Context<'_>,
    node: Node<'_>,
    outer: &[String],
) -> (Vec<String>, Vec<String>) {
    let mut generics = outer.to_vec();
    let mut display = Vec::new();
    if let Some(parameters) = node.child_by_field_name("type_parameters") {
        for parameter in named_children(parameters) {
            if parameter.kind() != "type_parameter" {
                continue;
            }
            display.push(cx.src.collapsed(parameter));
            if let Some(name) = parameter.child_by_field_name("name") {
                generics.push(cx.src.text(name).to_owned());
            }
        }
    }
    (display, generics)
}

/// The header of a declaration: after decorators, before the body.
fn header(cx: &Context<'_>, node: Node<'_>, body: Option<Node<'_>>) -> String {
    let start = named_children(node)
        .into_iter()
        .rfind(|c| c.kind() == "decorator")
        .map_or(node.start_byte(), |d| d.end_byte());
    text_between(cx, start, body.map_or(node.end_byte(), |b| b.start_byte()))
}

fn text_between(cx: &Context<'_>, start: usize, end: usize) -> String {
    let text = cx.src.text.get(start..end.max(start)).unwrap_or("");
    collapse(text.trim_end().trim_end_matches([';', ',', '{']).trim_end())
}

/// `a.b.c` as segments, if the expression is only names and property access.
fn dotted(cx: &Context<'_>, node: Node<'_>) -> Option<Vec<String>> {
    match node.kind() {
        "identifier" | "type_identifier" | "property_identifier" | "this" | "super" => {
            Some(vec![cx.src.text(node).to_owned()])
        }
        "member_expression" => {
            let mut path = dotted(cx, node.child_by_field_name("object")?)?;
            let property = node.child_by_field_name("property")?;
            if property.kind() != "property_identifier" {
                return None;
            }
            path.push(cx.src.text(property).to_owned());
            Some(path)
        }
        "nested_identifier" | "nested_type_identifier" => Some(split_dotted(cx.src.text(node))),
        _ => None,
    }
}

/// The base name of a type used in `extends` or `implements` (without type
/// arguments).
fn type_base(cx: &Context<'_>, node: Node<'_>) -> Option<Vec<String>> {
    match node.kind() {
        "type_identifier" | "nested_type_identifier" | "identifier" | "nested_identifier" => {
            Some(split_dotted(cx.src.text(node)))
        }
        "generic_type" => node
            .child_by_field_name("name")
            .and_then(|n| type_base(cx, n)),
        _ => None,
    }
}

fn split_dotted(text: &str) -> Vec<String> {
    text.split('.')
        .map(|segment| segment.trim().to_owned())
        .filter(|segment| !segment.is_empty())
        .collect()
}

fn is_generic(path: &[String], generics: &[String]) -> bool {
    match path {
        [] => true,
        [single] => generics.contains(single),
        _ => false,
    }
}

/// The value of a string literal without quotes.
fn string_value(cx: &Context<'_>, node: Node<'_>) -> Option<String> {
    if node.kind() != "string" {
        return None;
    }
    Some(
        named_children(node)
            .into_iter()
            .filter(|n| matches!(n.kind(), "string_fragment" | "escape_sequence"))
            .map(|n| cx.src.text(n))
            .collect(),
    )
}
