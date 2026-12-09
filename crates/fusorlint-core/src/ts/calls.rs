//! Rules about calls: `ts/unlisted-action`, `ts/unlisted-method`,
//! `ts/override`.
//!
//! Each rule needs the import signal of the file and a call of the right
//! shape. The receiver of a call is then one of three kinds, decided in one
//! place ([`Names::kind_of`]): a library client (the file shows it was built
//! or typed by viem, ethers, Hardhat or wagmi), something else (the file
//! shows it is not), or unknown.

use super::signal::{is_relative, library_of, slot, strip, Library};
use super::signing::is_node_signing_method;
use super::{literal_text, sole_property, Neighbour, Origin, RuleCx, Scope, SERVED_METHODS};
use crate::data::{facts, EthersCall, ViemAction};
use crate::{Finding, Severity};
use oxc_ast::ast::{
    Argument, AssignmentExpression, AssignmentOperator, AssignmentTarget, BindingIdentifier,
    BindingPattern, CallExpression, Class, Declaration, Expression, FormalParameter,
    ImportDeclaration, ImportDeclarationSpecifier, MethodDefinition, ObjectProperty,
    ObjectPropertyKind, Program, PropertyDefinition, PropertyKey, TSImportEqualsDeclaration,
    TSInterfaceDeclaration, TSMethodSignature, TSModuleReference, TSPropertySignature, TSSignature,
    TSType, TSTypeAliasDeclaration, TSTypeAnnotation, TSTypeName, TSTypeQueryExprName,
    VariableDeclarator,
};
use oxc_ast_visit::{walk, Visit};
use oxc_span::{GetSpan, Span};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, Hash, Hasher, RandomState};

/// The most names, facts and type nodes one query reads. A query that runs
/// out gives up ([`Kind::GaveUp`]): no finding from `ts/unlisted-action`
/// (`on` and `once` included), `ts/unlisted-method` or `ts/override`, as for
/// a chain cut by [`CHAIN_LINKS`]. A limit of this tool must not raise an
/// error.
const STEP_LIMIT: u32 = 256;

const UNLISTED_ACTION: &str = "ts/unlisted-action";
const UNLISTED_METHOD: &str = "ts/unlisted-method";
const OVERRIDE: &str = "ts/override";

/// What to do when the data has no advice for a method.
const OTHER_WAY: &str = "Get the same answer through a method that the documentation lists as \
                         served, for example by calling a view function.";

/// What to say for a method with no counterpart among the served ones.
const NO_REPLACEMENT: &str = "The method is not among those the documentation lists, and this \
                              tool's data has no replacement for it.";

/// ethers event names that need no log query or filter.
const PLAIN_EVENTS: [&str; 4] = ["block", "error", "network", "debug"];

/// Globals that are never a client or provider, when the file does not bind
/// the name itself.
const NON_CLIENT_GLOBALS: [&str; 6] = [
    "process",
    "window",
    "document",
    "globalThis",
    "self",
    "console",
];

/// Global generic types whose argument says what the value is; a value
/// typed with one of them is not taken for something else.
const TYPE_WRAPPERS: [&str; 6] = [
    "ReturnType",
    "Awaited",
    "InstanceType",
    "Promise",
    "Readonly",
    "NonNullable",
];

/// Prefixes of import sources that name a module of the project through a
/// path alias (`@/lib/client`), which this front end does not read.
const PATH_ALIASES: [&str; 5] = ["@/", "~/", "~~/", "#", "src/"];

/// Namespaces of JSON-RPC method names. A string outside them is not taken
/// for a method, so `res.send("not_found")` stays silent.
const RPC_NAMESPACES: [&str; 16] = [
    "eth", "net", "web3", "debug", "trace", "txpool", "personal", "wallet", "admin", "miner",
    "parity", "erigon", "ots", "engine", "rpc", "zks",
];

fn arg_expr<'e, 'a>(a: &'e Argument<'a>) -> Option<&'e Expression<'a>> {
    a.as_expression().map(strip)
}

fn is_local(method: &str) -> bool {
    facts()
        .local_node_prefixes
        .iter()
        .any(|p| method.starts_with(p))
}

fn is_served(method: &str) -> bool {
    facts().served.contains(method)
}

/// `a`, `a and b`, `a, b and c`.
fn and_list(items: &[&str]) -> String {
    match items {
        [] => String::new(),
        [one] => (*one).to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// Advice for a method that the data gives none for.
fn advice_for(method: &str) -> Option<&'static str> {
    match method {
        "eth_createAccessList" => Some("Send the transaction without an access list."),
        "eth_simulateV1" => Some("Simulate each call on its own with call or simulateContract."),
        m if m.starts_with("eth_getBlockTransactionCountBy") => Some(
            "Read the block with getBlock and count its transactions; Quant's documentation \
             lists eth_getBlockByNumber as permissioned: check there which transactions it \
             shows.",
        ),
        m if ["debug_", "trace_", "txpool_"]
            .iter()
            .any(|p| m.starts_with(p)) =>
        {
            Some(NO_REPLACEMENT)
        }
        _ => None,
    }
}

/// The advice for a call that needs `methods`: the advice above, the ethers
/// advice for subscriptions when it watches or uses a filter, the ethers
/// advice for the same method, or a pointer to the served methods.
fn instead_for(methods: &[&str], watching: bool) -> String {
    if let Some(a) = methods.iter().find_map(|m| advice_for(m)) {
        return a.to_string();
    }
    let ethers = &facts().ethers_calls;
    if watching || methods.iter().any(|m| m.contains("Filter")) {
        if let Some(c) = ethers.iter().find(|c| c.events_only) {
            return c.instead.clone();
        }
    }
    methods
        .iter()
        .find_map(|m| ethers.iter().find(|c| c.needs == *m))
        .map_or_else(|| OTHER_WAY.to_string(), |c| c.instead.clone())
}

// What the file says about its names.

/// Where an imported name comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Module {
    /// `viem` or `viem/actions`, whose names are actions.
    ViemActions,
    /// Another library module: the rest of viem, ethers, Hardhat, wagmi,
    /// `@wagmi/core`.
    Library,
    /// A relative module, judged by what it imports and defines.
    Relative,
    /// A module of the project named through a path alias, not read.
    Project,
    /// Any other package.
    Package,
}

fn module_of(spec: &str) -> Module {
    match library_of(spec) {
        Some(Library::ViemActions) => Module::ViemActions,
        Some(Library::Viem | Library::Ethers | Library::Hardhat | Library::Wagmi) => {
            Module::Library
        }
        Some(Library::HardhatModule | Library::Fusorkit) | None => {
            if is_relative(spec) {
                Module::Relative
            } else if PATH_ALIASES.iter().any(|p| spec.starts_with(p)) {
                Module::Project
            } else {
                Module::Package
            }
        }
    }
}

fn is_wagmi(spec: &str) -> bool {
    library_of(spec) == Some(Library::Wagmi)
}

/// The module named by `require("...")` or `import("...")`, awaited or not.
fn required_module<'e>(e: &'e Expression<'_>) -> Option<&'e str> {
    match strip(e) {
        Expression::CallExpression(c) => c.common_js_require().map(|s| s.value.as_str()),
        Expression::ImportExpression(i) => match &i.source {
            Expression::StringLiteral(s) => Some(s.value.as_str()),
            _ => None,
        },
        _ => None,
    }
}

/// Hands `take` each name an import declaration takes from its module: the
/// local name, the imported name (`None` for the module as a whole) and the
/// module.
fn declared_imports(it: &ImportDeclaration<'_>, mut take: impl FnMut(&str, Option<&str>, &str)) {
    let source = it.source.value.as_str();
    for spec in it.specifiers.iter().flatten() {
        match spec {
            ImportDeclarationSpecifier::ImportSpecifier(s) => {
                take(&s.local.name, Some(&s.imported.name()), source);
            }
            ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => {
                take(&s.local.name, None, source);
            }
            ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => {
                take(&s.local.name, Some("default"), source);
            }
        }
    }
}

/// The module of `import x = require("...")`.
fn required_by_equals<'e>(it: &'e TSImportEqualsDeclaration<'_>) -> Option<&'e str> {
    match &it.module_reference {
        TSModuleReference::ExternalModuleReference(r) => Some(r.expression.value.as_str()),
        _ => None,
    }
}

/// Hands `take` each name that a declarator binds to `require("...")` or
/// `import("...")`, as [`declared_imports`] does; whether the declarator's
/// value is such a call.
fn required_imports(
    it: &VariableDeclarator<'_>,
    mut take: impl FnMut(&str, Option<&str>, &str),
) -> bool {
    let Some(source) = it.init.as_ref().and_then(required_module) else {
        return false;
    };
    match &it.id {
        BindingPattern::BindingIdentifier(id) => take(&id.name, None, source),
        BindingPattern::ObjectPattern(p) => {
            for prop in &p.properties {
                if let (Some(key), BindingPattern::BindingIdentifier(id)) =
                    (prop.key.static_name(), &prop.value)
                {
                    take(&id.name, Some(&key), source);
                }
            }
        }
        _ => {}
    }
    true
}

/// Whether the file takes a name from wagmi, looked for where [`Names`]
/// finds the file's imports, without reading anything else.
fn imports_wagmi(program: &Program<'_>) -> bool {
    struct Look(bool);
    impl<'a> Visit<'a> for Look {
        // What `Names` does not read.
        fn visit_ts_type(&mut self, _: &TSType<'a>) {}
        fn visit_ts_type_alias_declaration(&mut self, _: &TSTypeAliasDeclaration<'a>) {}
        fn visit_ts_interface_declaration(&mut self, _: &TSInterfaceDeclaration<'a>) {}

        fn visit_import_declaration(&mut self, it: &ImportDeclaration<'a>) {
            declared_imports(it, |_, _, source| self.0 |= is_wagmi(source));
        }

        fn visit_ts_import_equals_declaration(&mut self, it: &TSImportEqualsDeclaration<'a>) {
            self.0 |= required_by_equals(it).is_some_and(is_wagmi);
        }

        fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
            required_imports(it, |_, _, source| self.0 |= is_wagmi(source));
            walk::walk_variable_declarator(self, it);
        }
    }
    let mut look = Look(false);
    look.visit_program(program);
    look.0
}

/// A name taken from a module.
#[derive(Debug, Clone)]
struct Import {
    module: Module,
    source: String,
    /// The imported name; `None` for the module as a whole.
    imported: Option<String>,
}

/// The library family whose type names count as client types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Family {
    Viem,
    Ethers,
    Wagmi,
    Hardhat,
}

fn family_of(spec: &str) -> Option<Family> {
    match library_of(spec)? {
        Library::Viem | Library::ViemActions => Some(Family::Viem),
        Library::Ethers => Some(Family::Ethers),
        Library::Wagmi => Some(Family::Wagmi),
        Library::Hardhat | Library::HardhatModule => Some(Family::Hardhat),
        Library::Fusorkit => None,
    }
}

/// Whether a type of a library names a client, provider, signer or
/// contract.
fn is_client_type(family: Family, name: &str) -> bool {
    match family {
        Family::Viem => name.ends_with("Client") || name == "GetContractReturnType",
        Family::Ethers => {
            name.ends_with("Provider")
                || name.ends_with("Signer")
                || matches!(name, "Contract" | "BaseContract" | "Wallet")
        }
        Family::Wagmi => name.ends_with("ClientReturnType"),
        Family::Hardhat => {
            name.ends_with("Client") || name.ends_with("Provider") || name == "HardhatEthersSigner"
        }
    }
}

/// What a type annotation says, kept apart from the syntax tree so that it
/// can be judged once the whole file has been read.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Ty {
    /// `A`, `A.B`, `A<T>`: the first and last names, and the type
    /// arguments.
    Ref {
        root: String,
        last: String,
        args: Vec<Ty>,
    },
    /// `typeof a.b`, by its first name.
    Query(String),
    /// An object type written in place, with the types its properties
    /// declare.
    Literal(Members),
    Union(Vec<Ty>),
    Intersection(Vec<Ty>),
    /// `null`, `undefined`, `void`.
    Nullish,
    /// Any other type.
    Opaque,
}

/// The properties that an object type, an interface or a class declares
/// with a type, in source order, with the position of the first one of each
/// name: finding a property costs the same however many there are.
#[derive(Debug, Clone, Default)]
struct Members {
    list: Vec<(String, Ty)>,
    first: HashMap<String, usize>,
}

impl Members {
    fn push(&mut self, name: String, t: Ty) {
        self.first.entry(name.clone()).or_insert(self.list.len());
        self.list.push((name, t));
    }

    /// The type that the first property called `name` declares.
    fn get(&self, name: &str) -> Option<&Ty> {
        count_member_read();
        self.first.get(name).map(|&i| &self.list[i].1)
    }
}

impl FromIterator<(String, Ty)> for Members {
    fn from_iter<I: IntoIterator<Item = (String, Ty)>>(items: I) -> Members {
        let mut members = Members::default();
        for (name, t) in items {
            members.push(name, t);
        }
        members
    }
}

// Two lists of properties are alike when they declare the same properties in
// the same order; the positions follow from the list.
impl PartialEq for Members {
    fn eq(&self, other: &Members) -> bool {
        self.list == other.list
    }
}

impl Eq for Members {}

impl Hash for Members {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.list.hash(state);
    }
}

fn name_ends(n: &TSTypeName<'_>) -> Option<(String, String)> {
    match n {
        TSTypeName::IdentifierReference(i) => Some((i.name.to_string(), i.name.to_string())),
        TSTypeName::QualifiedName(q) => {
            name_ends(&q.left).map(|(root, _)| (root, q.right.name.to_string()))
        }
        TSTypeName::ThisExpression(_) => None,
    }
}

/// The properties of an object type that declare a type.
fn typed_members(body: &[TSSignature<'_>]) -> Members {
    body.iter()
        .filter_map(|m| match m {
            TSSignature::TSPropertySignature(p) if !p.computed => {
                let key = p.key.static_name()?.to_string();
                let t = p.type_annotation.as_ref()?;
                Some((key, ty_of(&t.type_annotation)))
            }
            _ => None,
        })
        .collect()
}

fn ty_of(t: &TSType<'_>) -> Ty {
    match t {
        TSType::TSTypeReference(r) => match name_ends(&r.type_name) {
            Some((root, last)) => Ty::Ref {
                root,
                last,
                args: r
                    .type_arguments
                    .as_ref()
                    .map(|a| a.params.iter().map(ty_of).collect())
                    .unwrap_or_default(),
            },
            None => Ty::Opaque,
        },
        TSType::TSTypeQuery(q) => match &q.expr_name {
            TSTypeQueryExprName::IdentifierReference(i) => Ty::Query(i.name.to_string()),
            TSTypeQueryExprName::QualifiedName(q) => {
                let mut left = &q.left;
                loop {
                    match left {
                        TSTypeName::QualifiedName(inner) => left = &inner.left,
                        TSTypeName::IdentifierReference(i) => break Ty::Query(i.name.to_string()),
                        TSTypeName::ThisExpression(_) => break Ty::Opaque,
                    }
                }
            }
            _ => Ty::Opaque,
        },
        TSType::TSTypeLiteral(l) => Ty::Literal(typed_members(&l.members)),
        TSType::TSUnionType(u) => Ty::Union(u.types.iter().map(ty_of).collect()),
        TSType::TSIntersectionType(i) => Ty::Intersection(i.types.iter().map(ty_of).collect()),
        TSType::TSParenthesizedType(p) => ty_of(&p.type_annotation),
        TSType::TSNullKeyword(_) | TSType::TSUndefinedKeyword(_) | TSType::TSVoidKeyword(_) => {
            Ty::Nullish
        }
        _ => Ty::Opaque,
    }
}

fn type_info(t: &TSTypeAnnotation<'_>) -> Ty {
    ty_of(&t.type_annotation)
}

/// Collects the member names of type literals and interfaces.
#[derive(Default)]
struct TypeScan {
    members: Vec<String>,
}

impl<'a> Visit<'a> for TypeScan {
    fn visit_ts_property_signature(&mut self, it: &TSPropertySignature<'a>) {
        if let Some(k) = it.key.static_name() {
            self.members.push(k.to_string());
        }
        walk::walk_ts_property_signature(self, it);
    }

    fn visit_ts_method_signature(&mut self, it: &TSMethodSignature<'a>) {
        if let Some(k) = it.key.static_name() {
            self.members.push(k.to_string());
        }
        walk::walk_ts_method_signature(self, it);
    }
}

/// What one binding gives a name (or a class field), before the names are
/// resolved.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum Fact {
    /// Plainly not a client: a literal, a function, a class.
    Other,
    /// `new <callee>(...)`, by the first name of the callee.
    New(Option<String>),
    /// `<callee>(...)`, by the first name of the callee, whether the call
    /// gives a contract (`getContractAt`, `getContract`), and whether it
    /// does so through a runtime environment (`<root>.ethers.getContractAt`,
    /// `<root>.ethers.getContract`, `<root>.viem.getContractAt`).
    Call {
        root: Option<String>,
        contract: bool,
        runtime: bool,
    },
    /// `<value>.connect(...)`.
    Connect(Box<Fact>),
    /// The value of a name.
    Name(String),
    /// Built from `contract.filters`.
    Filters,
    /// A chain longer than [`CHAIN_LINKS`], which gives no finding.
    Cut,
    /// A type annotation.
    Typed(Ty),
    /// A type annotation together with the value it annotates.
    Annotated(Ty, Box<Fact>),
}

/// Whether a callee is `<name>.ethers.getContractAt`,
/// `<name>.ethers.getContract` or `<name>.viem.getContractAt`.
fn through_runtime(callee: &Expression<'_>) -> bool {
    let Expression::StaticMemberExpression(m) = strip(callee) else {
        return false;
    };
    let Expression::StaticMemberExpression(lib) = strip(&m.object) else {
        return false;
    };
    matches!(
        (lib.property.name.as_str(), m.property.name.as_str()),
        ("ethers", "getContractAt" | "getContract") | ("viem", "getContractAt")
    ) && matches!(strip(&lib.object), Expression::Identifier(_))
}

/// What a receiver is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// Shown to be a client, provider or contract of a library.
    Client,
    /// Shown to be something else.
    Other,
    /// A filter built from `contract.filters` (for arguments).
    Filters,
    Unknown,
    /// Not worked out: the query ran out of its steps, or met a chain cut by
    /// [`CHAIN_LINKS`]. No rule fires on it.
    GaveUp,
}

/// The receivers, besides a client, that a rule may flag a call on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Receivers {
    /// An unknown receiver too: the method form of the call rules.
    Unknown,
    /// A client only: `on` and `once`.
    ClientOnly,
}

/// What a flagged call is made on, which sets the finding's severity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Placed {
    /// A receiver the file shows to be a library client, or a library
    /// function called by its own name: the rule's severity, `error`.
    Client,
    /// A receiver the tool cannot place: the rule's lower severity, and the
    /// message says so.
    Unknown,
}

/// What the message of a finding on a receiver the tool cannot place adds.
const UNPLACED: &str = "this tool could not tell what the receiver of the call is";

/// A finding of `rule`, placed: on a receiver the tool cannot place, at
/// the rule's severity for that case, with [`UNPLACED`] added to its
/// message.
fn placed_finding(
    cx: &RuleCx<'_>,
    rule: &'static str,
    span: Span,
    message: &str,
    instead: &str,
    placed: Placed,
) -> Option<Finding> {
    match placed {
        Placed::Client => cx.finding(rule, span, message.to_string(), instead.to_string()),
        Placed::Unknown => {
            let lower = crate::rules()
                .iter()
                .find(|r| r.id == rule)
                .and_then(|r| r.unplaced)
                .unwrap_or(Severity::Warning);
            let message = format!("{}; {UNPLACED}.", message.trim_end_matches('.'));
            cx.finding(rule, span, message, instead.to_string())
                .map(|f| f.at_most(lower))
        }
    }
}

#[cfg(test)]
thread_local! {
    /// Links of member and call chains read on this thread.
    pub(super) static LINKS: Cell<u64> = const { Cell::new(0) };
}

/// Counts one link of a chain read, for the tests.
fn count_link() {
    #[cfg(test)]
    LINKS.with(|l| l.set(l.get() + 1));
}

#[cfg(test)]
thread_local! {
    /// Facts compared with one another on this thread while the bindings of
    /// names are stored.
    pub(super) static COMPARED: Cell<u64> = const { Cell::new(0) };
}

/// Counts one comparison of facts, for the tests.
fn count_compared() {
    #[cfg(test)]
    COMPARED.with(|c| c.set(c.get() + 1));
}

#[cfg(test)]
thread_local! {
    /// Files whose names were read on this thread.
    pub(super) static NAMES_READ: Cell<u64> = const { Cell::new(0) };
    /// Facts read by queries on this thread.
    pub(super) static FACTS_READ: Cell<u64> = const { Cell::new(0) };
}

/// Counts one fact read by a query, for the tests.
fn count_fact_read() {
    #[cfg(test)]
    FACTS_READ.with(|n| n.set(n.get() + 1));
}

#[cfg(test)]
thread_local! {
    /// Declared properties looked at on this thread to find a property's type.
    pub(super) static MEMBERS_READ: Cell<u64> = const { Cell::new(0) };
    /// Neighbours looked at on this thread to find an import's module.
    pub(super) static NEIGHBOURS_READ: Cell<u64> = const { Cell::new(0) };
}

/// Counts one declared property looked at, for the tests.
fn count_member_read() {
    #[cfg(test)]
    MEMBERS_READ.with(|n| n.set(n.get() + 1));
}

/// Counts one neighbour looked at, for the tests.
fn count_neighbour_read() {
    #[cfg(test)]
    NEIGHBOURS_READ.with(|n| n.set(n.get() + 1));
}

/// The most links of a member or call chain read to find its root, so that
/// a long chain costs the same at every call. A method call costs two links
/// (the call and the member it calls), so the root of a chain of up to 128
/// method calls is found.
///
/// A chain cut by the cap gives no finding: no call on it, on a member of
/// it or on a name bound to it is flagged by `ts/unlisted-action` (`on` and
/// `once` included), `ts/unlisted-method` or `ts/override`, and no
/// `.filters` is seen in it. Its root may be another package as well as a
/// client, so this errs to silence.
pub(super) const CHAIN_LINKS: usize = 256;

/// What a member or call chain says, read once from its end to its root.
enum Chain {
    /// Read to its start: the root's name (`None` when the chain starts at
    /// something other than a name, such as `new A()` or a literal), and
    /// whether a link is `.filters`.
    Read { root: Option<String>, filters: bool },
    /// Longer than [`CHAIN_LINKS`]: neither its root nor its other links
    /// are known.
    Cut,
}

fn chain(e: &Expression<'_>) -> Chain {
    let mut e = strip(e);
    let mut filters = false;
    for _ in 0..CHAIN_LINKS {
        count_link();
        e = match e {
            Expression::Identifier(i) => {
                return Chain::Read {
                    root: Some(i.name.to_string()),
                    filters,
                }
            }
            Expression::StaticMemberExpression(m) => {
                filters |= m.property.name == "filters";
                strip(&m.object)
            }
            Expression::ComputedMemberExpression(m) => strip(&m.object),
            Expression::CallExpression(c) => strip(&c.callee),
            _ => {
                return Chain::Read {
                    root: None,
                    filters,
                }
            }
        };
    }
    Chain::Cut
}

/// The last name of a callee: `c` in `a.b.c`.
fn last_name<'e>(e: &'e Expression<'_>) -> Option<&'e str> {
    match strip(e) {
        Expression::Identifier(i) => Some(i.name.as_str()),
        Expression::StaticMemberExpression(m) => Some(m.property.name.as_str()),
        _ => None,
    }
}

/// Whether a link of the chain is `.filters`, in a chain read to its start.
fn mentions_filters(e: &Expression<'_>) -> bool {
    matches!(chain(e), Chain::Read { filters: true, .. })
}

/// What a value says about the name it is bound to.
///
/// `.connect(...)` layers are peeled first, in a loop, so a long run of them
/// is read once and does not count against [`CHAIN_LINKS`]. Any number of
/// layers says what one says (a client stays a client, anything else
/// becomes unknown), so they are kept as one. A value built from
/// `contract.filters` is a filter, connected or not.
fn fact_of(e: &Expression<'_>) -> Option<Fact> {
    let mut e = strip(e);
    let mut connected = false;
    while let Expression::CallExpression(c) = e {
        match strip(&c.callee) {
            Expression::StaticMemberExpression(m) if m.property.name == "connect" => {
                connected = true;
                e = strip(&m.object);
            }
            _ => break,
        }
    }
    let fact = match e {
        Expression::CallExpression(_) | Expression::StaticMemberExpression(_) => match chain(e) {
            Chain::Cut => return Some(Fact::Cut),
            Chain::Read { filters: true, .. } => return Some(Fact::Filters),
            Chain::Read { root, .. } => match e {
                Expression::CallExpression(c) => Fact::Call {
                    root,
                    contract: matches!(last_name(&c.callee), Some("getContractAt" | "getContract")),
                    runtime: through_runtime(&c.callee),
                },
                _ => return None,
            },
        },
        Expression::NewExpression(n) => match chain(&n.callee) {
            Chain::Cut => return Some(Fact::Cut),
            Chain::Read { root, .. } => Fact::New(root),
        },
        Expression::Identifier(i) => Fact::Name(i.name.to_string()),
        Expression::ObjectExpression(_)
        | Expression::ArrayExpression(_)
        | Expression::StringLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_)
        | Expression::BigIntLiteral(_)
        | Expression::RegExpLiteral(_)
        | Expression::TemplateLiteral(_)
        | Expression::ArrowFunctionExpression(_)
        | Expression::FunctionExpression(_)
        | Expression::ClassExpression(_) => Fact::Other,
        _ => return None,
    };
    Some(if connected {
        Fact::Connect(Box::new(fact))
    } else {
        fact
    })
}

/// The different facts of one name, each kept once, in the order first
/// seen. A fact is looked up by its hash, so storing one costs the same
/// however many different facts the name already has.
#[derive(Default)]
struct FactList {
    list: Vec<Fact>,
    /// The position in `list` of the first fact with each hash.
    first: HashMap<u64, usize>,
}

impl FactList {
    /// Adds `fact`, whose hash is `hash`, unless the list holds it already.
    fn insert(&mut self, fact: Fact, hash: u64) {
        let held = match self.first.get(&hash) {
            None => false,
            Some(&i) if same(&self.list[i], &fact) => true,
            // Two different facts with one hash: rare enough that the whole
            // list may be searched.
            Some(_) => self.list.iter().any(|f| same(f, &fact)),
        };
        if !held {
            self.first.entry(hash).or_insert(self.list.len());
            self.list.push(fact);
        }
    }
}

/// Whether two facts are the same; each comparison is counted for the tests.
fn same(a: &Fact, b: &Fact) -> bool {
    count_compared();
    a == b
}

/// The type annotation of the only fact in `facts`, if it carries one.
fn sole_type(facts: &[Fact]) -> Option<&Ty> {
    match facts {
        [Fact::Typed(t) | Fact::Annotated(t, _)] => Some(t),
        _ => None,
    }
}

/// The memo key of an alias judged for a call of `called`.
fn alias_key(called: &str, alias: &str) -> String {
    format!("alias {called} {alias}")
}

/// What the file says about its names, from one pass over it.
///
/// [`Scope`] reads the same file for the origins of clients, and keeps maps
/// that look like two of these but mean something else, so both stay:
/// `bound` here also counts each assignment to a name as a whole
/// (`c = make()`), where `Scope` counts declarations only and records the
/// assignment as a value of the name; `imports` here holds every import,
/// from any module, by the kind of module and with `import()` as well,
/// where `Scope` keeps only the names that viem, ethers and Hardhat supply.
#[derive(Default)]
struct Names {
    /// How many times each name is bound, or assigned to as a whole.
    bound: HashMap<String, u32>,
    /// What the bindings of each name say, each different fact once: three
    /// hundred parameters typed alike are judged as one.
    facts: HashMap<String, FactList>,
    /// Hashes the facts for [`FactList`], with keys of its own.
    hasher: RandomState,
    /// How many bindings of each name say something, alike or not.
    given: HashMap<String, u32>,
    /// What the file says about each class field: its type, its value, and
    /// the values assigned to `this.<field>`.
    fields: HashMap<String, Vec<Fact>>,
    /// Names taken from modules.
    imports: HashMap<String, Import>,
    /// Classes, interfaces and enums declared in the file.
    local_types: HashSet<String>,
    /// Type aliases declared in the file, with what they stand for.
    aliases: HashMap<String, Ty>,
    /// The properties that the interfaces and classes of the file declare
    /// with a type.
    declared: HashMap<String, Members>,
    /// The classes being read, innermost last.
    classes: Vec<Option<String>>,
    /// Method, field and key names the file itself defines.
    members: HashSet<String>,
    /// Whether the file imports from wagmi.
    wagmi: bool,
    /// What the file's relative imports say, one step away.
    neighbours: Vec<Neighbour>,
    /// The position in `neighbours` of the first one of each import source.
    neighbour_at: HashMap<String, usize>,
    /// The names that stand for Hardhat's runtime environment, worked out
    /// once the whole file is read.
    runtime_envs: HashSet<String>,
    /// Names, facts and type nodes read by the current query.
    steps: Cell<u32>,
    /// How many queries are running, nested; the outermost one starts with
    /// a fresh count and memo.
    active: Cell<u32>,
    /// The kind of each name and alias already judged in this query.
    memo: RefCell<HashMap<String, Kind>>,
    /// The names and aliases being judged; met again, they are unknown.
    busy: RefCell<HashSet<String>>,
}

impl Names {
    fn of(program: &Program<'_>, neighbours: &[Neighbour]) -> Names {
        #[cfg(test)]
        NAMES_READ.with(|n| n.set(n.get() + 1));
        let mut neighbour_at = HashMap::new();
        for (i, n) in neighbours.iter().enumerate() {
            neighbour_at.entry(n.source.clone()).or_insert(i);
        }
        let mut names = Names {
            neighbours: neighbours.to_vec(),
            neighbour_at,
            ..Names::default()
        };
        names.visit_program(program);
        names.runtime_envs = names.runtime_envs_of();
        names
    }

    fn bound_once(&self, name: &str) -> bool {
        self.bound.get(name) == Some(&1)
    }

    fn add(&mut self, name: &str, fact: Fact) {
        *slot(&mut self.given, name) += 1;
        let hash = self.hasher.hash_one(&fact);
        slot(&mut self.facts, name).insert(fact, hash);
    }

    /// The different facts of `name`, in the order first seen.
    fn facts_of(&self, name: &str) -> &[Fact] {
        self.facts.get(name).map_or(&[][..], |f| f.list.as_slice())
    }

    fn add_field(&mut self, name: &str, fact: Fact) {
        slot(&mut self.fields, name).push(fact);
    }

    fn import(&mut self, local: &str, imported: Option<&str>, source: &str) {
        self.wagmi |= is_wagmi(source);
        self.imports.insert(
            local.to_string(),
            Import {
                module: module_of(source),
                source: source.to_string(),
                imported: imported.map(str::to_string),
            },
        );
    }

    /// `ethers`, `viem` or `hre` used without a binding: Hardhat's globals.
    fn is_hardhat_global(&self, name: &str) -> bool {
        matches!(name, "ethers" | "viem" | "hre") && !self.bound.contains_key(name)
    }

    /// A relative module: unknown when it may hand out a library value (it
    /// takes one from a library, or re-exports a module this front end
    /// does not read) and does not define `called` itself; otherwise
    /// something else. For the module object as a whole (`whole`: a
    /// namespace or default import, a `require`), its exported names count
    /// among what it defines.
    fn relative_kind(&self, source: &str, called: &str, whole: bool) -> Kind {
        let neighbour = self.neighbour_at.get(source).map(|&i| {
            count_neighbour_read();
            &self.neighbours[i]
        });
        match neighbour {
            Some(n) if n.members.contains(called) => Kind::Other,
            // The module object itself, whose members are its exports.
            Some(n) if whole && n.exports.contains(called) => Kind::Other,
            Some(n) if n.library_values || n.reexports => Kind::Unknown,
            _ => Kind::Other,
        }
    }

    fn import_kind(&self, import: &Import, called: &str) -> Kind {
        match import.module {
            Module::ViemActions | Module::Library => Kind::Client,
            Module::Package => Kind::Other,
            Module::Project => Kind::Unknown,
            Module::Relative => {
                let whole = import.imported.as_deref().is_none_or(|n| n == "default");
                self.relative_kind(&import.source, called, whole)
            }
        }
    }

    /// What the value built from a name (`new A()`, `a()`) is.
    fn built_from(&self, root: &str, called: &str) -> Kind {
        if let Some(import) = self.imports.get(root).filter(|_| self.bound_once(root)) {
            return self.import_kind(import, called);
        }
        if self.local_types.contains(root) {
            return Kind::Other;
        }
        Kind::Unknown
    }

    /// What a name is: the kind all its bindings agree on, or `Unknown`.
    /// With `own`, a type annotation says nothing: only what the value
    /// itself shows counts.
    fn name_kind(&self, name: &str, called: &str, own: bool) -> Kind {
        self.query(|| self.name_kind_in(name, called, own))
    }

    fn name_kind_in(&self, name: &str, called: &str, own: bool) -> Kind {
        if let Some(import) = self.imports.get(name).filter(|_| self.bound_once(name)) {
            return self.import_kind(import, called);
        }
        let Some(&n) = self.bound.get(name) else {
            return if NON_CLIENT_GLOBALS.contains(&name) {
                Kind::Other
            } else {
                Kind::Unknown
            };
        };
        // Every binding must say something; alike ones are judged once.
        if self.given.get(name).copied().unwrap_or(0) != n {
            return Kind::Unknown;
        }
        let facts = self.facts_of(name);
        let key = format!("name {own} {called} {name}");
        self.memoised(key, || {
            if self.over_budget() {
                Kind::GaveUp
            } else {
                self.agree(facts, called, own)
            }
        })
    }

    /// Runs one query: the outermost starts with a fresh count and memo.
    fn query<T>(&self, f: impl FnOnce() -> T) -> T {
        if self.active.get() == 0 {
            self.steps.set(0);
            self.memo.borrow_mut().clear();
            self.busy.borrow_mut().clear();
        }
        self.active.set(self.active.get() + 1);
        let out = f();
        self.active.set(self.active.get() - 1);
        out
    }

    /// Whether the query has used its whole budget.
    fn exhausted(&self) -> bool {
        self.steps.get() >= STEP_LIMIT
    }

    /// Counts one step (a name, a fact or a type node read); true once the
    /// query has taken too many.
    fn over_budget(&self) -> bool {
        self.steps.set(self.steps.get() + 1);
        self.steps.get() > STEP_LIMIT
    }

    /// The kind under `key`, worked out at most once per query. A key met
    /// again while it is being worked out (a cycle) is unknown.
    fn memoised(&self, key: String, f: impl FnOnce() -> Kind) -> Kind {
        if let Some(k) = self.memo.borrow().get(&key) {
            return *k;
        }
        if !self.busy.borrow_mut().insert(key.clone()) {
            return Kind::Unknown;
        }
        let k = f();
        self.busy.borrow_mut().remove(&key);
        self.memo.borrow_mut().insert(key, k);
        k
    }

    /// The kind that all of `facts` agree on. Two facts that disagree make it
    /// unknown, whatever the facts not read say; otherwise a fact given up on
    /// makes it given up on.
    fn agree(&self, facts: &[Fact], called: &str, own: bool) -> Kind {
        let mut first = None;
        let mut gave_up = false;
        for f in facts {
            if self.exhausted() {
                return Kind::GaveUp;
            }
            match self.resolve(f, called, own) {
                Kind::GaveUp => gave_up = true,
                k => match first {
                    None => first = Some(k),
                    Some(prev) if prev != k => return Kind::Unknown,
                    Some(_) => {}
                },
            }
        }
        if gave_up {
            Kind::GaveUp
        } else {
            first.unwrap_or(Kind::Unknown)
        }
    }

    /// What one fact says. Each fact read costs a step, whatever its kind,
    /// so the budget bounds a name with many different bindings too.
    fn resolve(&self, fact: &Fact, called: &str, own: bool) -> Kind {
        count_fact_read();
        if self.over_budget() {
            return Kind::GaveUp;
        }
        match fact {
            Fact::Other => Kind::Other,
            Fact::Cut => Kind::GaveUp,
            Fact::Filters => Kind::Filters,
            Fact::New(root) => match root {
                Some(r) if self.is_hardhat_global(r) => Kind::Client,
                // A class the file neither imports nor binds: a global such
                // as `WebSocket` or `Map`.
                Some(r) if !self.bound.contains_key(r) && !self.imports.contains_key(r) => {
                    Kind::Other
                }
                Some(r) => self.built_from(r, called),
                None => Kind::Unknown,
            },
            // `getContract` and `getContractAt` give a contract only when
            // they are the library's own: a Hardhat global, a library
            // import, a method of a client, or reached through a runtime
            // environment.
            Fact::Call {
                contract: true,
                root,
                runtime,
            } => match root {
                Some(r) if self.is_hardhat_global(r) || *runtime && self.is_runtime_env(r) => {
                    Kind::Client
                }
                Some(r) => match self.name_kind(r, called, false) {
                    k @ (Kind::Client | Kind::GaveUp) => k,
                    _ => Kind::Unknown,
                },
                None => Kind::Unknown,
            },
            Fact::Call { root, .. } => root
                .as_ref()
                .map_or(Kind::Unknown, |r| self.built_from(r, called)),
            Fact::Connect(inner) => match self.resolve(inner, called, own) {
                k @ (Kind::Client | Kind::GaveUp) => k,
                _ => Kind::Unknown,
            },
            Fact::Name(n) => self.name_kind(n, called, own),
            Fact::Typed(_) if own => Kind::Unknown,
            Fact::Typed(t) => self.type_kind(t, called),
            // A value built by a library's own function decides, whatever
            // the annotation says.
            Fact::Annotated(t, value) => match self.resolve(value, called, own) {
                Kind::Client => Kind::Client,
                Kind::GaveUp if own => Kind::GaveUp,
                _ if own => Kind::Unknown,
                _ => self.type_kind(t, called),
            },
        }
    }

    /// Whether a name stands for Hardhat's runtime environment.
    fn is_runtime_env(&self, name: &str) -> bool {
        self.runtime_envs.contains(name)
    }

    /// The names that stand for Hardhat's runtime environment: `hre` (a
    /// parameter, an import) unless the file binds it to a value of its own,
    /// and every name typed `HardhatRuntimeEnvironment`. They depend on the
    /// whole file only, so they are worked out once, not in each query.
    fn runtime_envs_of(&self) -> HashSet<String> {
        let hre_type =
            |t: &Ty| matches!(t, Ty::Ref { last, .. } if last == "HardhatRuntimeEnvironment");
        let mut envs: HashSet<String> = self
            .facts
            .iter()
            .filter(|(_, facts)| {
                facts.list.iter().any(|f| match f {
                    Fact::Typed(t) | Fact::Annotated(t, _) => hre_type(t),
                    _ => false,
                })
            })
            .map(|(name, _)| name.clone())
            .collect();
        if !self.holds_own_value("hre") {
            envs.insert("hre".to_string());
        }
        envs
    }

    /// Whether the file binds `name` to a value of its own: a literal (an
    /// object literal included), a function, a class, or a `new` of a class
    /// it declares. The judgement is per name across the file, not per
    /// scope: one such binding anywhere makes every `hre` of the file not
    /// the runtime environment, which errs to silence.
    fn holds_own_value(&self, name: &str) -> bool {
        let own = |f: &Fact| match f {
            Fact::Other => true,
            Fact::New(Some(class)) => self.local_types.contains(class),
            _ => false,
        };
        self.facts_of(name).iter().any(|f| match f {
            Fact::Annotated(_, value) => own(value),
            f => own(f),
        })
    }

    /// Whether `name` is a global generic type that the file does not
    /// declare or import.
    fn is_wrapper(&self, name: &str) -> bool {
        TYPE_WRAPPERS.contains(&name)
            && !self.imports.contains_key(name)
            && !self.aliases.contains_key(name)
            && !self.local_types.contains(name)
    }

    /// What a value of a type is. A type is a client only when it names a
    /// client type of a library or the type of a library value; an object
    /// type, and an interface or class of the file, are something else.
    fn type_kind(&self, t: &Ty, called: &str) -> Kind {
        self.query(|| self.type_kind_in(t, called))
    }

    fn type_kind_in(&self, t: &Ty, called: &str) -> Kind {
        // An alias already judged in this query costs no step.
        if let Ty::Ref { root, last, .. } = t {
            if root == last && self.aliases.contains_key(root) {
                if let Some(k) = self.memo.borrow().get(&alias_key(called, root)) {
                    return *k;
                }
            }
        }
        if self.over_budget() {
            return Kind::GaveUp;
        }
        // A union or intersection with a client among its members is a
        // client: the members after it need not be read. Without one, a
        // member given up on makes the whole given up on.
        let each = |ts: &[Ty]| {
            let mut all_other = true;
            let mut any = false;
            let mut gave_up = false;
            for t in ts.iter().filter(|t| **t != Ty::Nullish) {
                if self.exhausted() {
                    return Kind::GaveUp;
                }
                match self.type_kind_in(t, called) {
                    Kind::Client => return Kind::Client,
                    Kind::Other => {}
                    Kind::GaveUp => gave_up = true,
                    _ => all_other = false,
                }
                any = true;
            }
            if gave_up {
                Kind::GaveUp
            } else if any && all_other {
                Kind::Other
            } else {
                Kind::Unknown
            }
        };
        match t {
            Ty::Ref { root, last, args } => self.ref_kind(root, last, args, called),
            Ty::Query(root) if self.is_hardhat_global(root) => Kind::Client,
            Ty::Query(root) => match self.name_kind(root, called, false) {
                k @ (Kind::Client | Kind::GaveUp) => k,
                _ => Kind::Unknown,
            },
            Ty::Literal(_) => Kind::Other,
            Ty::Union(ts) | Ty::Intersection(ts) => each(ts),
            Ty::Nullish | Ty::Opaque => Kind::Unknown,
        }
    }

    fn ref_kind(&self, root: &str, last: &str, args: &[Ty], called: &str) -> Kind {
        let simple = root == last;
        if simple && self.is_wrapper(root) {
            return args
                .first()
                .map_or(Kind::Unknown, |a| self.type_kind_in(a, called));
        }
        if let Some(import) = self.imports.get(root) {
            if let Some(mut family) = family_of(&import.source) {
                // Hardhat's `ethers` and `viem` namespaces.
                if !simple && family == Family::Hardhat {
                    match import.imported.as_deref() {
                        Some("ethers") => family = Family::Ethers,
                        Some("viem") => family = Family::Viem,
                        _ => {}
                    }
                }
                let name = if simple {
                    import
                        .imported
                        .as_deref()
                        .filter(|n| *n != "default")
                        .unwrap_or(root)
                } else {
                    last
                };
                // A library type that names no client is data: unknown.
                return if is_client_type(family, name) {
                    Kind::Client
                } else {
                    Kind::Unknown
                };
            }
        }
        if !simple && self.is_hardhat_global(root) && root != "hre" {
            let family = if root == "viem" {
                Family::Viem
            } else {
                Family::Ethers
            };
            return if is_client_type(family, last) {
                Kind::Client
            } else {
                Kind::Unknown
            };
        }
        if simple {
            if let Some(a) = self.aliases.get(root) {
                return self.memoised(alias_key(called, root), || self.type_kind_in(a, called));
            }
        }
        if self.local_types.contains(root) {
            Kind::Other
        } else if let Some(import) = self.imports.get(root) {
            self.import_kind(import, called)
        } else if !self.bound.contains_key(root) && !self.aliases.contains_key(root) {
            // A global type such as `Response`.
            Kind::Other
        } else {
            Kind::Unknown
        }
    }

    /// The type an expression is declared with: a name bound once, with a
    /// type annotation; a field of `this` declared once with a type; or a
    /// property that such a type declares.
    fn static_type(&self, e: &Expression<'_>) -> Option<&Ty> {
        match strip(e) {
            Expression::Identifier(i) if self.bound_once(&i.name) => {
                sole_type(self.facts_of(&i.name))
            }
            Expression::StaticMemberExpression(m)
                if matches!(strip(&m.object), Expression::ThisExpression(_)) =>
            {
                sole_type(
                    self.fields
                        .get(m.property.name.as_str())
                        .map_or(&[][..], Vec::as_slice),
                )
            }
            Expression::StaticMemberExpression(m) => {
                let t = self.static_type(&m.object)?;
                self.member_type(t, &m.property.name, 0)
            }
            _ => None,
        }
    }

    /// The type that `t` declares for its property `name`, when the file
    /// declares `t` (an object type, an alias, an interface or a class).
    fn member_type<'s>(&'s self, t: &'s Ty, name: &str, depth: u8) -> Option<&'s Ty> {
        if depth > 8 {
            return None;
        }
        match t {
            Ty::Literal(ms) => ms.get(name),
            Ty::Ref { root, last, args } if root == last => {
                if matches!(root.as_str(), "Readonly" | "NonNullable") && self.is_wrapper(root) {
                    self.member_type(args.first()?, name, depth + 1)
                } else if let Some(a) = self.aliases.get(root) {
                    self.member_type(a, name, depth + 1)
                } else {
                    self.declared.get(root)?.get(name)
                }
            }
            _ => None,
        }
    }

    /// The kind of a receiver, for a call of the method `called`.
    fn kind_of(&self, e: &Expression<'_>, called: &str, scope: &Scope) -> Kind {
        self.kind(e, called, scope, false)
    }

    fn kind(&self, e: &Expression<'_>, called: &str, scope: &Scope, own: bool) -> Kind {
        if scope.origin_of_expr(e) != Origin::Unknown {
            return Kind::Client;
        }
        match strip(e) {
            Expression::Identifier(i) => self.name_kind(&i.name, called, own),
            Expression::ThisExpression(_) => Kind::Other,
            Expression::StaticMemberExpression(m)
                if matches!(strip(&m.object), Expression::ThisExpression(_)) =>
            {
                self.fields
                    .get(m.property.name.as_str())
                    .map_or(Kind::Unknown, |f| self.query(|| self.agree(f, called, own)))
            }
            // An export reached through a namespace import of a relative
            // module is judged as if it were imported by name.
            Expression::StaticMemberExpression(m) if self.namespace_of(&m.object).is_some() => self
                .namespace_of(&m.object)
                .map_or(Kind::Unknown, |source| {
                    self.relative_kind(source, called, false)
                }),
            // A property that a declared type declares follows its type;
            // any other property of a typed value is unknown.
            Expression::StaticMemberExpression(m) if !own => match self.static_type(&m.object) {
                Some(t) => self
                    .member_type(t, &m.property.name, 0)
                    .map_or(Kind::Unknown, |t| self.type_kind(t, called)),
                None => self.carried(&m.object, called, scope),
            },
            Expression::StaticMemberExpression(m) => self.carried(&m.object, called, scope),
            Expression::ComputedMemberExpression(m) => self.carried(&m.object, called, scope),
            Expression::PrivateFieldExpression(m) => self.carried(&m.object, called, scope),
            e => fact_of(e).map_or(Kind::Unknown, |f| {
                self.query(|| self.resolve(&f, called, own))
            }),
        }
    }

    /// The source of a relative module that `e` stands for as a whole: a
    /// namespace import (`import * as m`, `import m = require(...)`,
    /// `const m = require(...)`) bound nowhere else.
    fn namespace_of(&self, e: &Expression<'_>) -> Option<&str> {
        let Expression::Identifier(i) = strip(e) else {
            return None;
        };
        self.imports
            .get(i.name.as_str())
            .filter(|import| {
                import.module == Module::Relative
                    && import.imported.is_none()
                    && self.bound_once(&i.name)
            })
            .map(|import| import.source.as_str())
    }

    /// A member of something else is something else, when the value itself
    /// shows it (not its type annotation); a member of a value given up on
    /// is given up on.
    fn carried(&self, object: &Expression<'_>, called: &str, scope: &Scope) -> Kind {
        match self.kind(object, called, scope, true) {
            k @ (Kind::Other | Kind::GaveUp) => k,
            _ => Kind::Unknown,
        }
    }

    /// Whether a call of `called` on a receiver of `kind` may be flagged,
    /// and how: always on a client; on an unknown receiver only when
    /// `receivers` allows it and the file does not define `called` itself,
    /// and then below `error`; never on something else, nor on a receiver
    /// given up on.
    fn placed(&self, kind: Kind, called: &str, receivers: Receivers) -> Option<Placed> {
        match kind {
            Kind::Client => Some(Placed::Client),
            Kind::Unknown if receivers == Receivers::Unknown && !self.members.contains(called) => {
                Some(Placed::Unknown)
            }
            Kind::Unknown | Kind::Other | Kind::Filters | Kind::GaveUp => None,
        }
    }

    fn is_filters(&self, e: &Expression<'_>) -> bool {
        mentions_filters(e)
            || matches!(strip(e), Expression::Identifier(i)
                if self.name_kind(&i.name, "", false) == Kind::Filters)
    }

    /// The viem name a callee stands for: a name imported from `viem` or
    /// `viem/actions` and bound nowhere else, or a member of such a
    /// namespace. Unlike [`Scope::imported_callee`], it takes only those two
    /// modules, whose names are actions, and it counts a name bound again
    /// by assignment as bound twice.
    fn viem_callee<'n>(&'n self, callee: &'n Expression<'_>) -> Option<&'n str> {
        let viem = |name: &str| {
            self.imports
                .get(name)
                .filter(|i| i.module == Module::ViemActions && self.bound_once(name))
        };
        match strip(callee) {
            Expression::Identifier(i) => viem(&i.name).and_then(|i| i.imported.as_deref()),
            Expression::StaticMemberExpression(m) => match strip(&m.object) {
                Expression::Identifier(o)
                    if viem(&o.name).is_some_and(|i| i.imported.is_none()) =>
                {
                    Some(m.property.name.as_str())
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// A property of the class being read, declared with a type.
    fn declare(&mut self, name: &str, t: Ty) {
        if let Some(Some(class)) = self.classes.last() {
            self.declared
                .entry(class.clone())
                .or_default()
                .push(name.to_string(), t);
        }
    }

    fn member(&mut self, key: &PropertyKey<'_>, computed: bool) -> Option<String> {
        let name = key.static_name().filter(|_| !computed)?.to_string();
        self.members.insert(name.clone());
        Some(name)
    }
}

impl<'a> Visit<'a> for Names {
    fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
        *slot(&mut self.bound, &it.name) += 1;
    }

    // Names in type positions bind nothing.
    fn visit_ts_type(&mut self, _: &TSType<'a>) {}

    fn visit_ts_type_alias_declaration(&mut self, it: &TSTypeAliasDeclaration<'a>) {
        let mut scan = TypeScan::default();
        scan.visit_ts_type(&it.type_annotation);
        self.members.extend(scan.members);
        self.aliases
            .insert(it.id.name.to_string(), ty_of(&it.type_annotation));
    }

    fn visit_ts_interface_declaration(&mut self, it: &TSInterfaceDeclaration<'a>) {
        self.local_types.insert(it.id.name.to_string());
        let mut scan = TypeScan::default();
        scan.visit_ts_interface_body(&it.body);
        self.members.extend(scan.members);
        self.declared
            .insert(it.id.name.to_string(), typed_members(&it.body.body));
    }

    fn visit_class(&mut self, it: &Class<'a>) {
        self.classes
            .push(it.id.as_ref().map(|id| id.name.to_string()));
        walk::walk_class(self, it);
        self.classes.pop();
    }

    fn visit_method_definition(&mut self, it: &MethodDefinition<'a>) {
        self.member(&it.key, it.computed);
        walk::walk_method_definition(self, it);
    }

    fn visit_property_definition(&mut self, it: &PropertyDefinition<'a>) {
        if let Some(name) = self.member(&it.key, it.computed) {
            if let Some(t) = &it.type_annotation {
                self.declare(&name, type_info(t));
            }
            let fact = match &it.type_annotation {
                Some(t) => Some(Fact::Typed(type_info(t))),
                None => it.value.as_ref().and_then(fact_of),
            };
            if let Some(fact) = fact {
                self.add_field(&name, fact);
            }
        }
        walk::walk_property_definition(self, it);
    }

    fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
        self.member(&it.key, it.computed);
        walk::walk_object_property(self, it);
    }

    fn visit_import_declaration(&mut self, it: &ImportDeclaration<'a>) {
        declared_imports(it, |local, imported, source| {
            self.import(local, imported, source);
        });
        walk::walk_import_declaration(self, it);
    }

    fn visit_ts_import_equals_declaration(&mut self, it: &TSImportEqualsDeclaration<'a>) {
        if let Some(source) = required_by_equals(it) {
            self.import(&it.id.name, None, source);
        }
        walk::walk_ts_import_equals_declaration(self, it);
    }

    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        let required = required_imports(it, |local, imported, source| {
            self.import(local, imported, source);
        });
        match &it.id {
            BindingPattern::BindingIdentifier(id) if !required => {
                let value = it.init.as_ref().and_then(fact_of);
                let fact = match (&it.type_annotation, value) {
                    (Some(t), Some(v)) => Some(Fact::Annotated(type_info(t), Box::new(v))),
                    (Some(t), None) => Some(Fact::Typed(type_info(t))),
                    (None, v) => v,
                };
                if let Some(fact) = fact {
                    self.add(&id.name, fact);
                }
            }
            _ => {}
        }
        walk::walk_variable_declarator(self, it);
    }

    fn visit_formal_parameter(&mut self, it: &FormalParameter<'a>) {
        if let (BindingPattern::BindingIdentifier(id), Some(t)) = (&it.pattern, &it.type_annotation)
        {
            let fact = Fact::Typed(type_info(t));
            // `constructor(private client: PublicClient)` is also a field.
            if it.accessibility.is_some() || it.readonly || it.r#override {
                self.declare(&id.name, type_info(t));
                self.add_field(&id.name, fact.clone());
            }
            self.add(&id.name, fact);
        }
        walk::walk_formal_parameter(self, it);
    }

    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        let value = (it.operator == AssignmentOperator::Assign)
            .then(|| fact_of(&it.right))
            .flatten();
        match &it.left {
            AssignmentTarget::AssignmentTargetIdentifier(id) => {
                *slot(&mut self.bound, &id.name) += 1;
                if let Some(fact) = value {
                    self.add(&id.name, fact);
                }
            }
            AssignmentTarget::StaticMemberExpression(m)
                if matches!(m.object, Expression::ThisExpression(_)) =>
            {
                if let Some(fact) = value {
                    self.add_field(&m.property.name, fact);
                }
            }
            _ => {}
        }
        walk::walk_assignment_expression(self, it);
    }

    fn visit_declaration(&mut self, it: &Declaration<'a>) {
        let id = match it {
            Declaration::FunctionDeclaration(f) => f.id.as_ref(),
            Declaration::ClassDeclaration(c) => {
                if let Some(id) = &c.id {
                    self.local_types.insert(id.name.to_string());
                }
                c.id.as_ref()
            }
            Declaration::TSEnumDeclaration(e) => {
                self.local_types.insert(e.id.name.to_string());
                Some(&e.id)
            }
            _ => None,
        };
        if let Some(id) = id {
            self.add(&id.name, Fact::Other);
        }
        walk::walk_declaration(self, it);
    }
}

/// Hands every call of the program to `f`.
fn each_call(program: &Program<'_>, f: impl FnMut(&CallExpression<'_>)) {
    struct Calls<F>(F);
    impl<'a, F: FnMut(&CallExpression<'_>)> Visit<'a> for Calls<F> {
        fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
            hand(&mut self.0, it);
            walk::walk_call_expression(self, it);
        }
    }
    // Kept out of the walk, which recurses as deep as the calls nest: the
    // work on one call must not widen each of its frames.
    #[inline(never)]
    fn hand<F: FnMut(&CallExpression<'_>)>(f: &mut F, it: &CallExpression<'_>) {
        f(it);
    }
    Calls(f).visit_program(program);
}

// ts/unlisted-action

/// A viem action that the data marks as not working, unless every way it
/// has of working needs a local test node.
fn viem_action(name: &str) -> Option<&'static ViemAction> {
    facts()
        .viem_no
        .iter()
        .find(|a| a.action == name && !a.needs.iter().all(|alt| alt.iter().any(|m| is_local(m))))
}

/// An ethers call of the data; `getSigner` and `send` belong to other rules.
fn ethers_call(name: &str) -> Option<&'static EthersCall> {
    facts()
        .ethers_calls
        .iter()
        .find(|c| c.name == name && !matches!(c.name.as_str(), "getSigner" | "send"))
}

fn viem_texts(a: &ViemAction) -> (String, String) {
    let alts: Vec<Vec<&str>> = a
        .needs
        .iter()
        .map(|alt| {
            alt.iter()
                .map(String::as_str)
                .filter(|m| !is_served(m) && !is_local(m))
                .collect::<Vec<_>>()
        })
        .filter(|alt| !alt.is_empty())
        .collect();
    let message = match alts.as_slice() {
        [one] if one.len() == 1 => {
            format!(
                "{} needs {}, which is not among {SERVED_METHODS}.",
                a.action, one[0]
            )
        }
        _ => {
            let each: Vec<String> = alts.iter().map(|alt| and_list(alt)).collect();
            format!(
                "{} needs {}; none of these is among {SERVED_METHODS}.",
                a.action,
                each.join(", or ")
            )
        }
    };
    let methods: Vec<&str> = alts.iter().flatten().copied().collect();
    (
        message,
        instead_for(&methods, a.action.starts_with("watch")),
    )
}

fn ethers_texts(c: &EthersCall) -> (String, String) {
    let message = if c.needs.starts_with("eth_") {
        format!(
            "{} needs {}, which is not among {SERVED_METHODS}.",
            c.name, c.needs
        )
    } else {
        format!("{}: {}", c.name, c.needs)
    };
    (message, c.instead.clone())
}

/// Whether the first argument of `on` or `once` asks for contract events or
/// a log filter: an event name or signature (`"Transfer"`,
/// `"Transfer(address,address,uint256)"`), `"*"`, `"pending"`, a filter
/// object or topic list, or a filter built from `contract.filters`. A name
/// held in a variable, a lowercase name (`"data"`, `"accountsChanged"`) and
/// a name in capitals (`"SIGINT"`) are taken for other events.
fn asks_for_logs(e: &Expression<'_>, names: &Names) -> bool {
    match e {
        Expression::StringLiteral(s) => {
            let name = s.value.as_str();
            if PLAIN_EVENTS.contains(&name) {
                return false;
            }
            let event_like = name.starts_with(|c: char| c.is_ascii_uppercase())
                && name.chars().any(|c| c.is_ascii_lowercase());
            matches!(name, "*" | "pending") || name.contains('(') || event_like
        }
        Expression::ObjectExpression(_) | Expression::ArrayExpression(_) => true,
        e => names.is_filters(e),
    }
}

/// What `ts/unlisted-action` found at a call.
enum Found {
    Viem(&'static ViemAction),
    Ethers(&'static EthersCall),
}

/// `ts/unlisted-action`, `ts/unlisted-method` and `ts/override`, over a
/// whole file: its names are read once and its calls walked once. The
/// findings of each rule come in source order, the rules in this order.
pub(crate) fn call_rules(program: &Program<'_>, cx: &RuleCx<'_>, out: &mut Vec<Finding>) {
    let on = [UNLISTED_ACTION, UNLISTED_METHOD, OVERRIDE].map(|rule| (cx.enabled)(rule));
    if !on.contains(&true) {
        return;
    }
    // Without the signal of a library, or an import from wagmi (which counts
    // for viem), the rules are silent and the names are not read.
    if !(cx.signal.viem || cx.signal.ethers || imports_wagmi(program)) {
        return;
    }
    let names = Names::of(program, &cx.signal.neighbours);
    let viem_on = cx.signal.viem || names.wagmi;
    let mut texts = Texts::new();
    let (mut actions, mut methods, mut overridden) = (Vec::new(), Vec::new(), Vec::new());
    each_call(program, |call| {
        if on[0] {
            unlisted_action(call, cx, &names, viem_on, &mut texts, &mut actions);
        }
        if on[1] {
            unlisted_method(call, cx, &names, &mut methods);
        }
        if on[2] {
            overrides(call, cx, &names, &mut overridden);
        }
    });
    out.extend(actions);
    out.extend(methods);
    out.extend(overridden);
}

/// The texts of each action and ethers call, made once for a file.
type Texts = HashMap<(TextOf, &'static str), (String, String)>;

/// What a text of `ts/unlisted-action` is about.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum TextOf {
    ViemAction,
    EthersCall,
}

/// `ts/unlisted-action`: a viem action that the data marks as not working,
/// as a method (`client.getLogs(...)`) or as a function imported from viem
/// (`getLogs(client, ...)`), and the ethers calls of the data.
///
/// The method form fires on a client always, on an unknown receiver unless
/// the file defines the called name itself, and never on something else.
/// `on` and `once` fire only on a client, or, for a filter built from
/// `contract.filters`, on an unknown receiver too; never on something else.
/// Only a call on a client, or the function form, is an error; a call on a
/// receiver the tool cannot place is a warning.
fn unlisted_action(
    call: &CallExpression<'_>,
    cx: &RuleCx<'_>,
    names: &Names,
    viem_on: bool,
    texts: &mut Texts,
    out: &mut Vec<Finding>,
) {
    let mut report = |span: Span, found: Found, placed: Placed| {
        let (message, instead) = match found {
            Found::Viem(a) => texts
                .entry((TextOf::ViemAction, a.action.as_str()))
                .or_insert_with(|| viem_texts(a)),
            Found::Ethers(c) => texts
                .entry((TextOf::EthersCall, c.name.as_str()))
                .or_insert_with(|| ethers_texts(c)),
        };
        out.extend(placed_finding(
            cx,
            UNLISTED_ACTION,
            span,
            message,
            instead,
            placed,
        ));
    };
    let callee = strip(&call.callee);
    if let Some(name) = names.viem_callee(callee) {
        if viem_on && !call.arguments.is_empty() {
            if let Some(a) = viem_action(name) {
                let span = match callee {
                    Expression::StaticMemberExpression(m) => m.property.span,
                    e => e.span(),
                };
                // The library's own function, whatever it is given.
                report(span, Found::Viem(a), Placed::Client);
            }
        }
        return;
    }
    let Expression::StaticMemberExpression(m) = callee else {
        return;
    };
    let name = m.property.name.as_str();
    let viem = viem_action(name).filter(|_| viem_on);
    let ethers = ethers_call(name).filter(|_| cx.signal.ethers);
    if viem.is_none() && ethers.is_none() {
        return;
    }
    let kind = || names.kind_of(&m.object, name, cx.scope);
    if let Some(a) = viem {
        if let Some(placed) = names.placed(kind(), name, Receivers::Unknown) {
            report(m.property.span, Found::Viem(a), placed);
        }
    } else if let Some(c) = ethers {
        let placed = if c.events_only {
            call.arguments.first().and_then(arg_expr).and_then(|first| {
                if names.is_filters(first) {
                    // A filter built from `contract.filters` asks for logs:
                    // an error on a client, a warning on a receiver the tool
                    // cannot place, nothing on something else.
                    match kind() {
                        Kind::Client => Some(Placed::Client),
                        Kind::Unknown => Some(Placed::Unknown),
                        _ => None,
                    }
                } else if asks_for_logs(first, names) {
                    names.placed(kind(), name, Receivers::ClientOnly)
                } else {
                    None
                }
            })
        } else {
            names.placed(kind(), name, Receivers::Unknown)
        };
        if let Some(placed) = placed {
            report(m.property.span, Found::Ethers(c), placed);
        }
    }
}

// ts/unlisted-method

/// Whether a string is shaped like a JSON-RPC method: a known namespace, an
/// underscore, a name.
fn is_rpc_method(s: &str) -> bool {
    s.split_once('_').is_some_and(|(ns, rest)| {
        RPC_NAMESPACES.contains(&ns)
            && !rest.is_empty()
            && rest.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// `ts/unlisted-method`: `x.request({ method: "..." })`,
/// `request({ method: "..." })` and `x.send("...", params)` whose method is
/// a literal outside the served list, on a receiver (or a bare `request`)
/// that may be a client. Methods of local test nodes are never flagged;
/// wallet methods are left to `ts/node-signing`.
fn unlisted_method(
    call: &CallExpression<'_>,
    cx: &RuleCx<'_>,
    names: &Names,
    out: &mut Vec<Finding>,
) {
    let callee = strip(&call.callee);
    let (name, holder, is_member) = match callee {
        Expression::Identifier(i) => (i.name.as_str(), callee, false),
        Expression::StaticMemberExpression(m) => (m.property.name.as_str(), &m.object, true),
        _ => return,
    };
    let method = match (name, call.arguments.first().and_then(arg_expr)) {
        ("send", Some(e)) if is_member => literal_text(e),
        ("request", Some(Expression::ObjectExpression(o))) => {
            sole_property(o, "method").and_then(|p| literal_text(&p.value))
        }
        _ => None,
    };
    let Some((method, span)) = method else {
        return;
    };
    if !is_rpc_method(method)
        || is_served(method)
        || is_local(method)
        || is_node_signing_method(method)
    {
        return;
    }
    let Some(placed) = names.placed(
        names.kind_of(holder, name, cx.scope),
        name,
        Receivers::Unknown,
    ) else {
        return;
    };
    out.extend(placed_finding(
        cx,
        UNLISTED_METHOD,
        span,
        &format!("{method} is not among {SERVED_METHODS}."),
        &instead_for(&[method], false),
        placed,
    ));
}

// ts/override

/// `ts/override`: `stateOverride` or `blockOverrides` in the options of
/// `call`, `simulateContract` or `readContract` (eth_call), and
/// `stateOverride` in the options of `estimateGas` (eth_estimateGas). The
/// documentation states no such limit for a block override on
/// eth_estimateGas, so that one is not flagged.
///
/// The method form (`client.call({ ... })`) reads the first argument, on a
/// receiver that may be a client; the function form (`call(client,
/// { ... })`) reads the second, and only for viem's own functions.
fn overrides(call: &CallExpression<'_>, cx: &RuleCx<'_>, names: &Names, out: &mut Vec<Finding>) {
    let callee = strip(&call.callee);
    let (name, options, receiver) = if let Some(name) = names.viem_callee(callee) {
        (name, call.arguments.get(1), None)
    } else if let Expression::StaticMemberExpression(m) = callee {
        (
            m.property.name.as_str(),
            call.arguments.first(),
            Some(&m.object),
        )
    } else {
        return;
    };
    // The name and the options first: they are cheap to read, the
    // receiver's kind is not.
    let (method, keys): (&str, &[&str]) = match name {
        "call" | "simulateContract" | "readContract" => {
            ("eth_call", &["stateOverride", "blockOverrides"])
        }
        "estimateGas" => ("eth_estimateGas", &["stateOverride"]),
        _ => return,
    };
    let Some(Expression::ObjectExpression(options)) = options.and_then(arg_expr) else {
        return;
    };
    // The function form is the library's own function: a client's call.
    let placed = match receiver {
        None => Placed::Client,
        Some(receiver) => {
            match names.placed(
                names.kind_of(receiver, name, cx.scope),
                name,
                Receivers::Unknown,
            ) {
                Some(placed) => placed,
                None => return,
            }
        }
    };
    for p in &options.properties {
        let ObjectPropertyKind::ObjectProperty(p) = p else {
            continue;
        };
        if p.computed {
            continue;
        }
        let Some(key) = p
            .key
            .static_name()
            .and_then(|k| keys.iter().find(|w| **w == k))
        else {
            continue;
        };
        let empty = match strip(&p.value) {
            Expression::NullLiteral(_) => true,
            Expression::Identifier(i) => i.name == "undefined",
            _ => false,
        };
        if empty {
            continue;
        }
        let what = if *key == "stateOverride" {
            "state override"
        } else {
            "block override"
        };
        out.extend(placed_finding(
            cx,
            OVERRIDE,
            p.key.span(),
            &format!(
                "{key} is passed to {name}, and Quant's documentation says that {method} \
                 accepts no {what}."
            ),
            "Leave the override out: deploy the state you need, or run this check against a \
             local node.",
            placed,
        ));
    }
}

#[cfg(test)]
mod tests {
    use crate::ts::{file_signal, scan_script};
    use crate::{Finding, Severity, Source};
    use std::path::{Path, PathBuf};

    const MINE: [&str; 3] = ["ts/unlisted-action", "ts/unlisted-method", "ts/override"];

    fn fixture(rel: &str) -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures")
            .join(rel)
    }

    /// Scans a fixture with its own signal and the rules of this module on.
    fn scan(rel: &str) -> Vec<Finding> {
        let path = fixture(rel);
        let src = std::fs::read_to_string(&path).unwrap();
        let signal = file_signal(&path, &src, &|p| std::fs::read_to_string(p).ok());
        let mut out = scan_script(&path, &src, &signal, &|id| MINE.contains(&id));
        out.sort_by_key(|f| (f.start.line, f.start.column));
        out
    }

    fn summary(found: &[Finding]) -> Vec<(&'static str, u32, Severity)> {
        found
            .iter()
            .map(|f| (f.rule, f.start.line, f.severity))
            .collect()
    }

    fn errors(rule: &'static str, lines: &[u32]) -> Vec<(&'static str, u32, Severity)> {
        errors_but(rule, lines, &[])
    }

    /// Like [`errors`], but the lines in `unplaced` are warnings: their
    /// receivers cannot be placed.
    fn errors_but(
        rule: &'static str,
        lines: &[u32],
        unplaced: &[u32],
    ) -> Vec<(&'static str, u32, Severity)> {
        lines
            .iter()
            .map(|&l| {
                let severity = if unplaced.contains(&l) {
                    Severity::Warning
                } else {
                    Severity::Error
                };
                (rule, l, severity)
            })
            .collect()
    }

    // ts/unlisted-action

    #[test]
    fn viem_actions_outside_the_list_are_flagged() {
        let found = scan("ts-unlisted-action/flagged.ts");
        assert_eq!(
            summary(&found),
            // Line 20 calls a parameter without a type.
            errors_but(
                "ts/unlisted-action",
                &[9, 10, 11, 12, 13, 14, 15, 20, 21, 25, 28, 31],
                &[20],
            ),
            "{found:#?}"
        );
        assert!(found
            .iter()
            .all(|f| f.source == Source::Docs("Fusion Rollup")));
    }

    #[test]
    fn ethers_calls_outside_the_list_are_flagged() {
        let found = scan("ts-unlisted-action/flagged-ethers.ts");
        assert_eq!(
            summary(&found),
            // Line 23 listens on a value typed `unknown`.
            errors_but(
                "ts/unlisted-action",
                &[7, 8, 9, 10, 11, 12, 17, 19, 21, 23, 24],
                &[23],
            ),
            "{found:#?}"
        );
    }

    #[test]
    fn clients_that_the_file_shows_are_flagged() {
        let found = scan("ts-unlisted-action/flagged-clients.ts");
        assert_eq!(
            summary(&found),
            errors("ts/unlisted-action", &[16, 21, 30, 31, 36, 39]),
            "{found:#?}"
        );
    }

    #[test]
    fn a_wagmi_client_counts_without_a_viem_import() {
        let src = "import { usePublicClient } from \"wagmi\";\n\
                   const c = usePublicClient();\nc.getLogs({});\n\
                   c.request({ method: \"eth_getLogs\" });\nc.call({ stateOverride: [] });\n";
        let lines: Vec<u32> = inline(src).into_iter().map(|(l, _)| l).collect();
        assert_eq!(lines, [3, 4, 5]);
    }

    #[test]
    fn the_names_are_read_only_when_a_call_rule_can_fire() {
        // The findings of a file, and how many times its names were read.
        let read = |src: &str| {
            super::NAMES_READ.with(|n| n.set(0));
            let found = inline(src).len();
            (found, super::NAMES_READ.with(|n| n.get()))
        };
        let none = "import axios from \"axios\";\naxios.getLogs({});\n\
                    function f(c) { c.getLogs({}); c.request({ method: \"eth_getLogs\" }); }\n";
        assert_eq!(read(none), (0, 0));
        let viem = "import { http } from \"viem\";\nfunction f(c) { c.getLogs({}); }\n";
        assert_eq!(read(viem), (1, 1));
        let ethers =
            "import { Contract } from \"ethers\";\nfunction f(c) { c.queryFilter(\"T\"); }\n";
        assert_eq!(read(ethers), (1, 1));
        let wagmi = "import { usePublicClient } from \"wagmi\";\n\
                     const c = usePublicClient();\nc.getLogs({});\n";
        assert_eq!(read(wagmi), (1, 1));
    }

    /// Every script under `dir`, in its folders too.
    fn scripts(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                scripts(&path, out);
            } else if path.extension().is_some_and(|e| {
                ["ts", "tsx", "js", "mjs", "cjs", "jsx"]
                    .iter()
                    .any(|x| e == *x)
            }) {
                out.push(path);
            }
        }
    }

    /// Whether the quick look and the names find an import from wagmi, if
    /// the source parses.
    fn wagmi_both_ways(path: &Path, src: &str) -> Option<(bool, bool)> {
        let alloc = oxc_allocator::Allocator::default();
        let ret = oxc_parser::Parser::new(&alloc, src, crate::ts::source_type(path)).parse();
        (!ret.panicked && ret.errors.is_empty()).then(|| {
            (
                super::imports_wagmi(&ret.program),
                super::Names::of(&ret.program, &[]).wagmi,
            )
        })
    }

    #[test]
    fn the_quick_look_finds_wagmi_where_the_names_do() {
        let mut files = Vec::new();
        scripts(&fixture(""), &mut files);
        let mut wagmi = 0;
        for path in &files {
            let src = std::fs::read_to_string(path).unwrap();
            if let Some((quick, names)) = wagmi_both_ways(path, &src) {
                assert_eq!(quick, names, "{}", path.display());
                wagmi += usize::from(names);
            }
        }
        assert!(files.len() > 60 && wagmi > 0, "{} {wagmi}", files.len());
        for (src, imports) in [
            ("import { useAccount } from \"wagmi\";\n", true),
            ("import type { Config } from \"wagmi\";\n", true),
            ("import * as w from \"@wagmi/core\";\n", true),
            ("import w from \"wagmi/chains\";\n", true),
            ("import w = require(\"wagmi\");\n", true),
            ("const { useAccount: a } = require(\"wagmi\");\n", true),
            (
                "async function f() { const w = await import(\"@wagmi/core\"); }\n",
                true,
            ),
            (
                "declare module \"m\" { import { a } from \"wagmi\"; }\n",
                true,
            ),
            ("import \"wagmi\";\n", false),
            ("import {} from \"wagmi\";\n", false),
            ("const [a] = require(\"wagmi\");\n", false),
            ("const { [k]: a } = require(\"wagmi\");\n", false),
            ("export { useAccount } from \"wagmi\";\n", false),
            ("let t: typeof import(\"wagmi\");\n", false),
            ("import { a } from \"wagmi-extra\";\n", false),
        ] {
            let both = wagmi_both_ways(Path::new("a.ts"), src);
            assert_eq!(both, Some((imports, imports)), "{src}");
        }
    }

    #[test]
    fn a_member_the_file_defines_silences_unknown_receivers_only() {
        let head = "import { createPublicClient, http } from \"viem\";\n\
                    const router = { getLogs: async () => [] };\n";
        let unknown = format!("{head}function f(given) {{ given.getLogs(); }}\n");
        assert!(inline(&unknown).is_empty());
        let client =
            format!("{head}const c = createPublicClient({{ transport: http() }});\nc.getLogs();\n");
        assert_eq!(inline(&client).len(), 1);
    }

    #[test]
    fn a_contract_built_from_hardhat_s_global_ethers_is_a_client() {
        let src = "const p = hre.ethers.provider;\n\
                   const c = new ethers.Contract(a, abi, p);\nc.on(\"Transfer\", f);\n\
                   const w = new WebSocket(u);\nw.on(\"Transfer\", f);\n";
        let lines: Vec<u32> = inline(src).into_iter().map(|(l, _)| l).collect();
        assert_eq!(lines, [3]);
    }

    #[test]
    fn this_counts_by_what_the_class_declares() {
        let head = "import { type PublicClient } from \"viem\";\nclass Svc {}\n";
        let quiet = [
            "class A { getLogs() {} run() { this.getLogs(); } }\n",
            "class A { svc = new Svc(); run() { this.svc.getLogs(1); } }\n",
            "class A { constructor(private svc: Svc) {} run() { this.svc.getLogs(1); } }\n",
        ];
        for body in quiet {
            assert!(inline(&format!("{head}{body}")).is_empty(), "{body}");
        }
        let loud = [
            "class A { constructor(private c: PublicClient) {} run() { this.c.getLogs(); } }\n",
            "class A { c: PublicClient; run() { this.c.getLogs(); } }\n",
            "class A { run() { this.c.getLogs(); } }\n",
        ];
        for body in loud {
            assert_eq!(inline(&format!("{head}{body}")).len(), 1, "{body}");
        }
    }

    #[test]
    fn neighbours_decide_by_library_values_and_their_own_members() {
        let viem_values = "import { http } from \"viem\";\n";
        let repo_src = "import { parseEther } from \"viem\";\n\
                        import { LogRepo } from \"./repo\";\n\
                        function q(r: LogRepo) { r.getLogs(\"0x\"); }\n";
        let types_only = "import type { Address } from \"viem\";\n\
                          export class LogRepo { getLogs(a: Address) { return a; } }\n";
        assert!(with_neighbours(repo_src, &[("repo.ts", types_only)]).is_empty());
        let types_no_member = "import type { Address } from \"viem\";\nexport class LogRepo {}\n";
        assert!(with_neighbours(repo_src, &[("repo.ts", types_no_member)]).is_empty());
        let values_no_member = format!("{viem_values}export class LogRepo {{}}\n");
        assert_eq!(
            with_neighbours(repo_src, &[("repo.ts", &values_no_member)]),
            [3]
        );
        let db_src = "import { parseEther } from \"viem\";\n\
                      import { db } from \"./db\";\ndb.getLogs(\"0x\");\n";
        let own = format!("{viem_values}export const db = {{ getLogs(a) {{ return a; }} }};\n");
        assert!(with_neighbours(db_src, &[("db.ts", &own)]).is_empty());
        let client_src = "import { client } from \"./client\";\nclient.getLogs({});\n";
        let typed_only =
            "import type { PublicClient } from \"viem\";\nexport declare const client: PublicClient;\n";
        assert!(with_neighbours(client_src, &[("client.ts", typed_only)]).is_empty());
    }

    #[test]
    fn look_alikes_of_actions_are_not_flagged() {
        for file in [
            "clean.ts",
            "clean-own-methods.ts",
            "clean-typed.ts",
            "clean-receivers.ts",
            "clean-events.ts",
        ] {
            let found = scan(&format!("ts-unlisted-action/{file}"));
            assert!(found.is_empty(), "{file}: {found:#?}");
        }
    }

    #[test]
    fn a_project_without_the_libraries_gives_nothing() {
        let found = scan("ts-unlisted-action/no-import.ts");
        assert!(found.is_empty(), "{found:#?}");
    }

    #[test]
    fn the_action_message_names_the_method_and_the_instead_comes_from_the_data() {
        let found = scan("ts-unlisted-action/flagged.ts");
        let f = &found[0];
        assert_eq!(
            f.message,
            "getLogs needs eth_getLogs, which is not among the methods that Quant's \
             documentation lists as served."
        );
        let receipts = crate::data::facts()
            .ethers_calls
            .iter()
            .find(|c| c.name == "getLogs")
            .unwrap();
        assert_eq!(f.instead, receipts.instead);
        let watch = &found[2];
        assert!(
            watch
                .message
                .starts_with("watchEvent needs eth_getLogs, or eth_newFilter"),
            "{}",
            watch.message
        );
        assert!(found.iter().all(|f| !f.instead.is_empty()));
        assert!(found.iter().all(|f| !f.message.contains("gateway")));
    }

    #[test]
    fn the_ethers_message_comes_from_the_data() {
        let found = scan("ts-unlisted-action/flagged-ethers.ts");
        let on = crate::data::facts()
            .ethers_calls
            .iter()
            .find(|c| c.name == "on")
            .unwrap();
        assert!(found[2].message.contains(&on.needs), "{}", found[2].message);
        assert_eq!(found[2].instead, on.instead);
        assert!(found[1]
            .message
            .starts_with("queryFilter needs eth_getLogs"));
    }

    fn inline(src: &str) -> Vec<(u32, String)> {
        let signal = file_signal(Path::new("a.ts"), src, &|_| None);
        scan_script(Path::new("a.ts"), src, &signal, &|id| MINE.contains(&id))
            .into_iter()
            .map(|f| (f.start.line, f.message))
            .collect()
    }

    #[test]
    fn a_receiver_counts_unless_the_file_shows_it_is_something_else() {
        let head = "import { EventEmitter } from \"events\";\nimport { http } from \"viem\";\n";
        let call = "e.getLogs({});\n";
        let built = format!("{head}const e = new EventEmitter();\n{call}");
        assert!(inline(&built).is_empty());
        let received = format!("{head}const e = make();\n{call}");
        assert_eq!(inline(&received).len(), 1);
        let rebound = format!("{head}let e = new EventEmitter();\ne = make();\n{call}");
        assert_eq!(inline(&rebound).len(), 1);
        let param = format!("{head}const e = new EventEmitter();\nfunction g(e) {{ {call} }}\n");
        assert_eq!(inline(&param).len(), 1);
        assert!(inline(&format!("{head}process.getLogs({{}});\n")).is_empty());
        let shadowed = format!("{head}const process = make();\nprocess.getLogs({{}});\n");
        assert_eq!(inline(&shadowed).len(), 1);
    }

    #[test]
    fn on_and_once_need_a_provider_or_a_contract() {
        let head = "import { Contract } from \"ethers\";\n";
        let quiet = [
            "const e = make();\ne.on(\"Transfer\", f);\n",
            "function g(e) { e.on(\"Transfer\", f); }\n",
            "this.contract.on(\"Transfer\", f);\n",
        ];
        for body in quiet {
            assert!(inline(&format!("{head}{body}")).is_empty(), "{body}");
        }
        let loud = [
            "const c = new Contract(a, abi, p);\nc.on(\"Transfer\", f);\n",
            "import { getContract } from \"viem\";\n\
             const c = getContract({ address });\nc.on(\"Transfer\", f);\n",
            "const c = new Contract(a, abi, p).connect(s);\nc.on(\"Transfer\", f);\n",
            "function g(c: Contract) { c.on(\"Transfer\", f); }\n",
            "const t = new Contract(a, abi, p).filters.Transfer();\nx.on(t, f);\n",
        ];
        for body in loud {
            assert_eq!(inline(&format!("{head}{body}")).len(), 1, "{body}");
        }
    }

    #[test]
    fn plain_event_names_are_not_flagged_and_log_events_are() {
        let head = "import { Contract } from \"ethers\";\nconst c = new Contract(a, abi, p);\n";
        for quiet in [
            "\"block\"",
            "\"error\"",
            "\"network\"",
            "\"debug\"",
            "\"data\"",
            "\"SIGINT\"",
            "name",
        ] {
            assert!(
                inline(&format!("{head}c.on({quiet}, f);\n")).is_empty(),
                "{quiet}"
            );
        }
        for loud in [
            "\"Transfer\"",
            "\"Transfer(address,address,uint256)\"",
            "\"*\"",
            "\"pending\"",
            "{ topics: [] }",
            "[t]",
            "c.filters.Transfer()",
            "c.filters.Transfer",
        ] {
            assert_eq!(
                inline(&format!("{head}c.once({loud}, f);\n")).len(),
                1,
                "{loud}"
            );
        }
    }

    #[test]
    fn the_instead_fits_the_action() {
        let head = "import { http } from \"viem\";\n";
        let instead = |body: &str| {
            let path = Path::new("a.ts");
            let src = format!("{head}{body}");
            let signal = file_signal(path, &src, &|_| None);
            let out = scan_script(path, &src, &signal, &|id| MINE.contains(&id));
            assert_eq!(out.len(), 1, "{body}: {out:?}");
            out[0].instead.clone()
        };
        assert!(instead("c.createAccessList({});\n").contains("without an access list"));
        for sim in ["simulateCalls", "simulateBlocks"] {
            let text = instead(&format!("c.{sim}({{}});\n"));
            assert!(text.contains("call or simulateContract"), "{text}");
        }
        let count = instead("c.getBlockTransactionCount({});\n");
        assert_eq!(
            count,
            "Read the block with getBlock and count its transactions; Quant's documentation \
             lists eth_getBlockByNumber as permissioned: check there which transactions it \
             shows."
        );
        for m in ["debug_traceTransaction", "trace_block", "txpool_content"] {
            let text = instead(&format!("c.request({{ method: \"{m}\" }});\n"));
            assert!(text.contains("no replacement"), "{m}: {text}");
        }
        let by_method = instead("c.request({ method: \"eth_createAccessList\" });\n");
        assert!(by_method.contains("without an access list"), "{by_method}");
    }

    /// Scans `src/main.ts` with neighbours given by name and text.
    fn with_neighbours(src: &str, files: &[(&str, &str)]) -> Vec<u32> {
        let path = Path::new("src/main.ts");
        let read = |p: &Path| {
            files
                .iter()
                .find(|(name, _)| p == Path::new("src").join(name))
                .map(|(_, text)| text.to_string())
        };
        let signal = file_signal(path, src, &read);
        let mut lines: Vec<u32> = scan_script(path, src, &signal, &|id| MINE.contains(&id))
            .into_iter()
            .map(|f| f.start.line)
            .collect();
        lines.sort();
        lines
    }

    #[test]
    fn a_client_from_a_neighbour_that_imports_a_library_counts() {
        let src = "import { client } from \"./client\";\n\
                   client.getLogs({});\n\
                   client.request({ method: \"eth_getLogs\" });\n\
                   client.call({ to, stateOverride: [] });\n";
        let viem = [("client.ts", "import { http } from \"viem\";\n")];
        assert_eq!(with_neighbours(src, &viem), [2, 3, 4]);
    }

    #[test]
    fn an_import_from_a_neighbour_without_the_libraries_is_something_else() {
        let head = "import { parseEther } from \"viem\";\n";
        let logger = format!("{head}import {{ logger }} from \"./logger\";\nlogger.getLogs();\n");
        let plain = [("logger.ts", "export const logger = console;\n")];
        assert!(with_neighbours(&logger, &plain).is_empty());
        let store = format!("{head}import * as store from \"./store\";\nstore.getLogs();\n");
        let plain = [("store.ts", "export function getLogs() {}\n")];
        assert!(with_neighbours(&store, &plain).is_empty());
        let unread =
            format!("{head}import {{ client }} from \"./client\";\nclient.getLogs({{}});\n");
        assert!(with_neighbours(&unread, &[]).is_empty());
    }

    #[test]
    fn an_ethers_neighbour_does_not_make_an_import_a_contract() {
        let src = "import { token } from \"./contracts\";\n\
                   token.queryFilter(\"Transfer\");\n\
                   token.on(\"Transfer\", f);\n";
        let ethers = [("contracts.ts", "import { Contract } from \"ethers\";\n")];
        assert_eq!(with_neighbours(src, &ethers), [2]);
    }

    #[test]
    fn a_type_that_only_mentions_library_types_is_not_a_client() {
        let quiet = [
            "import type { Address, Log } from \"viem\";\n\
             type LogSource = { getLogs(a: Address): Promise<Log[]> };\n\
             function f(src: LogSource) { src.getLogs(\"0x0\"); }\n",
            "import type { Address } from \"viem\";\n\
             type Caller = { call(o: { to: Address; stateOverride?: unknown[] }): Promise<unknown> };\n\
             function f(c: Caller) { c.call({ to: \"0x0\", stateOverride: [] }); }\n",
            "import { Contract, type Log } from \"ethers\";\n\
             import type TypedEmitter from \"typed-emitter\";\n\
             type Events = { Transfer: (log: Log) => void };\n\
             function f(bus: TypedEmitter<Events>) { bus.on(\"Transfer\", () => {}); }\n",
            "import type { Address } from \"viem\";\n\
             type Src = { addr: Address };\nfunction f(s: Src) { s.getLogs(); }\n",
            "import type { Address } from \"viem\";\n\
             function f(s: { addr: Address }) { s.getLogs(); }\n",
            "import type { Address } from \"viem\";\n\
             interface Src { addr: Address }\nfunction f(s: Src) { s.getLogs(); }\n",
        ];
        for src in quiet {
            assert!(inline(src).is_empty(), "{src}");
        }
        // An alias to data types only is unknown: the method form fires, on
        // and once (which need a client) do not.
        let data = "import { Contract } from \"ethers\";\nimport type { Address } from \"viem\";\n\
                    type A = Address;\nfunction f(a: A) { a.getLogs(); a.on(\"Transfer\", g); }\n";
        let lines: Vec<u32> = inline(data).into_iter().map(|(l, _)| l).collect();
        assert_eq!(lines, [4], "{data}");
    }

    #[test]
    fn a_type_is_a_client_when_it_names_a_client_type_or_a_library_value() {
        let head =
            "import { ethers, Contract, BaseContract, Wallet, JsonRpcProvider, type Signer, \
                    type Log } from \"ethers\";\n\
                    import { createPublicClient, type PublicClient, type WalletClient, \
                    type Client, type TestClient, type PublicActionsClient, \
                    type GetContractReturnType, type Address, type Chain } from \"viem\";\n\
                    import type { Config, UsePublicClientReturnType } from \"wagmi\";\n\
                    import type { GetPublicClientReturnType } from \"@wagmi/core\";\n\
                    import type { HardhatEthersSigner } from \
                    \"@nomicfoundation/hardhat-ethers/signers\";\n\
                    import type { PublicClient as HardhatClient } from \
                    \"@nomicfoundation/hardhat-viem/types\";\n\
                    import type { EthereumProvider } from \"hardhat/types\";\n\
                    import { viem } from \"hardhat\";\n\
                    import type TypedEmitter from \"typed-emitter\";\n";
        let on = |ty: &str| {
            inline(&format!(
                "{head}function g(x: {ty}) {{ x.on(\"Transfer\", f); }}\n"
            ))
        };
        for ty in [
            "PublicClient",
            "WalletClient",
            "Client",
            "TestClient",
            "PublicActionsClient",
            "GetContractReturnType",
            "typeof createPublicClient",
            "ReturnType<typeof createPublicClient>",
            "Awaited<ReturnType<typeof viem.getPublicClient>>",
            "PublicClient | undefined",
            "JsonRpcProvider",
            "ethers.JsonRpcProvider",
            "Signer",
            "Contract",
            "BaseContract",
            "Wallet",
            "UsePublicClientReturnType",
            "GetPublicClientReturnType",
            "HardhatEthersSigner",
            "HardhatClient",
            "EthereumProvider",
        ] {
            assert_eq!(on(ty).len(), 1, "{ty}");
        }
        for ty in [
            "Config",
            "Address",
            "Log",
            "Chain",
            "Promise<Address>",
            "TypedEmitter<Log>",
            "{ on(e: string): void; p: PublicClient }",
            "unknown",
        ] {
            assert!(on(ty).is_empty(), "{ty}");
        }
    }

    /// Eight aliases, each a union of eight references to the next, the
    /// last a client type.
    fn fanned_aliases() -> String {
        crate::ts::speed_tests::alias_chain(8, 8)
    }

    fn names_of(src: &str) -> super::Names {
        let alloc = oxc_allocator::Allocator::default();
        let ret = oxc_parser::Parser::new(&alloc, src, oxc_span::SourceType::ts()).parse();
        super::Names::of(&ret.program, &[])
    }

    fn reference(name: &str) -> super::Ty {
        super::Ty::Ref {
            root: name.to_string(),
            last: name.to_string(),
            args: Vec::new(),
        }
    }

    #[test]
    fn fanned_out_aliases_are_each_judged_once() {
        let names = names_of(&fanned_aliases());
        assert_eq!(
            names.type_kind(&reference("A0"), "getLogs"),
            super::Kind::Client
        );
        // Each alias once: its own node and its eight references.
        assert!(names.steps.get() <= 8 * 10, "{} steps", names.steps.get());
        let src = format!(
            "{}function f(x: A0) {{ x.on(\"Transfer\", g); }}\n",
            fanned_aliases()
        )
        .replace(
            "import type",
            "import { Contract } from \"ethers\";\nimport type",
        );
        assert_eq!(inline(&src).len(), 1);
    }

    #[test]
    fn wide_aliases_stop_at_the_first_client_and_count_a_judged_alias_once() {
        // Ten aliases, each a union of thirty references to the next.
        let names = names_of(&crate::ts::speed_tests::alias_chain(10, 30));
        assert_eq!(
            names.type_kind(&reference("A0"), "getLogs"),
            super::Kind::Client
        );
        // Each alias and its first member: the rest of each union is not read.
        assert!(
            names.steps.get() <= 2 * 10 + 1,
            "{} steps",
            names.steps.get()
        );
        // A union whose client comes last is read to the end, and each alias
        // already judged costs no step.
        let names = names_of(
            "import type { PublicClient } from \"viem\";\ntype B = string;\n\
             type A = B | B | B | B | B | B | B | B | PublicClient;\n",
        );
        assert_eq!(
            names.type_kind(&reference("A"), "getLogs"),
            super::Kind::Client
        );
        assert!(names.steps.get() <= 5, "{} steps", names.steps.get());
    }

    /// Runs `f` on a thread whose stack holds the parse and the walks of a
    /// chain of tens of thousands of calls.
    fn on_big_stack<T: Send>(f: impl FnOnce() -> T + Send) -> T {
        std::thread::scope(|s| {
            std::thread::Builder::new()
                .stack_size(512 * 1024 * 1024)
                .spawn_scoped(s, f)
                .expect("a thread")
                .join()
                .expect("the scan finished")
        })
    }

    /// The findings of `src` with every rule on, and the links of chains
    /// read to judge it.
    fn links_of(src: &str) -> (usize, u64) {
        on_big_stack(|| {
            let signal = crate::ts::Signal {
                viem: true,
                ethers: true,
                ..Default::default()
            };
            super::LINKS.with(|l| l.set(0));
            let found = scan_script(Path::new("a.ts"), src, &signal, &|_| true).len();
            (found, super::LINKS.with(|l| l.get()))
        })
    }

    fn action_chain(n: usize) -> String {
        format!("make(){};\n", ".getLogs({})".repeat(n))
    }

    fn mixed_chain(n: usize) -> String {
        let links = [
            ".getLogs({})",
            ".then(f)",
            ".request({ method: \"eth_getLogs\" })",
            ".call({ stateOverride: [] })",
            ".on(\"Transfer\", f)",
            "[0]",
            ".filters",
        ];
        let chain: String = (0..n).map(|i| links[i % links.len()]).collect();
        format!("make(){chain};\n")
    }

    /// The links read grow no faster than the chain, and the calls past the
    /// cap find nothing: a chain twice as long gives the same findings.
    /// Gives the number of findings.
    fn assert_linear(build: fn(usize) -> String, n: usize) -> usize {
        let (found, small) = links_of(&build(n));
        let (found_twice, large) = links_of(&build(2 * n));
        assert!(found > 0 && found_twice == found, "{found} {found_twice}");
        assert!(small <= 500 * n as u64, "{small} links for {n}");
        assert!(
            large * 10 <= small * 22,
            "{small} links for {n}, {large} for twice"
        );
        found
    }

    #[test]
    fn a_name_bound_alike_in_many_functions_is_judged_once() {
        for n in [300, 3000] {
            let mut src = String::from("import { Contract } from \"ethers\";\n");
            for _ in 0..n {
                src.push_str("function w(token: Contract) { token.on(\"Transfer\", cb); }\n");
            }
            assert_eq!(inline(&src).len(), n);
        }
    }

    #[test]
    fn different_bindings_of_one_name_are_stored_in_linear_steps() {
        let new = |class: &str| super::Fact::New(Some(class.to_string()));
        let names = names_of("x = new A;\nx = new B;\nx = new A;\nx = new C;\nx = new B;\n");
        assert_eq!(names.facts_of("x"), [new("A"), new("B"), new("C")]);
        // Comparisons of facts while `n` different bindings of `x` are
        // stored; each is kept, in the order first seen.
        let compared = |n: usize| {
            let src: String = (0..n).map(|i| format!("x=new A{i};\n")).collect();
            super::COMPARED.with(|c| c.set(0));
            let names = names_of(&src);
            let facts = names.facts_of("x");
            assert_eq!(facts.len(), n);
            assert_eq!(facts[0], new("A0"));
            assert_eq!(facts[n - 1], new(&format!("A{}", n - 1)));
            super::COMPARED.with(|c| c.get())
        };
        let small = compared(20_000);
        assert!(small <= 2 * 20_000, "{small} comparisons for 20,000");
        let large = compared(40_000);
        assert!(large <= 2 * 40_000, "{large} comparisons for 40,000");
    }

    /// The findings of `head` followed by `n` functions made by `function`,
    /// for `n` and twice `n`; the facts read by the queries grow no faster
    /// than the functions.
    fn read_in_linear_steps(head: &str, function: fn(usize) -> String, n: usize) -> [usize; 2] {
        let read = |n: usize| {
            let src: String = (0..n).map(function).collect();
            super::FACTS_READ.with(|c| c.set(0));
            let found = inline(&format!("{head}{src}")).len();
            (found, super::FACTS_READ.with(|c| c.get()))
        };
        let (found, small) = read(n);
        assert!(small <= 300 * n as u64, "{small} facts read for {n}");
        let (found_twice, large) = read(2 * n);
        assert!(
            large * 10 <= small * 22,
            "{small} facts read for {n}, {large} for twice"
        );
        [found, found_twice]
    }

    #[test]
    fn a_name_bound_differently_in_many_functions_is_read_within_the_budget() {
        // Each function binds `x` to a `new` of a class of its own and calls
        // a method on it. `x` has more different bindings than one query may
        // read, so the query gives up, and no rule fires on it.
        let found = read_in_linear_steps(
            "import { http } from \"viem\";\n",
            |i| format!("function f{i}() {{ const x = new K{i}(); x.getLogs({{}}); }}\n"),
            2000,
        );
        assert_eq!(found, [0, 0]);
        // Each function takes `env` typed with a type of its own, which is
        // neither a client nor Hardhat's runtime environment, so the contract
        // it gives is unknown, and `on` fires only on a client.
        let found = read_in_linear_steps(
            "import { Contract } from \"ethers\";\n",
            |i| {
                format!(
                    "function f{i}(env: T{i}) {{ const c = env.ethers.getContractAt(\"T\", a); \
                     c.on(\"Transfer\", cb); }}\n"
                )
            },
            500,
        );
        assert_eq!(found, [0, 0]);
    }

    #[test]
    fn bindings_within_the_budget_are_judged_by_the_model() {
        let classes: Vec<String> = (0..200).map(|i| format!("K{i}")).collect();
        let head = format!(
            "import {{ http }} from \"viem\";\nimport {{ {} }} from \"ethers\";\n\
             class Box {{}}\n",
            classes.join(", ")
        );
        let functions = |call: &str| -> String {
            (0..200)
                .map(|i| format!("function f{i}() {{ const x = new K{i}(); x.{call}; }}\n"))
                .collect()
        };
        // Two hundred different bindings, all clients: `on` fires on each.
        let on = functions("on(\"Transfer\", cb)");
        assert_eq!(inline(&format!("{head}{on}")).len(), 200);
        // One of them something else: `x` is unknown, so `on` stays silent
        // and the method form fires.
        let mixed = |src: String| src.replacen("new K0()", "new Box()", 1);
        assert!(inline(&format!("{head}{}", mixed(on))).is_empty());
        let logs = mixed(functions("getLogs({})"));
        assert_eq!(inline(&format!("{head}{logs}")).len(), 200);
    }

    #[test]
    fn a_property_of_a_wide_type_is_found_in_a_step() {
        const N: usize = 5000;
        let members: String = (0..N).map(|i| format!("m{i}: PublicClient; ")).collect();
        let calls: String = (0..N)
            .map(|i| format!("deps.m{i}.getLogs({{}});\n"))
            .collect();
        let head = "import { http, type PublicClient } from \"viem\";\n";
        for (shape, declaration, annotation) in [
            (
                "interface",
                format!("interface Deps {{ {members}}}\n"),
                "Deps".to_string(),
            ),
            (
                "alias",
                format!("type Deps = {{ {members}}};\n"),
                "Deps".to_string(),
            ),
            ("in place", String::new(), format!("{{ {members}}}")),
        ] {
            let src = format!("{head}{declaration}function f(deps: {annotation}) {{\n{calls}}}\n");
            super::MEMBERS_READ.with(|c| c.set(0));
            // Every property is typed with a client type: each call fires.
            assert_eq!(inline(&src).len(), N, "{shape}");
            let read = super::MEMBERS_READ.with(|c| c.get());
            assert!(read <= 2 * N as u64, "{shape}: {read} properties read");
        }
    }

    #[test]
    fn the_neighbour_of_an_import_is_found_in_a_step() {
        let mut src = String::new();
        for i in 0..300 {
            src.push_str(&format!("import {{ c{i} }} from \"./m{i}\";\n"));
        }
        for j in 0..5000 {
            src.push_str(&format!("c{}.getLogs({{}});\n", j % 300));
        }
        let neighbour = "import { createPublicClient, http } from \"viem\";\n\
                         export const client = createPublicClient({ transport: http() });\n";
        let path = Path::new("src/main.ts");
        let signal = file_signal(path, &src, &|p: &Path| {
            p.extension()
                .is_some_and(|e| e == "ts")
                .then(|| neighbour.to_string())
        });
        assert_eq!(signal.neighbours.len(), 300);
        super::NEIGHBOURS_READ.with(|c| c.set(0));
        // Each neighbour takes library values and defines no `getLogs`: each
        // call is on an unknown receiver and fires.
        let found = scan_script(path, &src, &signal, &|id| MINE.contains(&id)).len();
        assert_eq!(found, 5000);
        let read = super::NEIGHBOURS_READ.with(|c| c.get());
        assert!(read <= 2 * 5000, "{read} neighbours read");
    }

    #[test]
    fn chained_calls_are_read_in_linear_steps() {
        // `make()` is unknown, so each action within the cap fires; each
        // call costs two links, and past the cap none fires.
        assert_eq!(assert_linear(action_chain, 2000), super::CHAIN_LINKS / 2);
        assert_linear(mixed_chain, 2000);
    }

    #[test]
    fn a_chain_is_judged_by_its_root_within_the_cap_and_is_silent_past_it() {
        let actions = |n: usize| ".getLogs({})".repeat(n);
        // From an import of another package: something else, however long.
        for n in [3, 40, 200] {
            let src = format!(
                "import {{ http }} from \"viem\";\nimport axios from \"axios\";\naxios{};\n",
                actions(n)
            );
            assert!(inline(&src).is_empty(), "{n} calls");
            let bound = format!(
                "import {{ http }} from \"viem\";\nimport axios from \"axios\";\n\
                 const r = axios{};\nr.getLogs({{}});\n",
                actions(n)
            );
            assert!(inline(&bound).is_empty(), "bound, {n} calls");
        }
        // From a client built in the file: every call is on a client, so each
        // fires although the file defines a `getLogs` of its own.
        for n in [3, 40] {
            let src = format!(
                "import {{ createPublicClient, http }} from \"viem\";\n\
                 const api = {{ getLogs() {{}} }};\n\
                 createPublicClient({{ transport: http() }}){};\n",
                actions(n)
            );
            assert_eq!(inline(&src).len(), n, "{n} calls");
            let src = format!(
                "import {{ ethers }} from \"ethers\";\nethers.getDefaultProvider(){};\n",
                ".on(\"Transfer\", f)".repeat(n)
            );
            assert_eq!(inline(&src).len(), n, "on, {n} calls");
        }
        // A filter built from `.filters` within the cap is seen; past it,
        // the chain gives nothing.
        let filter = |n: usize| {
            format!(
                "import {{ Contract }} from \"ethers\";\nx.on(c.filters.Transfer(){}, f);\n",
                ".a()".repeat(n)
            )
        };
        assert_eq!(inline(&filter(40)).len(), 1);
        assert!(inline(&filter(200)).is_empty());
    }

    #[test]
    #[ignore = "heavy: run with cargo test --release -- --ignored"]
    fn chains_of_thirty_two_thousand_calls_are_read_in_linear_steps() {
        assert_linear(action_chain, 16_000);
        assert_linear(mixed_chain, 16_000);
    }

    #[test]
    fn a_cycle_of_aliases_is_unknown() {
        let names = names_of("type A = B;\ntype B = A;\ntype C = C | C;\n");
        for t in ["A", "B", "C"] {
            assert_eq!(
                names.type_kind(&reference(t), "getLogs"),
                super::Kind::Unknown,
                "{t}"
            );
        }
        let src = "import { Contract } from \"ethers\";\ntype A = B;\ntype B = A;\n\
                   function f(x: A) {\n x.on(\"Transfer\", g);\n x.getLogs();\n }\n";
        let lines: Vec<u32> = inline(src).into_iter().map(|(l, _)| l).collect();
        assert_eq!(
            lines,
            [6],
            "an unknown receiver: getLogs fires, on does not"
        );
    }

    #[test]
    fn one_query_visits_a_bounded_number_of_nodes() {
        // A single union wider than the budget: the query gives up, and the
        // walk stops at the budget.
        let members = vec!["Address"; 400].join(" | ");
        let src = format!(
            "import type {{ Address, PublicClient }} from \"viem\";\n\
             type Wide = {members} | PublicClient;\n"
        );
        let names = names_of(&src);
        assert_eq!(
            names.type_kind(&reference("Wide"), "getLogs"),
            super::Kind::GaveUp
        );
        assert!(names.steps.get() <= super::STEP_LIMIT + 1);
        // Names bound many times to the same name are judged once.
        let mut chain = String::from("import { http } from \"viem\";\nlet n0 = 1;\n");
        for i in 1..40 {
            for _ in 0..8 {
                chain.push_str(&format!("n{i} = n{};\n", i - 1));
            }
        }
        let names = names_of(&chain);
        assert_eq!(names.name_kind("n39", "getLogs", false), super::Kind::Other);
        assert!(names.steps.get() <= 2 * 40, "{} steps", names.steps.get());
    }

    #[test]
    fn get_contract_through_a_runtime_environment_parameter_is_the_library_s_own() {
        let head = "import { Contract } from \"ethers\";\n\
                    import type { HardhatRuntimeEnvironment } from \"hardhat/types\";\n";
        let loud = [
            "export default async function (hre: HardhatRuntimeEnvironment) {\n\
             const c = await hre.ethers.getContractAt(\"T\", a);\nc.on(\"Transfer\", cb);\n}\n",
            "export async function run(env: HardhatRuntimeEnvironment) {\n\
             const c = await env.ethers.getContractAt(\"T\", a);\nc.on(\"Transfer\", cb);\n}\n",
            "task(\"t\").setAction(async (args, hre) => {\n\
             const c = await hre.viem.getContractAt(\"T\", a);\nc.on(\"Transfer\", cb);\n});\n",
            "task(\"t\").setAction(async (args, hre) => {\n\
             const c = await hre.ethers.getContract(\"T\");\nc.on(\"Transfer\", cb);\n});\n",
        ];
        for body in loud {
            assert_eq!(inline(&format!("{head}{body}")).len(), 1, "{body}");
        }
        let quiet = [
            "export async function run(hub) {\n\
             const c = await hub.ethers.getContractAt(\"T\", a);\nc.on(\"Transfer\", cb);\n}\n",
            "class Registry { getContract(n: string) { return n; } }\n\
             const reg = new Registry();\nconst c = reg.getContract(\"x\");\nc.on(\"Transfer\", f);\n",
        ];
        for body in quiet {
            assert!(inline(&format!("{head}{body}")).is_empty(), "{body}");
        }
    }

    #[test]
    fn hre_bound_to_a_value_of_the_file_is_not_the_runtime_environment() {
        let quiet = [
            "const hre = { ethers: { getContractAt(n) {} } };\n\
             const c = hre.ethers.getContractAt(\"x\");\nc.on(\"Transfer\", f);\n",
            "const hre = function () { return { ethers }; };\n\
             const c = hre.ethers.getContractAt(\"x\");\nc.on(\"Transfer\", f);\n",
            "class Hub { ethers = { getContractAt(n: string) { return n; } }; }\n\
             const hre = new Hub();\n\
             const c = hre.ethers.getContractAt(\"x\");\nc.on(\"Transfer\", f);\n",
        ];
        for src in quiet {
            assert!(inline(src).is_empty(), "{src}");
        }
        let loud = [
            "export async function run(hre) {\n\
             const c = await hre.ethers.getContractAt(\"T\", a);\nc.on(\"Transfer\", f);\n}\n",
            "import hre from \"hardhat\";\n\
             const c = await hre.ethers.getContractAt(\"T\", a);\nc.on(\"Transfer\", f);\n",
        ];
        for src in loud {
            assert_eq!(inline(src).len(), 1, "{src}");
        }
        // The judgement is per name across the file: a fake `hre` anywhere
        // silences a real one elsewhere, erring to silence.
        let both = "task(\"t\").setAction(async (_a, hre) => {\n\
                    const c = await hre.ethers.getContractAt(\"T\", a);\nc.on(\"Transfer\", f);\n});\n\
                    function mock() { const hre = { ethers: {} }; return hre; }\n";
        assert!(inline(both).is_empty(), "{both}");
    }

    #[test]
    fn a_member_of_a_namespace_import_is_judged_by_the_member() {
        let chain = "import { createPublicClient, http } from \"viem\";\n\
                     export const publicClient = createPublicClient({ transport: http() });\n\
                     export async function getLogs() { return []; }\n";
        let src = "import { parseEther } from \"viem\";\nimport * as chain from \"./chain\";\n\
                   chain.publicClient.getLogs({});\nchain.getLogs(1n);\n";
        assert_eq!(with_neighbours(src, &[("chain.ts", chain)]), [3]);
        let required =
            "import { parseEther } from \"viem\";\nconst chain = require(\"./chain\");\n\
                        chain.publicClient.getLogs({});\nchain.getLogs(1n);\n";
        assert_eq!(with_neighbours(required, &[("chain.ts", chain)]), [3]);
        // A neighbour that takes no value from a library hands out none.
        let plain = "export const publicClient = console;\nexport function getLogs() {}\n";
        assert!(with_neighbours(src, &[("chain.ts", plain)]).is_empty());
        // A neighbour that defines the called name itself.
        let own = format!("{chain}export class Reader {{ getLogs() {{}} }}\n");
        assert!(with_neighbours(src, &[("chain.ts", &own)]).is_empty());
    }

    #[test]
    fn hardhat_s_ethers_namespace_types_are_judged_by_the_ethers_list() {
        let head = "import { ethers } from \"hardhat\";\n";
        for ty in [
            "Contract",
            "Signer",
            "Wallet",
            "JsonRpcProvider",
            "BaseContract",
        ] {
            let src = format!("{head}function f(c: ethers.{ty}) {{ c.on(\"Transfer\", cb); }}\n");
            assert_eq!(inline(&src).len(), 1, "{ty}");
        }
        for ty in ["Interface", "Log"] {
            let src = format!("{head}function f(c: ethers.{ty}) {{ c.on(\"Transfer\", cb); }}\n");
            assert!(inline(&src).is_empty(), "{ty}");
        }
    }

    #[test]
    fn a_named_import_follows_the_imported_name_not_the_module_s_exports() {
        let chain = "import { createPublicClient, http } from \"viem\";\n\
                     export const publicClient = createPublicClient({ transport: http() });\n\
                     export async function getLogs() { return []; }\n";
        let named = "import { parseEther } from \"viem\";\n\
                     import { publicClient } from \"./chain\";\npublicClient.getLogs({});\n";
        assert_eq!(with_neighbours(named, &[("chain.ts", chain)]), [3]);
        for whole in [
            "import * as chain from \"./chain\";\n",
            "import chain from \"./chain\";\n",
            "const chain = require(\"./chain\");\n",
        ] {
            let src =
                format!("import {{ parseEther }} from \"viem\";\n{whole}chain.getLogs(1n);\n");
            assert!(
                with_neighbours(&src, &[("chain.ts", chain)]).is_empty(),
                "{whole}"
            );
        }
    }

    #[test]
    fn a_client_initialiser_decides_over_the_annotation() {
        let src = "import { ethers } from \"hardhat\";\n\
                   import type { Token } from \"../typechain-types\";\n\
                   const t: Token = await ethers.getContractAt(\"Token\", addr);\n\
                   t.on(\"Transfer\", cb);\nt.queryFilter(\"Transfer\");\n";
        let typechain = [(
            "../typechain-types/index.ts",
            "import type { BaseContract } from \"ethers\";\nexport type Token = BaseContract;\n",
        )];
        assert_eq!(with_neighbours(src, &typechain), [4, 5]);
        assert_eq!(with_neighbours(src, &[]), [4, 5]);
        // An initialiser that is not a client leaves the annotation to decide.
        let local = "import { Contract } from \"ethers\";\nclass Box {}\n\
                     const b: Box = make();\nb.on(\"Transfer\", cb);\nb.queryFilter(\"Transfer\");\n";
        assert!(inline(local).is_empty());
    }

    #[test]
    fn get_contract_counts_only_as_the_library_s_own() {
        let head = "import { Contract, type Signer } from \"ethers\";\n";
        let quiet = [
            "class Registry { getContract(n: string) { return n; } }\n\
             const reg = new Registry();\nconst c = reg.getContract(\"x\");\nc.on(\"Transfer\", f);\n",
            "function getContractAt(n: string) { return n; }\n\
             const c = getContractAt(\"x\");\nc.on(\"Transfer\", f);\n",
            "const c = getContract({ address });\nc.on(\"Transfer\", f);\n",
            "const c = registry.getContractAt(\"x\");\nc.on(\"Transfer\", f);\n",
        ];
        for body in quiet {
            assert!(inline(&format!("{head}{body}")).is_empty(), "{body}");
        }
        let loud = [
            "import { getContract } from \"viem\";\n\
             const c = getContract({ address, abi, client });\nc.on(\"Transfer\", f);\n",
            "import { ethers } from \"hardhat\";\n\
             const c = await ethers.getContractAt(\"T\", a);\nc.on(\"Transfer\", f);\n",
            "const c = await hre.ethers.getContractAt(\"T\", a);\nc.on(\"Transfer\", f);\n",
            "const c = await hre.viem.getContractAt(\"T\", a);\nc.on(\"Transfer\", f);\n",
            "import hre from \"hardhat\";\n\
             const c = await hre.ethers.getContractAt(\"T\", a);\nc.on(\"Transfer\", f);\n",
            "function g(s: Signer) { const c = s.getContractAt(\"T\", a); c.on(\"Transfer\", f); }\n",
        ];
        for body in loud {
            assert_eq!(inline(&format!("{head}{body}")).len(), 1, "{body}");
        }
    }

    #[test]
    fn a_member_of_a_typed_root_follows_the_declared_type() {
        let loud = [
            "import type { PublicClient } from \"viem\";\n\
             interface Deps { client: PublicClient }\n\
             function f(deps: Deps) { deps.client.getLogs({}); }\n",
            "import type { PublicClient } from \"viem\";\n\
             type Deps = { client: PublicClient };\n\
             function f(deps: Deps) { deps.client.getLogs({}); }\n",
            "import type { PublicClient } from \"viem\";\n\
             function f(deps: { client: PublicClient }) { deps.client.getLogs({}); }\n",
            "import type { PublicClient } from \"viem\";\n\
             interface Deps { client: PublicClient }\n\
             class A { deps: Deps; run() { this.deps.client.getLogs({}); } }\n",
            "import { Contract } from \"ethers\";\n\
             interface Deps { token: Contract }\n\
             function f(deps: Deps) { deps.token.on(\"Transfer\", g); }\n",
            "import { parseEther } from \"viem\";\nimport { Alchemy } from \"alchemy-sdk\";\n\
             function f(alchemy: Alchemy) { alchemy.core.getLogs(); }\n",
        ];
        for src in loud {
            assert_eq!(inline(src).len(), 1, "{src}");
        }
        let quiet = [
            "import type { PublicClient } from \"viem\";\nclass Svc {}\n\
             interface Deps { svc: Svc }\nfunction f(deps: Deps) { deps.svc.getLogs(1); }\n",
            "import type { PublicClient } from \"viem\";\nclass Svc {}\n\
             class A { svc = new Svc(); run() { this.svc.getLogs(1); } }\n",
            "import { parseEther } from \"viem\";\nimport { Alchemy } from \"alchemy-sdk\";\n\
             const alchemy = new Alchemy();\nalchemy.core.getLogs();\n",
            "import { parseEther } from \"viem\";\nconst cfg = { inner: {} };\ncfg.inner.getLogs();\n",
        ];
        for src in quiet {
            assert!(inline(src).is_empty(), "{src}");
        }
        let src = "import { http } from \"viem\";\nimport type { Deps } from \"./types\";\n\
                   function f(deps: Deps) { deps.client.getLogs({}); }\n";
        let types = "import type { PublicClient } from \"viem\";\n\
                     export interface Deps { client: PublicClient }\n";
        assert_eq!(with_neighbours(src, &[("types.ts", types)]), [3]);
        assert_eq!(with_neighbours(src, &[]), [3]);
    }

    #[test]
    fn a_neighbour_s_exported_names_are_its_members() {
        let src = "import { parseEther } from \"viem\";\nimport * as chain from \"./chain\";\n\
                   chain.getLogs(1n, 2n);\n";
        for own in [
            "export async function getLogs(from: bigint, to: bigint) { return [from, to]; }\n",
            "export const getLogs = async (from: bigint) => [from];\n",
            "export class getLogs {}\n",
            "async function read(from: bigint) { return [from]; }\nexport { read as getLogs };\n",
        ] {
            let chain = format!("import {{ createPublicClient, http }} from \"viem\";\n{own}");
            assert!(
                with_neighbours(src, &[("chain.ts", &chain)]).is_empty(),
                "{own}"
            );
        }
        let other = "import { createPublicClient, http } from \"viem\";\n\
                     export async function read() { return []; }\n";
        assert_eq!(with_neighbours(src, &[("chain.ts", other)]), [3]);
    }

    #[test]
    fn an_import_through_a_barrel_is_unknown() {
        let src = "import { parseEther } from \"viem\";\nimport { client } from \"./lib\";\n\
                   client.getLogs({});\nclient.request({ method: \"eth_getLogs\" });\n\
                   client.call({ to, stateOverride: [] });\n";
        for barrel in [
            "export { client } from \"./client\";\n",
            "export * from \"./client\";\n",
        ] {
            assert_eq!(
                with_neighbours(src, &[("lib/index.ts", barrel)]),
                [3, 4, 5],
                "{barrel}"
            );
        }
        let types_only = "export type { Deps } from \"./types\";\n";
        assert!(with_neighbours(src, &[("lib/index.ts", types_only)]).is_empty());
        let events = "import { Contract } from \"ethers\";\nimport { token } from \"./lib\";\n\
                      token.on(\"Transfer\", f);\n";
        let barrel = [("lib/index.ts", "export * from \"./token\";\n")];
        assert!(with_neighbours(events, &barrel).is_empty());
    }

    #[test]
    fn an_import_through_a_path_alias_is_unknown() {
        for source in [
            "@/lib/viem",
            "~/lib/viem",
            "~~/lib/viem",
            "#lib/viem",
            "src/lib/viem",
        ] {
            let src = format!(
                "import {{ parseEther }} from \"viem\";\n\
                 import {{ publicClient }} from \"{source}\";\npublicClient.getLogs({{}});\n"
            );
            let lines: Vec<u32> = inline(&src).into_iter().map(|(l, _)| l).collect();
            assert_eq!(lines, [3], "{source}");
            let own = format!("{src}const api = {{ getLogs() {{}} }};\n");
            assert!(inline(&own).is_empty(), "{source}");
        }
        let package = "import { parseEther } from \"viem\";\n\
                       import { publicClient } from \"@scope/lib\";\npublicClient.getLogs({});\n";
        assert!(inline(package).is_empty());
    }

    #[test]
    fn the_function_form_sees_dynamic_imports_and_import_equals() {
        let dynamic = "const { getLogs } = await import(\"viem/actions\");\ngetLogs(c, {});\n";
        assert_eq!(inline(dynamic).len(), 1);
        let equals = "import a = require(\"viem/actions\");\na.getLogs(c, {});\n";
        assert_eq!(inline(equals).len(), 1);
    }

    #[test]
    fn viem_names_need_viem_and_ethers_names_need_ethers() {
        assert!(inline("import { ethers } from \"ethers\";\nc.createEventFilter();\n").is_empty());
        assert!(
            inline("import { http } from \"viem\";\nc.queryFilter(\"Transfer\");\n").is_empty()
        );
        assert_eq!(
            inline("import { ethers } from \"hardhat\";\nethers.provider.getLogs({});\n").len(),
            1
        );
        assert_eq!(
            inline("const { getLogs } = require(\"viem/actions\");\ngetLogs(client, {});\n").len(),
            1
        );
    }

    #[test]
    fn a_viem_function_that_the_file_rebinds_is_not_viem_s() {
        let src = "import { getLogs } from \"viem/actions\";\n\
                   function f(getLogs) { return getLogs(client, {}); }\n";
        assert!(inline(src).is_empty());
    }

    #[test]
    fn an_action_served_only_by_a_local_node_is_not_flagged() {
        let src = "import { http } from \"viem\";\nawait testClient.mine({ blocks: 1 });\n";
        assert!(inline(src).is_empty());
    }

    #[test]
    fn a_block_override_on_estimate_gas_is_not_flagged() {
        let src = "import { http } from \"viem\";\n\
                   c.estimateGas({ blockOverrides: {} });\n\
                   c.estimateGas({ stateOverride: [] });\n";
        let found = inline(src);
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!(found[0].0, 3);
        assert_eq!(
            found[0].1,
            "stateOverride is passed to estimateGas, and Quant's documentation says that \
             eth_estimateGas accepts no state override; this tool could not tell what the \
             receiver of the call is."
        );
    }

    #[test]
    fn the_switch_turns_the_rules_off() {
        let path = fixture("ts-unlisted-action/flagged.ts");
        let src = std::fs::read_to_string(&path).unwrap();
        let signal = file_signal(&path, &src, &|_| None);
        assert!(scan_script(&path, &src, &signal, &|_| false).is_empty());
    }

    /// Line, rule, severity and whether the message says the receiver could
    /// not be placed, for each finding of the rules of this module in `src`.
    fn graded(src: &str) -> Vec<(u32, &'static str, Severity, bool)> {
        let path = Path::new("a.ts");
        let signal = file_signal(path, src, &|_| None);
        let mut out: Vec<_> = scan_script(path, src, &signal, &|id| MINE.contains(&id))
            .into_iter()
            .map(|f| {
                let unplaced = f
                    .message
                    .ends_with("; this tool could not tell what the receiver of the call is.");
                (f.start.line, f.rule, f.severity, unplaced)
            })
            .collect();
        out.sort();
        out
    }

    #[test]
    fn a_receiver_that_cannot_be_placed_gives_a_warning_that_says_so() {
        use Severity::{Error, Warning};
        let src = "import { createPublicClient, http } from \"viem\";\n\
                   import { getLogs, call } from \"viem/actions\";\n\
                   import { store } from \"@/lib/store\";\n\
                   const c = createPublicClient({ transport: http() });\n\
                   c.getLogs({});\n\
                   getLogs(c, {});\n\
                   function f(s) { s.getLogs({}); }\n\
                   for (const s of [store]) s.getLogs({});\n\
                   store.request({ method: \"eth_getLogs\" });\n\
                   store.call({ stateOverride: [] });\n\
                   c.request({ method: \"eth_newFilter\" });\n\
                   c.call({ stateOverride: [] });\n\
                   call(store, { stateOverride: [] });\n";
        assert_eq!(
            graded(src),
            [
                (5, "ts/unlisted-action", Error, false),
                (6, "ts/unlisted-action", Error, false),
                (7, "ts/unlisted-action", Warning, true),
                (8, "ts/unlisted-action", Warning, true),
                (9, "ts/unlisted-method", Warning, true),
                (10, "ts/override", Warning, true),
                (11, "ts/unlisted-method", Error, false),
                (12, "ts/override", Error, false),
                (13, "ts/override", Error, false),
            ]
        );
    }

    #[test]
    fn ethers_events_on_a_receiver_that_cannot_be_placed_give_a_warning() {
        use Severity::{Error, Warning};
        let src = "import { Contract } from \"ethers\";\n\
                   const c = new Contract(a, abi, p);\n\
                   c.on(\"Transfer\", f);\n\
                   x.on(c.filters.Transfer(), f);\n\
                   c.once(c.filters.Approval(), f);\n\
                   function g(e) { e.queryFilter(\"Transfer\"); }\n";
        assert_eq!(
            graded(src),
            [
                (3, "ts/unlisted-action", Error, false),
                (4, "ts/unlisted-action", Warning, true),
                (5, "ts/unlisted-action", Error, false),
                (6, "ts/unlisted-action", Warning, true),
            ]
        );
    }

    #[test]
    fn a_filter_given_to_a_receiver_shown_to_be_something_else_is_not_flagged() {
        use Severity::{Error, Warning};
        let head = "import { Contract } from \"ethers\";\nconst token = new Contract(a, abi, p);\n";
        for body in [
            "const bus = new EventEmitter();\nbus.on(token.filters.Transfer(), f);\n",
            "class Bus { on(e, f) {} }\nconst bus = new Bus();\nbus.on(token.filters.Transfer(), f);\n",
        ] {
            let src = format!("{head}{body}");
            assert!(graded(&src).is_empty(), "{body}: {:?}", graded(&src));
        }
        let unplaced = format!("{head}function g(c) {{ c.on(c.filters.Transfer(), f); }}\n");
        assert_eq!(
            graded(&unplaced),
            [(3, "ts/unlisted-action", Warning, true)]
        );
        let client = format!("{head}token.on(token.filters.Transfer(), f);\n");
        assert_eq!(graded(&client), [(3, "ts/unlisted-action", Error, false)]);
    }

    // ts/unlisted-method

    #[test]
    fn raw_methods_outside_the_list_are_flagged() {
        let found = scan("ts-unlisted-method/flagged.ts");
        assert_eq!(
            summary(&found),
            // Line 11 calls a `request` taken out of the client, which the
            // tool cannot place.
            errors_but("ts/unlisted-method", &[9, 10, 11, 12, 13], &[11]),
            "{found:#?}"
        );
        assert_eq!(
            found[0].message,
            "eth_getLogs is not among the methods that Quant's documentation lists as served."
        );
        assert!(found.iter().all(|f| !f.instead.is_empty()));
    }

    #[test]
    fn look_alikes_of_raw_methods_are_not_flagged() {
        for file in ["clean.ts", "clean-receivers.ts"] {
            let found = scan(&format!("ts-unlisted-method/{file}"));
            assert!(found.is_empty(), "{file}: {found:#?}");
        }
    }

    #[test]
    fn a_raw_method_that_node_signing_owns_gives_its_finding_only() {
        let head = "import { createPublicClient, http } from \"viem\";\n\
                    const c = createPublicClient({ transport: http(u) });\n";
        for m in [
            "eth_sendTransaction",
            "eth_sign",
            "eth_signTransaction",
            "eth_signTypedData_v4",
            "personal_sign",
            "eth_accounts",
            "eth_requestAccounts",
            "wallet_switchEthereumChain",
        ] {
            assert!(crate::ts::signing::is_node_signing_method(m), "{m}");
            // Over HTTP node signing speaks of it; on an unknown receiver
            // neither rule does.
            let src = format!(
                "{head}await c.request({{ method: \"{m}\" }});\n\
                 function g(x) {{ return x.request({{ method: \"{m}\" }}); }}\n"
            );
            let path = Path::new("a.ts");
            let signal = file_signal(path, &src, &|_| None);
            let out: Vec<(&str, u32)> = scan_script(path, &src, &signal, &|_| true)
                .into_iter()
                .map(|f| (f.rule, f.start.line))
                .collect();
            assert_eq!(out, [("ts/node-signing", 3)], "{m}");
        }
    }

    #[test]
    fn names_that_multicall_and_filtered_read_own_are_no_unlisted_actions() {
        let owned = crate::ts::signing::FILTERED_READS
            .iter()
            .chain(crate::ts::signing::ETHERS_FILTERED_READS.iter())
            .chain(["multicall"].iter());
        for name in owned {
            assert!(super::viem_action(name).is_none(), "{name}");
            assert!(super::ethers_call(name).is_none(), "{name}");
        }
    }

    // ts/override

    #[test]
    fn documented_overrides_are_flagged() {
        let found = scan("ts-override/flagged.ts");
        assert_eq!(
            summary(&found),
            errors("ts/override", &[8, 9, 10, 11, 12, 13]),
            "{found:#?}"
        );
        assert!(
            found[0].message.contains("eth_call"),
            "{}",
            found[0].message
        );
        assert!(found[2].message.contains("eth_estimateGas"));
    }

    #[test]
    fn look_alikes_of_overrides_are_not_flagged() {
        for file in ["clean.ts", "clean-receivers.ts"] {
            let found = scan(&format!("ts-override/{file}"));
            assert!(found.is_empty(), "{file}: {found:#?}");
        }
    }
}
