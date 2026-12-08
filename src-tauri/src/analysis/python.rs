//! Python declarations: classes, functions, module values, imports and the
//! names they mention. Nothing is imported or evaluated: decorators,
//! metaclasses and dynamic attributes are recorded as written, and only
//! explicit declarations and unambiguous `self.x` assignments become
//! attributes. Underscore prefixes are a naming convention, not access
//! control.

use std::collections::HashSet;

use tree_sitter::Node;

use super::model::{
    Export, Import, ImportName, ImportSource, Member, MemberKind, ReferenceKind, Symbol,
    SymbolKind, Visibility,
};
use super::parse::SourceLanguage;
use super::syntax::{self, collapse, named_children, push_children, Context, Members};

/// Base classes that give a class a recognizable flavor.
const ENUM_BASES: &[&str] = &["Enum", "IntEnum", "StrEnum", "Flag", "IntFlag", "ReprEnum"];
const ABSTRACT_BASES: &[&str] = &["ABC"];
const ABSTRACT_METACLASSES: &[&str] = &["ABCMeta"];
const TYPE_VARIABLE_FACTORIES: &[&str] = &["TypeVar", "ParamSpec", "TypeVarTuple"];

#[derive(Clone, Default)]
struct Scope {
    /// The enclosing class, or `None` for the module.
    id: Option<String>,
    names: Vec<String>,
    generics: Vec<String>,
}

pub(super) fn extract(cx: &mut Context<'_>, root: Node<'_>) {
    cx.model.documentation = docstring(cx, root);
    let mut scope = Scope {
        generics: module_type_variables(cx, root),
        ..Scope::default()
    };
    scope.generics.sort();
    scope.generics.dedup();
    statements(cx, root, &scope);
}

/// Declarations among the statements of a module, including those under
/// module-level `if`, `try` and `with` blocks (each variant is kept).
fn statements(cx: &mut Context<'_>, block: Node<'_>, scope: &Scope) {
    for node in named_children(block) {
        match node.kind() {
            "class_definition" | "function_definition" | "decorated_definition" => {
                definition(cx, node, scope);
            }
            "expression_statement" => module_assignment(cx, node, scope),
            "type_alias_statement" => type_alias_statement(cx, node, scope),
            "import_statement" => import_statement(cx, node),
            "import_from_statement" => import_from(cx, node),
            "if_statement"
            | "try_statement"
            | "with_statement"
            | "elif_clause"
            | "else_clause"
            | "except_clause"
            | "except_group_clause"
            | "finally_clause"
            | "block" => statements(cx, node, scope),
            _ => {}
        }
    }
}

/// The definition inside an optional `decorated_definition`, with its
/// decorators.
fn unwrap_decorated<'t>(node: Node<'t>) -> (Node<'t>, Vec<Node<'t>>) {
    if node.kind() == "decorated_definition" {
        let decorators = named_children(node)
            .into_iter()
            .filter(|child| child.kind() == "decorator")
            .collect();
        match node.child_by_field_name("definition") {
            Some(definition) => (definition, decorators),
            None => (node, decorators),
        }
    } else {
        (node, Vec::new())
    }
}

fn definition(cx: &mut Context<'_>, node: Node<'_>, scope: &Scope) {
    let (inner, decorators) = unwrap_decorated(node);
    match inner.kind() {
        "class_definition" => class(cx, node, inner, &decorators, scope),
        "function_definition" => function(cx, node, inner, &decorators, scope),
        _ => {}
    }
}

// --- Classes ---------------------------------------------------------------

fn class(
    cx: &mut Context<'_>,
    outer: Node<'_>,
    node: Node<'_>,
    decorators: &[Node<'_>],
    scope: &Scope,
) {
    let Some(name) = name_of(cx, node) else {
        return;
    };
    let body = node.child_by_field_name("body");
    let id = cx.symbol_id(scope.id.as_deref(), SymbolKind::Class.tag(), &name);
    let (visibility, visibility_modifier) = convention(&name);
    let mut type_parameters = type_parameter_names(cx, node);
    let mut generics = scope.generics.clone();
    generics.extend(type_parameters.iter().cloned());

    // Bases: generic parameters declared through `Generic[T]` or
    // `Protocol[T]` are not references.
    let mut stereotypes = Vec::new();
    let mut is_abstract = false;
    let mut bases: Bases<'_> = Vec::new();
    if let Some(arguments) = node.child_by_field_name("superclasses") {
        for argument in named_children(arguments) {
            match argument.kind() {
                "keyword_argument" => {
                    let keyword = argument.child_by_field_name("name").map(|n| cx.src.text(n));
                    if let (Some("metaclass"), Some(value)) =
                        (keyword, argument.child_by_field_name("value"))
                    {
                        if let Some(path) = dotted(cx, value) {
                            if path
                                .last()
                                .is_some_and(|l| ABSTRACT_METACLASSES.contains(&l.as_str()))
                            {
                                is_abstract = true;
                            }
                            bases.push((ReferenceKind::Use, path, value));
                        }
                    }
                }
                "subscript" => {
                    let Some(value) = argument.child_by_field_name("value") else {
                        continue;
                    };
                    let Some(path) = dotted(cx, value) else {
                        continue;
                    };
                    let last = path.last().map(String::as_str).unwrap_or("");
                    if matches!(last, "Generic" | "Protocol") {
                        for parameter in subscript_names(cx, argument) {
                            if !type_parameters.contains(&parameter) {
                                type_parameters.push(parameter.clone());
                                generics.push(parameter);
                            }
                        }
                    }
                    if last == "Protocol" {
                        stereotypes.push("protocol".to_owned());
                    }
                    if last != "Generic" {
                        bases.push((ReferenceKind::Extends, path, value));
                    }
                    for index in named_children(argument).into_iter().skip(1) {
                        push_type_refs(&mut bases, cx, index, &generics);
                    }
                }
                _ => {
                    if let Some(path) = dotted(cx, argument) {
                        let last = path.last().map(String::as_str).unwrap_or("");
                        if last == "Protocol" {
                            stereotypes.push("protocol".to_owned());
                        } else if ENUM_BASES.contains(&last) {
                            stereotypes.push("enum".to_owned());
                        } else if ABSTRACT_BASES.contains(&last) {
                            is_abstract = true;
                        } else if last == "TypedDict" {
                            stereotypes.push("typeddict".to_owned());
                        } else if last == "NamedTuple" {
                            stereotypes.push("namedtuple".to_owned());
                        }
                        bases.push((ReferenceKind::Extends, path, argument));
                    }
                }
            }
        }
    }
    for decorator in decorators {
        let path = decorator_path(cx, *decorator);
        if path.last().is_some_and(|last| last == "dataclass") {
            stereotypes.push("dataclass".to_owned());
        }
    }
    for (kind, path, site) in bases {
        if !is_generic(&path, &generics) {
            cx.reference(&id, None, kind, path, site);
        }
    }
    decorator_refs(cx, decorators, &id, None);

    let inner = Scope {
        id: Some(id.clone()),
        names: {
            let mut names = scope.names.clone();
            names.push(name.clone());
            names
        },
        generics: generics.clone(),
    };
    let index = cx.model.symbols.len();
    cx.model.symbols.push(Symbol {
        id: id.clone(),
        language: SourceLanguage::Python,
        kind: SymbolKind::Class,
        name,
        scope: scope.names.clone(),
        parent: scope.id.clone(),
        signature: header(cx, node, body),
        visibility,
        visibility_modifier,
        modifiers: Vec::new(),
        stereotypes: Vec::new(),
        is_abstract: false,
        type_parameters,
        attributes: decorators.iter().map(|d| cx.src.collapsed(*d)).collect(),
        spans: vec![cx.src.node_span(outer)],
        documentation: body.and_then(|b| docstring(cx, b)),
        members: Vec::new(),
        completeness: syntax::completeness(outer),
    });

    let is_enum = stereotypes.iter().any(|s| s == "enum");
    let mut members = Members::default();
    let mut declared: HashSet<String> = HashSet::new();
    let mut methods = Vec::new();
    for statement in body.map(named_children).unwrap_or_default() {
        match statement.kind() {
            "expression_statement" => {
                class_attribute(
                    cx,
                    statement,
                    &id,
                    &inner,
                    is_enum,
                    &mut members,
                    &mut declared,
                );
            }
            "function_definition" | "decorated_definition" | "class_definition" => {
                let (definition, decorators) = unwrap_decorated(statement);
                match definition.kind() {
                    "function_definition" => {
                        if let Some(method) = method(
                            cx,
                            statement,
                            definition,
                            &decorators,
                            &id,
                            &inner,
                            &mut members,
                        ) {
                            if method.is_abstract {
                                is_abstract = true;
                            }
                            methods.push((definition, method.is_static));
                        }
                    }
                    "class_definition" => class(cx, statement, definition, &decorators, &inner),
                    _ => {}
                }
            }
            _ => {}
        }
    }
    // Instance attributes assigned through the receiver in any method.
    for (method, is_static) in methods {
        if !is_static {
            instance_attributes(cx, method, &id, &inner, &mut members, &mut declared);
        }
    }
    if is_abstract && !stereotypes.iter().any(|s| s == "protocol") {
        stereotypes.push("abstract".to_owned());
    }
    stereotypes.dedup();
    let symbol = &mut cx.model.symbols[index];
    symbol.members = members.list;
    symbol.stereotypes = stereotypes;
    symbol.is_abstract = is_abstract;
}

/// Base-list entries: reference kind, path and evidence node.
type Bases<'t> = Vec<(ReferenceKind, Vec<String>, Node<'t>)>;

/// Type arguments of a base (`Base[Model]`) are dependencies.
fn push_type_refs<'t>(
    bases: &mut Bases<'t>,
    cx: &Context<'_>,
    node: Node<'t>,
    generics: &[String],
) {
    for (path, site) in type_paths(cx, node) {
        if !is_generic(&path, generics) {
            bases.push((ReferenceKind::Use, path, site));
        }
    }
}

/// A class-level assignment or annotation: a field, a class attribute or, in
/// an enum, a variant.
fn class_attribute(
    cx: &mut Context<'_>,
    statement: Node<'_>,
    owner: &str,
    scope: &Scope,
    is_enum: bool,
    members: &mut Members,
    declared: &mut HashSet<String>,
) {
    let Some(assignment) = named_children(statement).into_iter().next() else {
        return;
    };
    if assignment.kind() != "assignment" {
        return;
    }
    let Some(left) = assignment.child_by_field_name("left") else {
        return;
    };
    if left.kind() != "identifier" {
        return;
    }
    let name = cx.src.text(left).to_owned();
    let annotation = assignment.child_by_field_name("type");
    let is_sunder = name.starts_with('_') && name.ends_with('_');
    let (kind, is_static, signature) = if is_enum && annotation.is_none() && !is_sunder {
        (MemberKind::Variant, false, cx.src.collapsed(assignment))
    } else {
        let class_var = annotation.is_some_and(|a| {
            let text = cx.src.text(a);
            text.starts_with("ClassVar") || text.contains(".ClassVar")
        });
        (
            MemberKind::Field,
            annotation.is_none() || class_var,
            field_signature(cx, &name, annotation),
        )
    };
    let id = members.next_id(kind.tag(), &name);
    if let Some(annotation) = annotation {
        annotation_refs(
            cx,
            annotation,
            owner,
            Some(&id),
            ReferenceKind::Field,
            &scope.generics,
        );
    }
    declared.insert(name.clone());
    let (visibility, visibility_modifier) = convention(&name);
    members.list.push(Member {
        id,
        kind,
        name,
        signature,
        visibility,
        visibility_modifier,
        modifiers: Vec::new(),
        is_static,
        is_abstract: false,
        attributes: Vec::new(),
        spans: vec![cx.src.node_span(statement)],
        documentation: None,
        completeness: syntax::completeness(statement),
    });
}

fn field_signature(cx: &Context<'_>, name: &str, annotation: Option<Node<'_>>) -> String {
    match annotation {
        Some(annotation) => format!("{name}: {}", cx.src.collapsed(annotation)),
        None => name.to_owned(),
    }
}

struct MethodFacts {
    is_static: bool,
    is_abstract: bool,
}

fn method(
    cx: &mut Context<'_>,
    outer: Node<'_>,
    node: Node<'_>,
    decorators: &[Node<'_>],
    owner: &str,
    scope: &Scope,
    members: &mut Members,
) -> Option<MethodFacts> {
    let name = name_of(cx, node)?;
    let decorator_names: Vec<Vec<String>> =
        decorators.iter().map(|d| decorator_path(cx, *d)).collect();
    let has = |wanted: &str| {
        decorator_names
            .iter()
            .any(|path| path.last().is_some_and(|last| last == wanted))
    };
    let setter = decorator_names
        .iter()
        .any(|path| path.len() == 2 && path[1] == "setter");
    let kind = if name == "__init__" {
        MemberKind::Constructor
    } else if setter {
        MemberKind::Setter
    } else if has("property") || has("cached_property") {
        MemberKind::Property
    } else {
        MemberKind::Method
    };
    let is_static = has("staticmethod") || has("classmethod");
    let is_abstract = has("abstractmethod");
    let mut modifiers = Vec::new();
    if is_async(node) {
        modifiers.push("async".to_owned());
    }
    for wanted in ["classmethod", "staticmethod", "overload"] {
        if has(wanted) {
            modifiers.push(wanted.to_owned());
        }
    }
    let id = members.next_id(kind.tag(), &name);
    let generics = with_own_generics(cx, node, &scope.generics);
    signature_refs(cx, node, owner, Some(&id), &generics);
    decorator_refs(cx, decorators, owner, Some(&id));
    if let Some(body) = node.child_by_field_name("body") {
        body_refs(cx, node, body, owner, Some(&id), &generics);
    }
    let (visibility, visibility_modifier) = convention(&name);
    members.list.push(Member {
        id,
        kind,
        name,
        signature: header(cx, node, node.child_by_field_name("body")),
        visibility,
        visibility_modifier,
        modifiers,
        is_static,
        is_abstract,
        attributes: decorators.iter().map(|d| cx.src.collapsed(*d)).collect(),
        spans: vec![cx.src.node_span(outer)],
        documentation: node
            .child_by_field_name("body")
            .and_then(|b| docstring(cx, b)),
        completeness: syntax::completeness(outer),
    });
    Some(MethodFacts {
        is_static,
        is_abstract,
    })
}

/// `self.name = …` (or `self.name: T = …`) in a method body, where `self` is
/// the method's first parameter. The first assignment of each name is kept;
/// nested functions and classes are not searched.
fn instance_attributes(
    cx: &mut Context<'_>,
    method: Node<'_>,
    owner: &str,
    scope: &Scope,
    members: &mut Members,
    declared: &mut HashSet<String>,
) {
    let Some(receiver) = first_parameter(cx, method) else {
        return;
    };
    let Some(body) = method.child_by_field_name("body") else {
        return;
    };
    let mut stack = vec![body];
    while let Some(node) = stack.pop() {
        match node.kind() {
            "function_definition" | "class_definition" | "lambda" | "decorated_definition" => {}
            "assignment" => {
                let left = node.child_by_field_name("left");
                if let Some(left) = left.filter(|l| l.kind() == "attribute") {
                    let object = left.child_by_field_name("object");
                    let attribute = left.child_by_field_name("attribute");
                    if let (Some(object), Some(attribute)) = (object, attribute) {
                        let name = cx.src.text(attribute).to_owned();
                        if object.kind() == "identifier"
                            && cx.src.text(object) == receiver
                            && declared.insert(name.clone())
                        {
                            let annotation = node.child_by_field_name("type");
                            let id = members.next_id(MemberKind::Field.tag(), &name);
                            if let Some(annotation) = annotation {
                                annotation_refs(
                                    cx,
                                    annotation,
                                    owner,
                                    Some(&id),
                                    ReferenceKind::Field,
                                    &scope.generics,
                                );
                            }
                            let (visibility, visibility_modifier) = convention(&name);
                            let statement = node.parent().unwrap_or(node);
                            members.list.push(Member {
                                id,
                                kind: MemberKind::Field,
                                signature: field_signature(cx, &name, annotation),
                                name,
                                visibility,
                                visibility_modifier,
                                modifiers: Vec::new(),
                                is_static: false,
                                is_abstract: false,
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

// --- Functions and module values ------------------------------------------

fn function(
    cx: &mut Context<'_>,
    outer: Node<'_>,
    node: Node<'_>,
    decorators: &[Node<'_>],
    scope: &Scope,
) {
    let Some(name) = name_of(cx, node) else {
        return;
    };
    let id = cx.symbol_id(scope.id.as_deref(), SymbolKind::Function.tag(), &name);
    let generics = with_own_generics(cx, node, &scope.generics);
    signature_refs(cx, node, &id, None, &generics);
    decorator_refs(cx, decorators, &id, None);
    let body = node.child_by_field_name("body");
    if let Some(body) = body {
        body_refs(cx, node, body, &id, None, &generics);
    }
    let (visibility, visibility_modifier) = convention(&name);
    let mut modifiers = Vec::new();
    if is_async(node) {
        modifiers.push("async".to_owned());
    }
    if decorators.iter().any(|d| {
        decorator_path(cx, *d)
            .last()
            .is_some_and(|l| l == "overload")
    }) {
        modifiers.push("overload".to_owned());
    }
    let symbol = Symbol {
        id,
        language: SourceLanguage::Python,
        kind: SymbolKind::Function,
        name,
        scope: scope.names.clone(),
        parent: scope.id.clone(),
        signature: header(cx, node, body),
        visibility,
        visibility_modifier,
        modifiers,
        stereotypes: Vec::new(),
        is_abstract: false,
        type_parameters: type_parameter_names(cx, node),
        attributes: decorators.iter().map(|d| cx.src.collapsed(*d)).collect(),
        spans: vec![cx.src.node_span(outer)],
        documentation: body.and_then(|b| docstring(cx, b)),
        members: Vec::new(),
        completeness: syntax::completeness(outer),
    };
    cx.model.symbols.push(symbol);
}

/// A module-level `NAME = …` or `NAME: T = …`. `__all__` lists exports;
/// type variables are generic parameters, not values.
fn module_assignment(cx: &mut Context<'_>, statement: Node<'_>, scope: &Scope) {
    let Some(assignment) = named_children(statement).into_iter().next() else {
        return;
    };
    if assignment.kind() != "assignment" {
        return;
    }
    let Some(left) = assignment.child_by_field_name("left") else {
        return;
    };
    if left.kind() != "identifier" {
        return;
    }
    let name = cx.src.text(left).to_owned();
    let annotation = assignment.child_by_field_name("type");
    let right = assignment.child_by_field_name("right");
    if name == "__all__" {
        if let Some(list) = right {
            for item in named_children(list) {
                if let Some(text) = plain_string(cx, item) {
                    let span = cx.src.exact_span(item);
                    cx.model.exports.push(Export {
                        scope: None,
                        name: text.clone(),
                        local: Some(text),
                        span,
                    });
                }
            }
        }
        return;
    }
    let factory = right
        .filter(|r| r.kind() == "call")
        .and_then(|call| call.child_by_field_name("function"))
        .and_then(|function| dotted(cx, function))
        .and_then(|path| path.last().cloned());
    if factory
        .as_deref()
        .is_some_and(|f| TYPE_VARIABLE_FACTORIES.contains(&f))
    {
        return;
    }
    let annotated_alias = annotation.is_some_and(|a| {
        let text = cx.src.text(a);
        text == "TypeAlias" || text.ends_with(".TypeAlias")
    });
    let (kind, stereotype) = if annotated_alias {
        (SymbolKind::TypeAlias, None)
    } else if factory.as_deref() == Some("NewType") {
        (SymbolKind::TypeAlias, Some("newtype"))
    } else if is_constant_name(&name) {
        (SymbolKind::Constant, None)
    } else {
        (SymbolKind::Variable, None)
    };
    let id = cx.symbol_id(scope.id.as_deref(), kind.tag(), &name);
    if let Some(annotation) = annotation.filter(|_| !annotated_alias) {
        annotation_refs(
            cx,
            annotation,
            &id,
            None,
            ReferenceKind::Signature,
            &scope.generics,
        );
    }
    if let Some(right) = right {
        if stereotype == Some("newtype") {
            let base = right
                .child_by_field_name("arguments")
                .and_then(|arguments| named_children(arguments).into_iter().nth(1));
            if let Some(base) = base {
                annotation_refs(cx, base, &id, None, ReferenceKind::Alias, &scope.generics);
            }
        } else if kind == SymbolKind::TypeAlias {
            annotation_refs(cx, right, &id, None, ReferenceKind::Alias, &scope.generics);
        } else {
            value_refs(cx, right, &id, None, &HashSet::new(), &scope.generics);
        }
    }
    let (visibility, visibility_modifier) = convention(&name);
    let signature = match (kind, right) {
        (SymbolKind::TypeAlias, Some(right)) => {
            format!(
                "{} = {}",
                field_signature(cx, &name, annotation),
                cx.src.collapsed(right)
            )
        }
        _ => field_signature(cx, &name, annotation),
    };
    cx.model.symbols.push(Symbol {
        id,
        language: SourceLanguage::Python,
        kind,
        name,
        scope: scope.names.clone(),
        parent: scope.id.clone(),
        signature,
        visibility,
        visibility_modifier,
        modifiers: Vec::new(),
        stereotypes: stereotype.map(str::to_owned).into_iter().collect(),
        is_abstract: false,
        type_parameters: Vec::new(),
        attributes: Vec::new(),
        spans: vec![cx.src.node_span(statement)],
        documentation: None,
        members: Vec::new(),
        completeness: syntax::completeness(statement),
    });
}

/// `type Name[T] = …` (Python 3.12).
fn type_alias_statement(cx: &mut Context<'_>, node: Node<'_>, scope: &Scope) {
    let Some(left) = node.child_by_field_name("left") else {
        return;
    };
    let mut identifiers = Vec::new();
    collect_identifiers(left, &mut identifiers);
    let Some((name_node, parameters)) = identifiers.split_first() else {
        return;
    };
    let name = cx.src.text(*name_node).to_owned();
    let type_parameters: Vec<String> = parameters
        .iter()
        .map(|p| cx.src.text(*p).to_owned())
        .collect();
    let id = cx.symbol_id(scope.id.as_deref(), SymbolKind::TypeAlias.tag(), &name);
    let mut generics = scope.generics.clone();
    generics.extend(type_parameters.iter().cloned());
    if let Some(right) = node.child_by_field_name("right") {
        annotation_refs(cx, right, &id, None, ReferenceKind::Alias, &generics);
    }
    let (visibility, visibility_modifier) = convention(&name);
    cx.model.symbols.push(Symbol {
        id,
        language: SourceLanguage::Python,
        kind: SymbolKind::TypeAlias,
        name,
        scope: scope.names.clone(),
        parent: scope.id.clone(),
        signature: cx.src.collapsed(node),
        visibility,
        visibility_modifier,
        modifiers: Vec::new(),
        stereotypes: Vec::new(),
        is_abstract: false,
        type_parameters,
        attributes: Vec::new(),
        spans: vec![cx.src.node_span(node)],
        documentation: None,
        members: Vec::new(),
        completeness: syntax::completeness(node),
    });
}

fn collect_identifiers<'t>(node: Node<'t>, out: &mut Vec<Node<'t>>) {
    let mut stack = vec![node];
    while let Some(node) = stack.pop() {
        if node.kind() == "identifier" {
            out.push(node);
        } else {
            push_children(&mut stack, node);
        }
    }
}

// --- Imports ---------------------------------------------------------------

fn import_statement(cx: &mut Context<'_>, node: Node<'_>) {
    let span = cx.src.node_span(node);
    for name in named_children(node) {
        let (module, alias) = match name.kind() {
            "dotted_name" => (dotted_name(cx, name), None),
            "aliased_import" => (
                name.child_by_field_name("name")
                    .map(|n| dotted_name(cx, n))
                    .unwrap_or_default(),
                name.child_by_field_name("alias")
                    .map(|a| cx.src.text(a).to_owned()),
            ),
            _ => continue,
        };
        if module.is_empty() {
            continue;
        }
        cx.model.imports.push(Import {
            scope: None,
            source: ImportSource::Python { level: 0, module },
            name: ImportName::Module,
            alias,
            reexport: false,
            span,
        });
    }
}

fn import_from(cx: &mut Context<'_>, node: Node<'_>) {
    let Some(module_name) = node.child_by_field_name("module_name") else {
        return;
    };
    let (level, module) = match module_name.kind() {
        "relative_import" => {
            let mut level = 0;
            let mut module = Vec::new();
            for part in named_children(module_name) {
                match part.kind() {
                    "import_prefix" => {
                        level = u32::try_from(cx.src.text(part).matches('.').count()).unwrap_or(0);
                    }
                    "dotted_name" => module = dotted_name(cx, part),
                    _ => {}
                }
            }
            (level, module)
        }
        _ => (0, dotted_name(cx, module_name)),
    };
    let span = cx.src.node_span(node);
    let source = ImportSource::Python { level, module };
    let mut cursor = node.walk();
    for (index, child) in node.children(&mut cursor).enumerate() {
        let is_name = node.field_name_for_child(index as u32) == Some("name");
        let (name, alias) = match child.kind() {
            "wildcard_import" => (ImportName::Glob, None),
            "dotted_name" if is_name => (
                ImportName::Item {
                    name: dotted_name(cx, child).join("."),
                },
                None,
            ),
            "aliased_import" if is_name => (
                ImportName::Item {
                    name: child
                        .child_by_field_name("name")
                        .map(|n| dotted_name(cx, n).join("."))
                        .unwrap_or_default(),
                },
                child
                    .child_by_field_name("alias")
                    .map(|a| cx.src.text(a).to_owned()),
            ),
            _ => continue,
        };
        cx.model.imports.push(Import {
            scope: None,
            source: source.clone(),
            name,
            alias,
            reexport: false,
            span,
        });
    }
}

// --- References ------------------------------------------------------------

/// Parameter annotations and the return annotation.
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
                annotation_refs(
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
        annotation_refs(
            cx,
            annotation,
            from,
            member,
            ReferenceKind::Signature,
            generics,
        );
    }
}

fn decorator_refs(cx: &mut Context<'_>, decorators: &[Node<'_>], from: &str, member: Option<&str>) {
    for decorator in decorators {
        let path = decorator_path(cx, *decorator);
        // `@name.setter` refers to the property being defined.
        let is_accessor =
            path.len() == 2 && matches!(path[1].as_str(), "setter" | "getter" | "deleter");
        if !path.is_empty() && !is_accessor {
            cx.reference(from, member, ReferenceKind::Decorator, path, *decorator);
        }
    }
}

/// Every name in a type annotation, including names inside string
/// (forward-reference) annotations.
fn annotation_refs(
    cx: &mut Context<'_>,
    node: Node<'_>,
    from: &str,
    member: Option<&str>,
    kind: ReferenceKind,
    generics: &[String],
) {
    for (path, site) in type_paths(cx, node) {
        if !is_generic(&path, generics) {
            cx.reference(from, member, kind, path, site);
        }
    }
}

/// Dotted names in a type expression, outermost first.
fn type_paths<'t>(cx: &Context<'_>, node: Node<'t>) -> Vec<(Vec<String>, Node<'t>)> {
    let mut out = Vec::new();
    let mut stack = vec![node];
    while let Some(node) = stack.pop() {
        match node.kind() {
            "identifier" | "attribute" => match dotted(cx, node) {
                Some(path) => out.push((path, node)),
                None => push_children(&mut stack, node),
            },
            "string" => {
                for path in string_annotation_paths(&string_text(cx, node)) {
                    out.push((path, node));
                }
            }
            "keyword_argument" => {
                if let Some(value) = node.child_by_field_name("value") {
                    stack.push(value);
                }
            }
            "none" | "true" | "false" | "integer" | "float" | "comment" | "ellipsis" => {}
            _ => push_children(&mut stack, node),
        }
    }
    out
}

/// Dotted identifiers inside a string annotation such as `"list[Model]"`.
fn string_annotation_paths(text: &str) -> Vec<Vec<String>> {
    let mut paths = Vec::new();
    let mut current = String::new();
    let flush = |current: &mut String, paths: &mut Vec<Vec<String>>| {
        if !current.is_empty() {
            let segments: Vec<String> = current.split('.').map(str::to_owned).collect();
            if segments.iter().all(|s| is_identifier(s)) {
                paths.push(segments);
            }
            current.clear();
        }
    };
    for ch in text.chars() {
        if ch.is_alphanumeric() || ch == '_' || ch == '.' {
            current.push(ch);
        } else {
            flush(&mut current, &mut paths);
        }
    }
    flush(&mut current, &mut paths);
    paths
}

fn is_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    chars
        .next()
        .is_some_and(|first| first.is_alphabetic() || first == '_')
        && chars.all(|c| c.is_alphanumeric() || c == '_')
}

/// Calls through module-level names and annotated locals in a function body.
/// Names bound locally (parameters, assignments) are not references, and
/// calls through the receiver (`self.f()`) need types to resolve.
fn body_refs(
    cx: &mut Context<'_>,
    function: Node<'_>,
    body: Node<'_>,
    from: &str,
    member: Option<&str>,
    generics: &[String],
) {
    let locals = local_names(cx, function, body);
    value_refs(cx, body, from, member, &locals, generics);
    // Local annotations (`x: Model = …`) are dependencies; annotated
    // attributes (`self.x: Model = …`) are fields, recorded separately.
    let mut stack = vec![body];
    while let Some(node) = stack.pop() {
        let local = node
            .child_by_field_name("left")
            .is_some_and(|left| left.kind() == "identifier");
        if node.kind() == "assignment" && local {
            if let Some(annotation) = node.child_by_field_name("type") {
                annotation_refs(cx, annotation, from, member, ReferenceKind::Use, generics);
            }
        }
        if !matches!(node.kind(), "function_definition" | "class_definition") {
            push_children(&mut stack, node);
        }
    }
}

/// Calls inside an expression or body, as `Call` references.
fn value_refs(
    cx: &mut Context<'_>,
    node: Node<'_>,
    from: &str,
    member: Option<&str>,
    locals: &HashSet<String>,
    generics: &[String],
) {
    let mut stack = vec![node];
    while let Some(node) = stack.pop() {
        if node.kind() == "call" {
            if let Some(function) = node.child_by_field_name("function") {
                match dotted(cx, function) {
                    Some(path) => {
                        let first = path.first().map(String::as_str).unwrap_or("");
                        if !locals.contains(first) && !is_generic(&path, generics) {
                            cx.reference(from, member, ReferenceKind::Call, path, function);
                        }
                    }
                    None => stack.push(function),
                }
            }
            if let Some(arguments) = node.child_by_field_name("arguments") {
                stack.push(arguments);
            }
            continue;
        }
        if node.kind() != "comment" {
            push_children(&mut stack, node);
        }
    }
}

/// Names bound inside a function: parameters and assignment, loop, `with`,
/// `except` and import targets.
fn local_names(cx: &Context<'_>, function: Node<'_>, body: Node<'_>) -> HashSet<String> {
    let mut names = HashSet::new();
    if let Some(parameters) = function.child_by_field_name("parameters") {
        let mut identifiers = Vec::new();
        collect_identifiers(parameters, &mut identifiers);
        names.extend(identifiers.iter().map(|n| cx.src.text(*n).to_owned()));
    }
    let mut stack = vec![body];
    while let Some(node) = stack.pop() {
        let target = match node.kind() {
            "assignment" | "augmented_assignment" => node.child_by_field_name("left"),
            "for_statement" | "for_in_clause" => node.child_by_field_name("left"),
            "named_expression" => node.child_by_field_name("name"),
            "as_pattern" => node.child_by_field_name("alias"),
            "aliased_import" => node.child_by_field_name("alias"),
            "function_definition" | "class_definition" => node.child_by_field_name("name"),
            _ => None,
        };
        if let Some(target) = target {
            if matches!(
                target.kind(),
                "identifier"
                    | "pattern_list"
                    | "tuple_pattern"
                    | "list_pattern"
                    | "as_pattern_target"
            ) {
                let mut identifiers = Vec::new();
                collect_identifiers(target, &mut identifiers);
                names.extend(identifiers.iter().map(|n| cx.src.text(*n).to_owned()));
            }
        }
        if node.kind() == "import_statement" || node.kind() == "import_from_statement" {
            for child in named_children(node) {
                if child.kind() == "dotted_name" {
                    if let Some(first) = named_children(child).first() {
                        names.insert(cx.src.text(*first).to_owned());
                    }
                }
            }
        }
        if !matches!(node.kind(), "function_definition" | "class_definition") || node == body {
            push_children(&mut stack, node);
        }
    }
    names
}

// --- Shared pieces ---------------------------------------------------------

fn name_of(cx: &Context<'_>, node: Node<'_>) -> Option<String> {
    let name = node.child_by_field_name("name")?;
    let text = cx.src.text(name);
    (!name.is_missing() && !text.is_empty()).then(|| text.to_owned())
}

/// Visibility by naming convention: `_x` and `__x` are conventionally
/// private; dunder names are public.
fn convention(name: &str) -> (Visibility, Option<String>) {
    if name.starts_with("__") && name.ends_with("__") && name.len() > 4 {
        (Visibility::Public, None)
    } else if name.starts_with("__") {
        (Visibility::Conventional, Some("__".to_owned()))
    } else if name.starts_with('_') {
        (Visibility::Conventional, Some("_".to_owned()))
    } else {
        (Visibility::Public, None)
    }
}

fn is_constant_name(name: &str) -> bool {
    let trimmed = name.trim_start_matches('_');
    !trimmed.is_empty()
        && trimmed.chars().any(char::is_alphabetic)
        && trimmed
            .chars()
            .all(|c| c.is_uppercase() || c.is_ascii_digit() || c == '_')
}

fn is_async(node: Node<'_>) -> bool {
    syntax::children(node).iter().any(|c| c.kind() == "async")
}

/// `a.b.c` as segments, if the expression is only identifiers and attribute
/// access.
fn dotted(cx: &Context<'_>, node: Node<'_>) -> Option<Vec<String>> {
    match node.kind() {
        "identifier" => Some(vec![cx.src.text(node).to_owned()]),
        "attribute" => {
            let mut path = dotted(cx, node.child_by_field_name("object")?)?;
            path.push(
                cx.src
                    .text(node.child_by_field_name("attribute")?)
                    .to_owned(),
            );
            Some(path)
        }
        _ => None,
    }
}

fn dotted_name(cx: &Context<'_>, node: Node<'_>) -> Vec<String> {
    named_children(node)
        .into_iter()
        .filter(|n| n.kind() == "identifier")
        .map(|n| cx.src.text(n).to_owned())
        .collect()
}

/// The decorated name: `@a.b` and `@a.b(…)` are both `["a", "b"]`.
fn decorator_path(cx: &Context<'_>, decorator: Node<'_>) -> Vec<String> {
    let Some(expression) = named_children(decorator).into_iter().next() else {
        return Vec::new();
    };
    let target = if expression.kind() == "call" {
        expression.child_by_field_name("function")
    } else {
        Some(expression)
    };
    target.and_then(|t| dotted(cx, t)).unwrap_or_default()
}

fn first_parameter(cx: &Context<'_>, function: Node<'_>) -> Option<String> {
    let parameters = function.child_by_field_name("parameters")?;
    let first = named_children(parameters).into_iter().next()?;
    let name = match first.kind() {
        "identifier" => first,
        "typed_parameter" => named_children(first)
            .into_iter()
            .find(|n| n.kind() == "identifier")?,
        "default_parameter" | "typed_default_parameter" => first.child_by_field_name("name")?,
        _ => return None,
    };
    Some(cx.src.text(name).to_owned())
}

/// Names declared in a PEP 695 parameter list (`class A[T]`, `def f[T]`).
fn type_parameter_names(cx: &Context<'_>, node: Node<'_>) -> Vec<String> {
    let Some(parameters) = node.child_by_field_name("type_parameters") else {
        return Vec::new();
    };
    named_children(parameters)
        .into_iter()
        .filter_map(|parameter| {
            let mut identifiers = Vec::new();
            collect_identifiers(parameter, &mut identifiers);
            identifiers.first().map(|n| cx.src.text(*n).to_owned())
        })
        .collect()
}

fn with_own_generics(cx: &Context<'_>, node: Node<'_>, generics: &[String]) -> Vec<String> {
    let mut all = generics.to_vec();
    all.extend(type_parameter_names(cx, node));
    all
}

/// Identifiers used as subscripts (`Generic[T, U]` gives `T`, `U`).
fn subscript_names(cx: &Context<'_>, subscript: Node<'_>) -> Vec<String> {
    named_children(subscript)
        .into_iter()
        .skip(1)
        .filter(|n| n.kind() == "identifier")
        .map(|n| cx.src.text(n).to_owned())
        .collect()
}

/// Module-level `T = TypeVar("T")` names.
fn module_type_variables(cx: &Context<'_>, root: Node<'_>) -> Vec<String> {
    let mut names = Vec::new();
    for statement in named_children(root) {
        if statement.kind() != "expression_statement" {
            continue;
        }
        let Some(assignment) = named_children(statement).into_iter().next() else {
            continue;
        };
        let left = assignment.child_by_field_name("left");
        let factory = assignment
            .child_by_field_name("right")
            .filter(|r| r.kind() == "call")
            .and_then(|call| call.child_by_field_name("function"))
            .and_then(|function| dotted(cx, function));
        if let (Some(left), Some(factory)) = (left, factory) {
            if left.kind() == "identifier"
                && factory
                    .last()
                    .is_some_and(|f| TYPE_VARIABLE_FACTORIES.contains(&f.as_str()))
            {
                names.push(cx.src.text(left).to_owned());
            }
        }
    }
    names
}

fn is_generic(path: &[String], generics: &[String]) -> bool {
    match path {
        [] => true,
        [single] => generics.contains(single),
        _ => false,
    }
}

/// The header of a `def` or `class`, without the trailing colon.
fn header(cx: &Context<'_>, node: Node<'_>, body: Option<Node<'_>>) -> String {
    let end = body.map_or(node.end_byte(), |b| b.start_byte());
    let text = cx.src.text.get(node.start_byte()..end).unwrap_or("");
    collapse(text.trim_end().trim_end_matches(':'))
}

/// The content of a plain string literal (no f-strings or byte strings).
fn plain_string(cx: &Context<'_>, node: Node<'_>) -> Option<String> {
    if node.kind() != "string" {
        return None;
    }
    let start = named_children(node)
        .into_iter()
        .find(|n| n.kind() == "string_start")?;
    let prefix = cx.src.text(start).trim_end_matches(['"', '\'']);
    if prefix.contains(['f', 'F', 'b', 'B', 't', 'T']) {
        return None;
    }
    if named_children(node)
        .iter()
        .any(|n| n.kind() == "interpolation")
    {
        return None;
    }
    Some(string_text(cx, node))
}

fn string_text(cx: &Context<'_>, node: Node<'_>) -> String {
    named_children(node)
        .into_iter()
        .filter(|n| matches!(n.kind(), "string_content" | "escape_sequence"))
        .map(|n| cx.src.text(n))
        .collect()
}

/// The docstring of a module, class or function body, cleaned like
/// `inspect.cleandoc`.
fn docstring(cx: &Context<'_>, body: Node<'_>) -> Option<String> {
    let first = named_children(body)
        .into_iter()
        .find(|n| n.kind() != "comment")?;
    if first.kind() != "expression_statement" {
        return None;
    }
    let children = named_children(first);
    let [string] = children.as_slice() else {
        return None;
    };
    let doc = cleandoc(&plain_string(cx, *string)?);
    (!doc.is_empty()).then_some(doc)
}

/// `inspect.cleandoc`: the first line is stripped, the common indentation of
/// the others is removed, and blank lines at both ends are dropped.
fn cleandoc(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let indent = lines
        .iter()
        .skip(1)
        .filter(|line| !line.trim().is_empty())
        .map(|line| line.len() - line.trim_start().len())
        .min()
        .unwrap_or(0);
    let mut cleaned: Vec<&str> = Vec::with_capacity(lines.len());
    for (index, line) in lines.iter().enumerate() {
        cleaned.push(if index == 0 {
            line.trim()
        } else if line.len() >= indent {
            line[indent..].trim_end()
        } else {
            line.trim()
        });
    }
    while cleaned.first().is_some_and(|line| line.is_empty()) {
        cleaned.remove(0);
    }
    while cleaned.last().is_some_and(|line| line.is_empty()) {
        cleaned.pop();
    }
    cleaned.join("\n")
}
