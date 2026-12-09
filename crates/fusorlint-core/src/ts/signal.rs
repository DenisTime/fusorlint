//! What a script imports, and where its clients and providers come from.
//!
//! Precision comes before coverage: when the code does not say plainly which
//! library it uses or where a client was built, the answer is "no signal" or
//! [`Origin::Unknown`], never a guess.

use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Argument, AssignmentExpression, AssignmentOperator, AssignmentTarget,
    AssignmentTargetPropertyIdentifier, BindingIdentifier, BindingPattern, CallExpression,
    Declaration, ExportAllDeclaration, ExportNamedDeclaration, Expression, ForInStatement,
    ForOfStatement, ForStatementLeft, ImportDeclaration, ImportDeclarationSpecifier,
    ImportExpression, MethodDefinition, ObjectProperty, ObjectPropertyKind, Program,
    PropertyDefinition, PropertyKey, SimpleAssignmentTarget, StaticMemberExpression,
    TSImportEqualsDeclaration, TSInterfaceDeclaration, TSModuleReference, TSType,
    TSTypeAliasDeclaration, VariableDeclarator,
};
use oxc_ast_visit::{walk, Visit};
use oxc_parser::Parser;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

/// Which libraries a file uses, directly or through a relative import one
/// step away.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Signal {
    pub viem: bool,
    pub ethers: bool,
    pub hardhat: bool,
    pub fusorkit: bool,
    /// What each relative import one step away says, for the imports whose
    /// file could be read.
    pub neighbours: Vec<Neighbour>,
}

/// A file named by a relative import, one step away.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Neighbour {
    /// The import source as written, for example `./client`.
    pub source: String,
    /// Whether the file imports a value (not only types) from viem, ethers
    /// or Hardhat, or reaches Hardhat through `hre`.
    pub library_values: bool,
    /// The names the file defines as class methods, class fields or keys
    /// of object literals.
    pub members: BTreeSet<String>,
    /// Whether the file re-exports from a relative module
    /// (`export ... from "./x"`), whose names this front end does not read.
    pub reexports: bool,
    /// The names of the functions, classes and variables the file exports.
    pub exports: BTreeSet<String>,
}

impl Signal {
    fn merge(&mut self, other: Signal) {
        self.viem |= other.viem;
        self.ethers |= other.ethers;
        self.hardhat |= other.hardhat;
        self.fusorkit |= other.fusorkit;
    }
}

/// Works out the signal of a file: the libraries it imports (`viem`,
/// `viem/*`, `ethers`, `ethers/*`, `@ethersproject/*`, `fusorkit`,
/// `fusorkit/*`), Hardhat (`import { ethers } from "hardhat"`, `hre.ethers`,
/// `hre.viem`), and the direct imports of the files its relative imports name,
/// one step away and no further.
///
/// `read` returns the text of another file, or `None`; it is asked only for
/// the files that the relative imports of this one may name, so tests need no
/// disk. A file the parser gives up on has no signal.
///
/// The paths passed to `read` are the file's folder joined with the import
/// as written, so `../../x` may climb above the scanned root. Keeping `read`
/// inside the root (and refusing links that lead out of it) is the caller's
/// job.
pub fn file_signal(path: &Path, src: &str, read: &dyn Fn(&Path) -> Option<String>) -> Signal {
    let Some(direct) = direct_of(path, src) else {
        return Signal::default();
    };
    let mut signal = direct.signal;
    let dir = path.parent().unwrap_or(Path::new(""));
    let mut seen = HashSet::new();
    for spec in &direct.relative {
        if !seen.insert(spec.as_str()) {
            continue;
        }
        for candidate in candidates(dir, spec) {
            if let Some(text) = read(&candidate) {
                if let Some(next) = direct_of(&candidate, &text) {
                    signal.neighbours.push(Neighbour {
                        source: spec.clone(),
                        library_values: next.library_values,
                        members: next.members,
                        reexports: next.reexports,
                        exports: next.exports,
                    });
                    signal.merge(next.signal);
                }
                break;
            }
        }
    }
    signal
}

fn direct_of(path: &Path, src: &str) -> Option<Direct> {
    let alloc = Allocator::default();
    let ret = Parser::new(&alloc, src, super::source_type(path)).parse();
    if ret.panicked {
        return None;
    }
    let mut d = Direct::default();
    d.visit_program(&ret.program);
    if d.signal.hardhat {
        for name in std::mem::take(&mut d.connected) {
            d.through_hardhat(&name);
        }
    }
    Some(d)
}

const SCRIPT_EXTS: [&str; 8] = ["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"];
const TRY_EXTS: [&str; 8] = [".ts", ".tsx", ".js", ".mjs", ".mts", ".cts", ".jsx", ".cjs"];
const TRY_INDEX: [&str; 4] = ["index.ts", "index.tsx", "index.js", "index.mjs"];

pub(crate) fn is_relative(spec: &str) -> bool {
    spec == "." || spec == ".." || spec.starts_with("./") || spec.starts_with("../")
}

/// The files a relative import may name, in the order they are tried.
fn candidates(dir: &Path, spec: &str) -> Vec<PathBuf> {
    let base = dir.join(spec);
    let mut out = Vec::new();
    // `.`, `..`, `./lib/`, `./lib/.`: a folder, so only its index files. The
    // last segment is read from the text, since `Path` drops a trailing `.`.
    let last = spec.rsplit('/').next().unwrap_or("");
    if matches!(last, "" | "." | "..") {
        out.extend(TRY_INDEX.iter().map(|i| base.join(i)));
        return out;
    }
    if let Some(ext) = base.extension().and_then(|e| e.to_str()) {
        if SCRIPT_EXTS.contains(&ext) {
            out.push(base.clone());
            // TypeScript sources import `./x.js` for the file `./x.ts`.
            let swapped = match ext {
                "js" => Some("ts"),
                "jsx" => Some("tsx"),
                "mjs" => Some("mts"),
                "cjs" => Some("cts"),
                _ => None,
            };
            out.extend(swapped.map(|s| base.with_extension(s)));
            return out;
        }
    }
    for ext in TRY_EXTS {
        let mut s = base.clone().into_os_string();
        s.push(ext);
        out.push(PathBuf::from(s));
    }
    out.extend(TRY_INDEX.iter().map(|i| base.join(i)));
    out
}

/// A library, or a part of one, that an import source names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Library {
    /// `viem` or `viem/actions`, whose names are actions.
    ViemActions,
    /// Any other module of viem.
    Viem,
    /// `ethers`, its modules, and `@ethersproject/*`.
    Ethers,
    /// `hardhat` itself.
    Hardhat,
    /// A module below `hardhat` or a Hardhat plugin: read for its client
    /// types only.
    HardhatModule,
    /// `wagmi` and `@wagmi/core`, and their modules.
    Wagmi,
    Fusorkit,
}

/// How an entry of [`LIBRARIES`] matches an import source.
#[derive(Debug, Clone, Copy)]
enum Match {
    /// The name itself.
    Exact,
    /// The name, or a module below it (`name/...`).
    Package,
    /// Any source that starts with the text.
    Prefix,
}

/// The import sources that name a library; the first entry that matches
/// decides. Every question about an import source asks [`library_of`].
const LIBRARIES: [(&str, Match, Library); 11] = [
    ("viem", Match::Exact, Library::ViemActions),
    ("viem/actions", Match::Exact, Library::ViemActions),
    ("viem", Match::Package, Library::Viem),
    ("ethers", Match::Package, Library::Ethers),
    ("@ethersproject/", Match::Prefix, Library::Ethers),
    ("hardhat", Match::Exact, Library::Hardhat),
    ("hardhat", Match::Package, Library::HardhatModule),
    (
        "@nomicfoundation/hardhat-",
        Match::Prefix,
        Library::HardhatModule,
    ),
    ("wagmi", Match::Package, Library::Wagmi),
    ("@wagmi/core", Match::Package, Library::Wagmi),
    ("fusorkit", Match::Package, Library::Fusorkit),
];

/// The library an import source names, if any.
pub(crate) fn library_of(spec: &str) -> Option<Library> {
    LIBRARIES
        .iter()
        .find(|(name, how, _)| match how {
            Match::Exact => spec == *name,
            Match::Package => {
                spec == *name || spec.strip_prefix(name).is_some_and(|r| r.starts_with('/'))
            }
            Match::Prefix => spec.starts_with(name),
        })
        .map(|&(_, _, library)| library)
}

/// The names that wagmi and `@wagmi/core` take from viem and hand on: a
/// name of these imported from wagmi counts as viem's own.
const VIEM_NAMES_OF_WAGMI: [&str; 5] = [
    "http",
    "webSocket",
    "fallback",
    "createConfig",
    "createClient",
];

/// What one file says by itself: its signal and its relative imports.
#[derive(Default)]
struct Direct {
    signal: Signal,
    relative: Vec<String>,
    /// Names taken from `network.connect()`, which count once the file is
    /// known to import from "hardhat".
    connected: Vec<String>,
    /// Whether the file takes a value, not only types, from viem, ethers or
    /// Hardhat.
    library_values: bool,
    /// Class methods, class fields and object-literal keys the file defines.
    members: BTreeSet<String>,
    /// The names of the functions, classes and variables the file exports.
    exports: BTreeSet<String>,
    /// Whether the file re-exports from a relative module.
    reexports: bool,
}

impl Direct {
    fn module(&mut self, spec: &str) {
        match library_of(spec) {
            Some(Library::Viem | Library::ViemActions) => self.signal.viem = true,
            Some(Library::Ethers) => self.signal.ethers = true,
            Some(Library::Hardhat) => self.signal.hardhat = true,
            Some(Library::Fusorkit) => self.signal.fusorkit = true,
            Some(Library::HardhatModule | Library::Wagmi) => {}
            None if is_relative(spec) => self.relative.push(spec.to_string()),
            None => {}
        }
    }

    /// A value taken from `spec`.
    fn value_from(&mut self, spec: &str) {
        if supplies_names(spec) {
            self.library_values = true;
        }
    }

    fn member(&mut self, key: &PropertyKey<'_>, computed: bool) {
        if let Some(name) = key.static_name().filter(|_| !computed) {
            self.members.insert(name.to_string());
        }
    }

    /// `viem` or `ethers` reached through Hardhat.
    fn through_hardhat(&mut self, name: &str) {
        if matches!(name, "viem" | "ethers") {
            self.library_values = true;
        }
        match name {
            "viem" => {
                self.signal.hardhat = true;
                self.signal.viem = true;
            }
            "ethers" => {
                self.signal.hardhat = true;
                self.signal.ethers = true;
            }
            _ => {}
        }
    }
}

fn is_ident(e: &Expression<'_>, name: &str) -> bool {
    matches!(strip(e), Expression::Identifier(i) if i.name == name)
}

/// `hre.<name>`.
fn is_hre_member(e: &Expression<'_>, name: &str) -> bool {
    matches!(strip(e), Expression::StaticMemberExpression(m)
        if m.property.name == name && is_ident(&m.object, "hre"))
}

impl<'a> Visit<'a> for Direct {
    fn visit_import_declaration(&mut self, it: &ImportDeclaration<'a>) {
        self.module(&it.source.value);
        let values = !it.import_kind.is_type()
            && it.specifiers.as_ref().is_none_or(|specs| {
                specs.is_empty()
                    || specs.iter().any(|s| match s {
                        ImportDeclarationSpecifier::ImportSpecifier(s) => !s.import_kind.is_type(),
                        _ => true,
                    })
            });
        if values {
            self.value_from(&it.source.value);
        }
        if library_of(&it.source.value) == Some(Library::Hardhat) {
            for spec in it.specifiers.iter().flatten() {
                if let ImportDeclarationSpecifier::ImportSpecifier(s) = spec {
                    self.through_hardhat(&s.imported.name());
                }
            }
        }
        walk::walk_import_declaration(self, it);
    }

    fn visit_export_named_declaration(&mut self, it: &ExportNamedDeclaration<'a>) {
        if let Some(source) = &it.source {
            self.module(&source.value);
            if !it.export_kind.is_type() {
                self.value_from(&source.value);
                self.reexports |= is_relative(&source.value);
            }
        } else {
            for s in &it.specifiers {
                self.exports.insert(s.exported.name().to_string());
            }
        }
        match &it.declaration {
            Some(Declaration::FunctionDeclaration(f)) => {
                if let Some(id) = &f.id {
                    self.exports.insert(id.name.to_string());
                }
            }
            Some(Declaration::ClassDeclaration(c)) => {
                if let Some(id) = &c.id {
                    self.exports.insert(id.name.to_string());
                }
            }
            Some(Declaration::VariableDeclaration(v)) => {
                for d in &v.declarations {
                    for id in d.id.get_binding_identifiers() {
                        self.exports.insert(id.name.to_string());
                    }
                }
            }
            _ => {}
        }
        walk::walk_export_named_declaration(self, it);
    }

    fn visit_export_all_declaration(&mut self, it: &ExportAllDeclaration<'a>) {
        self.module(&it.source.value);
        if !it.export_kind.is_type() {
            self.value_from(&it.source.value);
            self.reexports |= is_relative(&it.source.value);
        }
        walk::walk_export_all_declaration(self, it);
    }

    fn visit_ts_import_equals_declaration(&mut self, it: &TSImportEqualsDeclaration<'a>) {
        if let TSModuleReference::ExternalModuleReference(r) = &it.module_reference {
            self.module(&r.expression.value);
            if !it.import_kind.is_type() {
                self.value_from(&r.expression.value);
            }
        }
        walk::walk_ts_import_equals_declaration(self, it);
    }

    fn visit_import_expression(&mut self, it: &ImportExpression<'a>) {
        if let Expression::StringLiteral(s) = &it.source {
            self.module(&s.value);
            self.value_from(&s.value);
        }
        walk::walk_import_expression(self, it);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        if let Some(s) = it.common_js_require() {
            self.module(&s.value);
            self.value_from(&s.value);
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_method_definition(&mut self, it: &MethodDefinition<'a>) {
        self.member(&it.key, it.computed);
        walk::walk_method_definition(self, it);
    }

    fn visit_property_definition(&mut self, it: &PropertyDefinition<'a>) {
        self.member(&it.key, it.computed);
        walk::walk_property_definition(self, it);
    }

    fn visit_object_property(&mut self, it: &ObjectProperty<'a>) {
        self.member(&it.key, it.computed);
        walk::walk_object_property(self, it);
    }

    fn visit_static_member_expression(&mut self, it: &StaticMemberExpression<'a>) {
        if is_ident(&it.object, "hre") {
            self.through_hardhat(&it.property.name);
        }
        walk::walk_static_member_expression(self, it);
    }

    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        // Hardhat 3: `const { viem } = await hre.network.connect()`.
        if let (BindingPattern::ObjectPattern(pattern), Some(init)) = (&it.id, &it.init) {
            if let Expression::CallExpression(call) = strip(init) {
                if let Expression::StaticMemberExpression(m) = strip(&call.callee) {
                    let names = || {
                        pattern
                            .properties
                            .iter()
                            .filter_map(|p| p.key.static_name().map(|n| n.to_string()))
                    };
                    if m.property.name == "connect" && is_hre_member(&m.object, "network") {
                        for name in names() {
                            self.through_hardhat(&name);
                        }
                    } else if m.property.name == "connect" && is_ident(&m.object, "network") {
                        // Counts only if the file imports from "hardhat".
                        self.connected.extend(names());
                    }
                }
            }
        }
        walk::walk_variable_declarator(self, it);
    }
}

/// The entry of `key`, made empty if it is not there yet. The key is copied
/// only when it is new, so counting a name met many times costs no
/// allocation.
pub(crate) fn slot<'m, V: Default>(map: &'m mut HashMap<String, V>, key: &str) -> &'m mut V {
    if !map.contains_key(key) {
        map.insert(key.to_string(), V::default());
    }
    map.get_mut(key).expect("the entry was just made")
}

/// An expression without parentheses, type assertions and `await`.
pub(crate) fn strip<'e, 'a>(e: &'e Expression<'a>) -> &'e Expression<'a> {
    let mut e = e.get_inner_expression();
    while let Expression::AwaitExpression(a) = e {
        e = a.argument.get_inner_expression();
    }
    e
}

/// Where a client or provider in a file was built.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Origin {
    /// From an HTTP transport: `http(...)`, `JsonRpcProvider`.
    Http,
    /// From a wallet in the browser: `custom(...)`, `BrowserProvider`, `Web3Provider`.
    Wallet,
    /// Handed out by Hardhat: `hre.ethers.provider`, `hre.viem.getPublicClient()`.
    Hardhat,
    /// Received from elsewhere, bound more than once, or not recognised.
    Unknown,
    /// From an HTTP transport whose URL is written out as a literal naming
    /// a node on this machine: `http("http://127.0.0.1:8545")`,
    /// `new JsonRpcProvider("http://localhost:8545")`.
    Local,
}

/// The origin of a transport or provider built over HTTP from `url`, its
/// first argument: [`Origin::Local`] when it is a literal that names a node
/// on this machine, else [`Origin::Http`].
fn http_origin(url: Option<&Argument<'_>>) -> Origin {
    let local = url
        .and_then(|a| a.as_expression())
        .and_then(super::literal_text)
        .is_some_and(|(text, _)| crate::cfg::is_local_node(text));
    if local {
        Origin::Local
    } else {
        Origin::Http
    }
}

/// The names of a file bound to clients and providers, each with its origin.
///
/// The scope is the whole file, not each block: every binding of a name
/// counts (a declaration with a value, an assignment, a parameter, a
/// destructured or imported name), and a name whose bindings do not all agree
/// is [`Origin::Unknown`].
#[derive(Debug, Clone, Default)]
pub struct Scope {
    kinds: HashMap<String, Kind>,
    cx: Cx,
}

/// What a name holds, once its bindings are resolved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Client(Origin),
    Transport(Origin),
    Other,
}

/// What one binding gives a name, before names are resolved.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Val {
    Client(Origin),
    Transport(Origin),
    /// The value of another name.
    Alias(String),
    /// A viem client whose transport is the value of a name.
    ClientOver(String),
    Unknown,
}

impl Scope {
    /// Works out the scope of a parsed file. Only what this file says counts:
    /// bare Hardhat names (`ethers.provider`) need this file to import from
    /// "hardhat" or to use `hre`, whatever its neighbours import.
    pub(crate) fn build(program: &Program<'_>) -> Scope {
        let mut cx = Cx::default();
        cx.visit_program(program);
        let mut here = Direct::default();
        here.visit_program(program);
        cx.hardhat_here = here.signal.hardhat;
        let mut b = Bindings {
            cx: &cx,
            vals: HashMap::new(),
            handled: HashSet::new(),
            assigned: HashSet::new(),
        };
        b.visit_program(program);
        let kinds = resolve_all(&b.vals);
        Scope { kinds, cx }
    }

    /// The origin of the client or provider bound to `name`. A name that is
    /// not bound in the file, is bound to something else, or is bound more
    /// than once with different origins is [`Origin::Unknown`].
    pub fn origin_of(&self, name: &str) -> Origin {
        match self.kinds.get(name) {
            Some(Kind::Client(o)) => *o,
            _ => Origin::Unknown,
        }
    }

    /// The origin of the client or provider an expression stands for: a
    /// name, or a client built in place (`hre.ethers.provider`,
    /// `new JsonRpcProvider(url)`).
    pub fn origin_of_expr(&self, e: &Expression<'_>) -> Origin {
        match self.cx.val_of(e) {
            Val::Client(o) => o,
            Val::Alias(n) => self.origin_of(&n),
            Val::ClientOver(n) => match self.kinds.get(&n) {
                Some(Kind::Transport(o)) => *o,
                _ => Origin::Unknown,
            },
            Val::Transport(_) | Val::Unknown => Origin::Unknown,
        }
    }

    /// The library name a callee reaches (`webSocket`, `WebSocketProvider`,
    /// `multicall`, ...): a name imported from viem, ethers or Hardhat (or
    /// one of the names of viem that wagmi hands on) and bound nowhere else,
    /// a name bound nowhere in the file, or a member of a library namespace.
    /// `None` for a name of the file's own.
    pub(crate) fn library_callee<'e>(&'e self, callee: &'e Expression<'_>) -> Option<&'e str> {
        self.cx.callee_name(callee)
    }

    /// Whether the file takes one of viem's names from wagmi (`http`,
    /// `webSocket`, `fallback`, `createConfig`, `createClient`), which then
    /// count as viem's own for the rules about transports.
    pub(crate) fn viem_names_from_wagmi(&self) -> bool {
        self.cx.viem_from_wagmi
    }

    /// Like [`Scope::library_callee`], but a name bound nowhere in the file
    /// does not count: only a name imported from the libraries (and bound
    /// nowhere else) or a member of a library namespace.
    pub(crate) fn imported_callee<'e>(&'e self, callee: &'e Expression<'_>) -> Option<&'e str> {
        match strip(callee) {
            Expression::Identifier(i) if self.cx.bound_once(&i.name) => {
                self.cx.imported.get(i.name.as_str()).map(String::as_str)
            }
            Expression::StaticMemberExpression(m) if self.cx.is_namespace(&m.object) => {
                Some(m.property.name.as_str())
            }
            _ => None,
        }
    }
}
/// Resolves every bound name once, without recursion and without a depth
/// limit, so the answer does not depend on how the names are spelt or how
/// long a chain of aliases is. Each name is worked out at most once and
/// remembered, so the work grows with the number of bindings, not with the
/// number of alias paths. A name met again while it is being resolved is part
/// of a cycle and counts as [`Kind::Other`]; since `Other` absorbs every
/// other answer, every name on or above a cycle is `Other` whatever the order.
fn resolve_all(vals: &HashMap<String, Vec<Val>>) -> HashMap<String, Kind> {
    let mut done: HashMap<&str, Kind> = HashMap::new();
    let mut busy: HashSet<&str> = HashSet::new();
    for root in vals.keys() {
        if done.contains_key(root.as_str()) {
            continue;
        }
        // Each frame: a name, its bindings, the next binding to look at, and
        // the answer so far.
        let mut stack: Vec<(&str, &[Val], usize, Option<Kind>)> =
            vec![(root.as_str(), vals[root].as_slice(), 0, None)];
        busy.insert(root.as_str());
        // The answer of the frame just finished, owed to the one below it.
        let mut owed: Option<Kind> = None;
        while let Some(top) = stack.last_mut() {
            let (name, list, i, acc) = top;
            let k = if let Some(child) = owed.take() {
                // The binding at `i` named the child just resolved.
                Some(through(&list[*i], child))
            } else if *i == list.len() || *acc == Some(Kind::Other) {
                let kind = acc.unwrap_or(Kind::Other);
                busy.remove(*name);
                done.insert(name, kind);
                stack.pop();
                if !stack.is_empty() {
                    owed = Some(kind);
                }
                continue;
            } else {
                match &list[*i] {
                    Val::Client(o) => Some(Kind::Client(*o)),
                    Val::Transport(o) => Some(Kind::Transport(*o)),
                    Val::Unknown => Some(Kind::Other),
                    Val::Alias(n) | Val::ClientOver(n) => match vals.get_key_value(n) {
                        None => Some(through(&list[*i], Kind::Other)),
                        Some((key, _)) if busy.contains(key.as_str()) => Some(Kind::Other),
                        Some((key, next)) => match done.get(key.as_str()) {
                            Some(k) => Some(through(&list[*i], *k)),
                            None => {
                                busy.insert(key.as_str());
                                stack.push((key.as_str(), next.as_slice(), 0, None));
                                None
                            }
                        },
                    },
                }
            };
            if let Some(k) = k {
                let (_, _, i, acc) = stack.last_mut().expect("the frame is still there");
                *acc = match *acc {
                    None => Some(k),
                    Some(prev) if prev == k => Some(prev),
                    Some(_) => Some(Kind::Other),
                };
                *i += 1;
            }
        }
    }
    done.into_iter()
        .map(|(name, kind)| (name.to_string(), kind))
        .collect()
}

/// What a binding gives once the name it points to is resolved.
fn through(val: &Val, target: Kind) -> Kind {
    match (val, target) {
        (Val::ClientOver(_), Kind::Transport(o)) => Kind::Client(o),
        (Val::ClientOver(_), _) => Kind::Other,
        (_, k) => k,
    }
}

/// What is needed to read one expression: which names come from the
/// libraries, which names the file binds, and whether this file itself
/// speaks of Hardhat.
#[derive(Debug, Clone, Default)]
struct Cx {
    /// Whether this file imports from "hardhat" or uses `hre`.
    hardhat_here: bool,
    /// Local name to imported name, for names taken from the libraries
    /// (`import { x as y }`, `const { x } = require(...)`, Hardhat's
    /// `network.connect()`).
    imported: HashMap<String, String>,
    /// Local names that stand for a library as a whole (`import * as x`,
    /// `import x from`, `const x = require(...)`, `import x = require(...)`).
    namespaces: HashSet<String>,
    /// How many times each name is bound in the file.
    bound: HashMap<String, u32>,
    /// Whether the file takes one of [`VIEM_NAMES_OF_WAGMI`] from wagmi.
    viem_from_wagmi: bool,
}

impl Cx {
    fn bound_once(&self, name: &str) -> bool {
        self.bound.get(name) == Some(&1)
    }

    fn is_global(&self, name: &str) -> bool {
        !self.bound.contains_key(name)
    }

    /// What a name stands for, if it is the library's own name: a name
    /// imported from a library and bound nowhere else (under its imported
    /// name), or a name bound nowhere in the file (as written).
    fn library_name<'n>(&'n self, name: &'n str) -> Option<&'n str> {
        match self.imported.get(name) {
            Some(imported) if self.bound_once(name) => Some(imported),
            Some(_) => None,
            None if self.is_global(name) => Some(name),
            None => None,
        }
    }

    fn val_of(&self, e: &Expression<'_>) -> Val {
        match strip(e) {
            Expression::Identifier(i) => Val::Alias(i.name.to_string()),
            Expression::CallExpression(c) => self.call_val(c),
            Expression::NewExpression(n) => match self.callee_name(&n.callee) {
                Some("JsonRpcProvider" | "StaticJsonRpcProvider" | "JsonRpcBatchProvider") => {
                    Val::Client(http_origin(n.arguments.first()))
                }
                Some("BrowserProvider" | "Web3Provider") => Val::Client(Origin::Wallet),
                _ => Val::Unknown,
            },
            Expression::StaticMemberExpression(m)
                if m.property.name == "provider"
                    && self.is_hardhat_object(&m.object, &["ethers", "network"]) =>
            {
                Val::Client(Origin::Hardhat)
            }
            _ => Val::Unknown,
        }
    }

    fn call_val(&self, c: &CallExpression<'_>) -> Val {
        if let Expression::StaticMemberExpression(m) = strip(&c.callee) {
            let prop = m.property.name.as_str();
            if prop == "extend" {
                return match self.val_of(&m.object) {
                    v @ (Val::Client(_) | Val::Alias(_) | Val::ClientOver(_)) => v,
                    _ => Val::Unknown,
                };
            }
            if matches!(
                prop,
                "getPublicClient" | "getWalletClient" | "getTestClient"
            ) && self.is_hardhat_object(&m.object, &["viem"])
            {
                return Val::Client(Origin::Hardhat);
            }
        }
        match self.callee_name(&c.callee) {
            Some("createPublicClient" | "createWalletClient" | "createClient") => {
                self.client_from_options(c.arguments.first())
            }
            Some("http") => Val::Transport(http_origin(c.arguments.first())),
            Some("custom") => Val::Transport(Origin::Wallet),
            _ => Val::Unknown,
        }
    }

    /// The origin of a viem client from its options' `transport`. A
    /// `transport` that a later spread or computed key may replace, or that
    /// is given twice, is not trusted.
    fn client_from_options(&self, arg: Option<&Argument<'_>>) -> Val {
        let Some(Expression::ObjectExpression(obj)) =
            arg.and_then(|a| a.as_expression()).map(strip)
        else {
            return Val::Unknown;
        };
        let mut transport = None;
        let mut count = 0;
        let mut overridable = false;
        for p in &obj.properties {
            match p {
                ObjectPropertyKind::ObjectProperty(p)
                    if !p.computed && p.key.static_name().as_deref() == Some("transport") =>
                {
                    count += 1;
                    transport = Some(&p.value);
                }
                ObjectPropertyKind::ObjectProperty(p) if p.computed => {
                    overridable |= transport.is_some();
                }
                ObjectPropertyKind::SpreadProperty(_) => overridable |= transport.is_some(),
                ObjectPropertyKind::ObjectProperty(_) => {}
            }
        }
        if count != 1 || overridable {
            return Val::Unknown;
        }
        match transport.map(|t| self.val_of(t)) {
            Some(Val::Transport(o)) => Val::Client(o),
            Some(Val::Alias(n)) => Val::ClientOver(n),
            _ => Val::Unknown,
        }
    }

    /// The library name a call or `new` reaches: an identifier that is the
    /// library's own name (see [`Cx::library_name`]), or a member of a
    /// library namespace (`ethers.JsonRpcProvider`,
    /// `ethers.providers.Web3Provider`).
    fn callee_name<'e>(&'e self, callee: &'e Expression<'_>) -> Option<&'e str> {
        match strip(callee) {
            Expression::Identifier(i) => self.library_name(i.name.as_str()),
            Expression::StaticMemberExpression(m) if self.is_namespace(&m.object) => {
                Some(m.property.name.as_str())
            }
            _ => None,
        }
    }

    fn is_namespace(&self, e: &Expression<'_>) -> bool {
        match strip(e) {
            Expression::Identifier(i) => {
                let name = i.name.as_str();
                (self.namespaces.contains(name) && self.bound_once(name))
                    || matches!(self.library_name(name), Some("ethers" | "providers"))
            }
            Expression::StaticMemberExpression(m) => {
                m.property.name == "providers" && self.is_namespace(&m.object)
            }
            _ => false,
        }
    }

    /// `hre.<name>`, or a bare `<name>` that is Hardhat's own (imported from
    /// "hardhat" or a global) in a file that itself speaks of Hardhat.
    fn is_hardhat_object(&self, e: &Expression<'_>, names: &[&str]) -> bool {
        match strip(e) {
            Expression::StaticMemberExpression(m) => {
                names.contains(&m.property.name.as_str()) && is_ident(&m.object, "hre")
            }
            Expression::Identifier(i) => {
                self.hardhat_here
                    && self
                        .library_name(i.name.as_str())
                        .is_some_and(|n| names.contains(&n))
            }
            _ => false,
        }
    }

    fn import_from(&mut self, local: &str, imported: &str) {
        self.imported
            .insert(local.to_string(), imported.to_string());
    }
}

/// The required module of `require("...")`, if `e` is one.
fn required<'e>(e: &'e Expression<'_>) -> Option<&'e str> {
    match strip(e) {
        Expression::CallExpression(c) => c.common_js_require().map(|s| s.value.as_str()),
        _ => None,
    }
}

/// Whether names imported from a module count as the libraries' own callee
/// names (`http`, `createWalletClient`, `JsonRpcProvider`, ...): only viem,
/// ethers and Hardhat. fusorkit gives the signal but not these names; wagmi
/// gives only [`VIEM_NAMES_OF_WAGMI`] (see [`supplies_name`]).
fn supplies_names(spec: &str) -> bool {
    matches!(
        library_of(spec),
        Some(Library::Viem | Library::ViemActions | Library::Ethers | Library::Hardhat)
    )
}

/// Whether the name `imported`, taken from `spec`, counts as a library's
/// own name: any name of viem, ethers and Hardhat, and the names of viem
/// that wagmi hands on.
fn supplies_name(spec: &str, imported: &str) -> bool {
    supplies_names(spec)
        || library_of(spec) == Some(Library::Wagmi) && VIEM_NAMES_OF_WAGMI.contains(&imported)
}

/// The first pass: library names and binding counts.
///
/// A name in a type position (`type F = (http: string) => void`, an
/// interface's method signature, a function type in an annotation) binds
/// nothing and is not counted. A parameter of a real function, method or
/// constructor is a binding, so `constructor(private http: HttpClient)` makes
/// `http` bound twice and the imported `http` no longer counts in the file.
impl<'a> Visit<'a> for Cx {
    fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
        *slot(&mut self.bound, &it.name) += 1;
    }

    fn visit_ts_type(&mut self, _: &TSType<'a>) {}

    fn visit_ts_type_alias_declaration(&mut self, _: &TSTypeAliasDeclaration<'a>) {}

    fn visit_ts_interface_declaration(&mut self, _: &TSInterfaceDeclaration<'a>) {}

    fn visit_import_declaration(&mut self, it: &ImportDeclaration<'a>) {
        let source = it.source.value.as_str();
        let whole = supplies_names(source);
        for spec in it.specifiers.iter().flatten() {
            match spec {
                ImportDeclarationSpecifier::ImportSpecifier(s) => {
                    let imported = s.imported.name();
                    if supplies_name(source, &imported) {
                        self.viem_from_wagmi |= !whole;
                        self.import_from(&s.local.name, &imported);
                    }
                }
                ImportDeclarationSpecifier::ImportDefaultSpecifier(s) if whole => {
                    self.namespaces.insert(s.local.name.to_string());
                }
                ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) if whole => {
                    self.namespaces.insert(s.local.name.to_string());
                }
                _ => {}
            }
        }
        walk::walk_import_declaration(self, it);
    }

    fn visit_ts_import_equals_declaration(&mut self, it: &TSImportEqualsDeclaration<'a>) {
        if let TSModuleReference::ExternalModuleReference(r) = &it.module_reference {
            if supplies_names(&r.expression.value) {
                self.namespaces.insert(it.id.name.to_string());
            }
        }
        walk::walk_ts_import_equals_declaration(self, it);
    }

    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        if let Some(init) = &it.init {
            let module = required(init);
            let from_library = module.is_some_and(supplies_names);
            let from_wagmi = module.is_some_and(|m| library_of(m) == Some(Library::Wagmi));
            let from_hardhat = matches!(strip(init), Expression::CallExpression(c)
                if matches!(strip(&c.callee), Expression::StaticMemberExpression(m)
                    if m.property.name == "connect"
                        && (is_ident(&m.object, "network") || is_hre_member(&m.object, "network"))));
            match &it.id {
                BindingPattern::BindingIdentifier(id) if from_library => {
                    self.namespaces.insert(id.name.to_string());
                }
                BindingPattern::ObjectPattern(p) if from_library || from_wagmi || from_hardhat => {
                    for prop in &p.properties {
                        if let (Some(key), BindingPattern::BindingIdentifier(id)) =
                            (prop.key.static_name(), &prop.value)
                        {
                            let taken = if from_library {
                                true
                            } else if from_wagmi {
                                let viem = VIEM_NAMES_OF_WAGMI.contains(&key.as_ref());
                                self.viem_from_wagmi |= viem;
                                viem
                            } else {
                                matches!(key.as_ref(), "viem" | "ethers")
                            };
                            if taken {
                                self.import_from(&id.name, &key);
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        walk::walk_variable_declarator(self, it);
    }
}

/// Collects every binding of every name in the file.
struct Bindings<'c> {
    cx: &'c Cx,
    vals: HashMap<String, Vec<Val>>,
    /// Binding identifiers already recorded with their value.
    handled: HashSet<u32>,
    /// Assignment targets already recorded with their value.
    assigned: HashSet<u32>,
}

impl Bindings<'_> {
    fn push(&mut self, name: &str, val: Val) {
        slot(&mut self.vals, name).push(val);
    }

    /// `for (const c of ...)`: the declared names take values not seen here.
    fn for_left(&mut self, left: &ForStatementLeft<'_>) {
        if let ForStatementLeft::VariableDeclaration(d) = left {
            for decl in &d.declarations {
                if let BindingPattern::BindingIdentifier(id) = &decl.id {
                    self.push(&id.name, Val::Unknown);
                }
            }
        }
    }
}

impl<'a> Visit<'a> for Bindings<'_> {
    // Names in type positions bind nothing; see the first pass.
    fn visit_ts_type(&mut self, _: &TSType<'a>) {}

    fn visit_ts_type_alias_declaration(&mut self, _: &TSTypeAliasDeclaration<'a>) {}

    fn visit_ts_interface_declaration(&mut self, _: &TSInterfaceDeclaration<'a>) {}

    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        if let BindingPattern::BindingIdentifier(id) = &it.id {
            // `let c;` alone binds nothing yet; its assignments count.
            self.handled.insert(id.span.start);
            if let Some(init) = &it.init {
                let val = self.cx.val_of(init);
                self.push(&id.name, val);
            }
        }
        walk::walk_variable_declarator(self, it);
    }

    fn visit_for_of_statement(&mut self, it: &ForOfStatement<'a>) {
        self.for_left(&it.left);
        walk::walk_for_of_statement(self, it);
    }

    fn visit_for_in_statement(&mut self, it: &ForInStatement<'a>) {
        self.for_left(&it.left);
        walk::walk_for_in_statement(self, it);
    }

    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        if let AssignmentTarget::AssignmentTargetIdentifier(id) = &it.left {
            let val = if it.operator == AssignmentOperator::Assign {
                self.cx.val_of(&it.right)
            } else {
                Val::Unknown
            };
            self.assigned.insert(id.span.start);
            self.push(&id.name, val);
        }
        walk::walk_assignment_expression(self, it);
    }

    /// Any other place a name is written to: destructuring, `for (c of ...)`,
    /// `c++`.
    fn visit_simple_assignment_target(&mut self, it: &SimpleAssignmentTarget<'a>) {
        let wrapped = match it {
            SimpleAssignmentTarget::AssignmentTargetIdentifier(id) => {
                if !self.assigned.contains(&id.span.start) {
                    self.push(&id.name, Val::Unknown);
                }
                None
            }
            // `(c as any) = w`, `c! = w`, `(<any>c) = w`, `(c satisfies T) = w`.
            SimpleAssignmentTarget::TSAsExpression(e) => Some(&e.expression),
            SimpleAssignmentTarget::TSSatisfiesExpression(e) => Some(&e.expression),
            SimpleAssignmentTarget::TSNonNullExpression(e) => Some(&e.expression),
            SimpleAssignmentTarget::TSTypeAssertion(e) => Some(&e.expression),
            _ => None,
        };
        if let Some(Expression::Identifier(id)) = wrapped.map(|e| e.get_inner_expression()) {
            self.push(&id.name, Val::Unknown);
        }
        walk::walk_simple_assignment_target(self, it);
    }

    fn visit_assignment_target_property_identifier(
        &mut self,
        it: &AssignmentTargetPropertyIdentifier<'a>,
    ) {
        self.push(&it.binding.name, Val::Unknown);
        walk::walk_assignment_target_property_identifier(self, it);
    }

    fn visit_binding_identifier(&mut self, it: &BindingIdentifier<'a>) {
        if !self.handled.contains(&it.span.start) {
            self.push(&it.name, Val::Unknown);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn fixture_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/signal")
    }

    fn from_disk(p: &Path) -> Option<String> {
        std::fs::read_to_string(p).ok()
    }

    fn signal_of(rel: &str) -> Signal {
        let path = fixture_dir().join(rel);
        let src = std::fs::read_to_string(&path).unwrap();
        file_signal(&path, &src, &from_disk)
    }

    fn inline(src: &str) -> Signal {
        file_signal(Path::new("src/a.ts"), src, &|_| None)
    }

    #[test]
    fn viem_import_sets_viem() {
        let s = signal_of("direct/viem.ts");
        assert!(s.viem && !s.ethers && !s.hardhat && !s.fusorkit);
    }

    #[test]
    fn viem_actions_import_sets_viem() {
        assert!(signal_of("direct/viem-actions.ts").viem);
    }

    #[test]
    fn ethers_import_sets_ethers() {
        let s = signal_of("direct/ethers.ts");
        assert!(s.ethers && !s.viem);
    }

    #[test]
    fn ethersproject_import_sets_ethers() {
        assert!(signal_of("direct/ethersproject.ts").ethers);
    }

    #[test]
    fn require_of_ethers_sets_ethers() {
        assert!(signal_of("direct/require.js").ethers);
    }

    #[test]
    fn ethers_from_hardhat_sets_hardhat_and_ethers() {
        let s = signal_of("direct/hardhat-import.ts");
        assert!(s.hardhat && s.ethers && !s.viem);
    }

    #[test]
    fn hre_viem_sets_hardhat_and_viem() {
        let s = signal_of("direct/hre-viem.ts");
        assert!(s.hardhat && s.viem && !s.ethers);
    }

    #[test]
    fn hre_ethers_sets_hardhat_and_ethers() {
        let s = inline("export const p = hre.ethers.provider;\n");
        assert!(s.hardhat && s.ethers && !s.viem);
    }

    #[test]
    fn a_file_without_library_imports_has_no_signal() {
        assert_eq!(signal_of("direct/none.ts"), Signal::default());
    }

    #[test]
    fn fusorkit_import_sets_fusorkit() {
        let s = inline("import { fusionTransport } from \"fusorkit\";\n");
        assert!(s.fusorkit && !s.viem);
        assert!(inline("import { x } from \"fusorkit/viem\";\n").fusorkit);
    }

    #[test]
    fn lookalike_packages_give_no_signal() {
        let src = "import a from \"viem-extra\";\nimport b from \"ethers-utils\";\n\
                   import c from \"@ethersprojectx/a\";\nimport d from \"hardhat-deploy\";\n";
        assert_eq!(inline(src), Signal::default());
    }

    #[test]
    fn one_table_names_the_library_of_an_import_source() {
        use Library::*;
        for (spec, want) in [
            ("viem", Some(ViemActions)),
            ("viem/actions", Some(ViemActions)),
            ("viem/chains", Some(Viem)),
            ("viem-extra", None),
            ("ethers", Some(Ethers)),
            ("ethers/providers", Some(Ethers)),
            ("@ethersproject/providers", Some(Ethers)),
            ("ethers-utils", None),
            ("hardhat", Some(Hardhat)),
            ("hardhat/types", Some(HardhatModule)),
            ("@nomicfoundation/hardhat-viem/types", Some(HardhatModule)),
            ("hardhat-deploy", None),
            ("wagmi", Some(Wagmi)),
            ("wagmi/chains", Some(Wagmi)),
            ("@wagmi/core", Some(Wagmi)),
            ("@wagmi/core/actions", Some(Wagmi)),
            ("wagmi-extra", None),
            ("@wagmi/corex", None),
            ("fusorkit", Some(Fusorkit)),
            ("fusorkit/viem", Some(Fusorkit)),
            ("./viem", None),
            ("@/lib/viem", None),
        ] {
            assert_eq!(library_of(spec), want, "{spec}");
        }
    }

    #[test]
    fn re_exports_and_dynamic_imports_count() {
        assert!(inline("export * from \"viem\";\n").viem);
        assert!(inline("export { http } from \"viem\";\n").viem);
        assert!(inline("const m = await import(\"ethers\");\n").ethers);
    }

    #[test]
    fn a_bare_hre_or_ethers_name_is_not_hardhat() {
        // `hre` is not used through `.viem` or `.ethers`; `ethers.provider`
        // without a Hardhat import is not a Hardhat signal.
        let s = inline("console.log(hre.network.name);\nconst p = ethers.provider;\n");
        assert_eq!(s, Signal::default());
    }

    #[test]
    fn one_step_relative_import_carries_the_signal() {
        let s = signal_of("relative/main.ts");
        assert!(s.viem && !s.ethers);
    }

    #[test]
    fn two_steps_away_does_not() {
        let s = signal_of("relative/far.ts");
        assert!(!s.viem && !s.ethers && !s.hardhat && !s.fusorkit, "{s:?}");
    }

    fn with_neighbour(spec: &str, file: &str) -> Signal {
        let src = format!("import {{ client }} from \"{spec}\";\n");
        let want = PathBuf::from("src").join(file);
        file_signal(Path::new("src/main.ts"), &src, &move |p: &Path| {
            (p == want).then(|| "import { http } from \"viem\";\n".to_string())
        })
    }

    fn neighbours_of(files: &[(&str, &str)]) -> Vec<Neighbour> {
        let src: String = files
            .iter()
            .map(|(name, _)| {
                format!(
                    "import {{ x }} from \"./{}\";\n",
                    name.trim_end_matches(".ts")
                )
            })
            .collect();
        let s = file_signal(Path::new("src/main.ts"), &src, &|p: &Path| {
            files
                .iter()
                .find(|(name, _)| p == Path::new("src").join(name))
                .map(|(_, text)| text.to_string())
        });
        s.neighbours
    }

    #[test]
    fn each_readable_neighbour_is_recorded_with_its_library_values_and_members() {
        let found = neighbours_of(&[
            ("a.ts", "import { ethers } from \"hardhat\";\n"),
            ("b.ts", "import { x } from \"fusorkit\";\n"),
            (
                "c.ts",
                "import type { Address } from \"viem\";\nimport { type Hex } from \"viem\";\n",
            ),
            ("d.ts", "import { http, type Address } from \"viem\";\n"),
            (
                "e.ts",
                "export const db = { getLogs() {}, size: 1 };\nclass R { watch() {} count = 0; }\n",
            ),
            ("f.ts", "export * from \"ethers\";\n"),
            ("g.ts", "const v = require(\"viem\");\n"),
        ]);
        let by = |s: &str| found.iter().find(|n| n.source == s).unwrap();
        assert!(by("./a").library_values);
        assert!(!by("./b").library_values);
        assert!(
            !by("./c").library_values,
            "type-only imports carry no value"
        );
        assert!(by("./d").library_values);
        assert!(!by("./e").library_values);
        let members: Vec<&str> = by("./e").members.iter().map(String::as_str).collect();
        assert_eq!(members, ["count", "getLogs", "size", "watch"]);
        let exports: Vec<&str> = by("./e").exports.iter().map(String::as_str).collect();
        assert_eq!(exports, ["db"]);
        assert!(by("./f").library_values);
        assert!(by("./g").library_values);
        assert_eq!(found.len(), 7);
        assert!(neighbours_of(&[]).is_empty());
        let unread = file_signal(
            Path::new("src/main.ts"),
            "import { x } from \"./x\";\n",
            &|_| None,
        );
        assert!(unread.neighbours.is_empty());
    }

    #[test]
    fn a_neighbour_s_exported_names_are_recorded_apart_from_its_members() {
        let found = neighbours_of(&[(
            "a.ts",
            "export function getLogs() {}\nexport class Store {}\n\
             export const client = 1, { nested } = {};\nlet x = 2;\nexport { x as renamed };\n\
             function hidden() {}\n",
        )]);
        let exports: Vec<&str> = found[0].exports.iter().map(String::as_str).collect();
        assert_eq!(exports, ["Store", "client", "getLogs", "nested", "renamed"]);
        assert!(found[0].members.is_empty(), "{:?}", found[0].members);
    }

    #[test]
    fn a_neighbour_that_re_exports_a_relative_module_is_marked() {
        let found = neighbours_of(&[
            ("a.ts", "export { client } from \"./client\";\n"),
            ("b.ts", "export * from \"../client\";\n"),
            ("c.ts", "export * as lib from \"./lib\";\n"),
            ("d.ts", "export type { Deps } from \"./types\";\n"),
            ("e.ts", "export * from \"viem\";\n"),
            ("f.ts", "export const client = 1;\n"),
        ]);
        let by = |s: &str| found.iter().find(|n| n.source == s).unwrap();
        for s in ["./a", "./b", "./c"] {
            assert!(by(s).reexports, "{s}");
            assert!(!by(s).library_values, "{s}");
        }
        for s in ["./d", "./e", "./f"] {
            assert!(!by(s).reexports, "{s}");
        }
    }

    #[test]
    fn relative_import_tries_each_extension_and_index() {
        assert!(with_neighbour("./client", "client.ts").viem);
        assert!(with_neighbour("./client", "client.tsx").viem);
        assert!(with_neighbour("./client", "client.js").viem);
        assert!(with_neighbour("./client", "client.mjs").viem);
        assert!(with_neighbour("./client", "client/index.ts").viem);
        assert!(with_neighbour("./client.ts", "client.ts").viem);
        assert!(with_neighbour("./lib/client", "lib/client.ts").viem);
        assert!(!with_neighbour("./client", "other.ts").viem);
    }

    #[test]
    fn hardhat_network_connect_counts() {
        let s = inline(
            "import { network } from \"hardhat\";\nconst { viem } = await network.connect();\n",
        );
        assert!(s.hardhat && s.viem && !s.ethers);
        let s = inline("const { ethers } = await hre.network.connect();\n");
        assert!(s.hardhat && s.ethers && !s.viem);
        // Without a Hardhat import, a `network.connect()` of something else
        // says nothing.
        assert_eq!(
            inline("const { viem } = await network.connect();\n"),
            Signal::default()
        );
    }

    #[test]
    fn a_js_specifier_finds_the_ts_file() {
        assert!(with_neighbour("./client.js", "client.ts").viem);
        assert!(with_neighbour("./client.js", "client.js").viem);
    }

    #[test]
    fn a_neighbour_that_does_not_parse_gives_nothing() {
        let s = file_signal(
            Path::new("src/main.ts"),
            "import { a } from \"./a\";\n",
            &|_: &Path| Some("import { http } from \"viem\";\nlet x = {\n".to_string()),
        );
        assert_eq!(s, Signal::default());
    }

    #[test]
    fn parent_folder_import_is_resolved() {
        let src = "import { client } from \"../client\";\n";
        let s = file_signal(Path::new("src/sub/main.ts"), src, &|p: &Path| {
            (p == Path::new("src/sub/../client.ts"))
                .then(|| "import { http } from \"viem\";\n".to_string())
        });
        assert!(s.viem);
    }

    #[test]
    fn import_equals_require_gives_the_signal() {
        assert!(inline("import v = require(\"viem\");\n").viem);
        assert!(inline("import e = require(\"@ethersproject/providers\");\n").ethers);
    }

    #[test]
    fn a_neighbour_js_file_with_jsx_still_gives_its_signal() {
        let s = file_signal(
            Path::new("src/main.ts"),
            "import { App } from \"./app\";\n",
            &|p: &Path| {
                (p == Path::new("src/app.js")).then(|| {
                    "import { http } from \"viem\";\nexport const App = () => <div/>;\n".to_string()
                })
            },
        );
        assert!(s.viem);
    }

    #[test]
    fn folder_imports_try_only_index_files() {
        for spec in [
            ".",
            "..",
            "./",
            "../",
            "./lib/",
            "../lib/..",
            "./lib/.",
            "./lib/./",
        ] {
            for c in candidates(Path::new("src/a"), spec) {
                let name = c.file_name().and_then(|n| n.to_str()).unwrap_or("");
                assert!(name.starts_with("index."), "{spec} -> {}", c.display());
            }
        }
    }

    #[test]
    fn package_imports_are_not_read() {
        let s = file_signal(
            Path::new("src/main.ts"),
            "import x from \"some-lib\";\n",
            &|_: &Path| panic!("a package import must not be read"),
        );
        assert_eq!(s, Signal::default());
    }

    // --- Scope ---

    fn scope_of(src: &str) -> Scope {
        let alloc = oxc_allocator::Allocator::default();
        let ret = oxc_parser::Parser::new(&alloc, src, oxc_span::SourceType::ts()).parse();
        assert!(ret.errors.is_empty(), "{:?}", ret.errors);
        Scope::build(&ret.program)
    }

    #[test]
    fn public_client_over_http_is_http() {
        let s = scope_of(
            "import { createPublicClient, http } from \"viem\";\n\
             const c = createPublicClient({ transport: http(url) });\n",
        );
        assert_eq!(s.origin_of("c"), Origin::Http);
    }

    #[test]
    fn wallet_client_over_custom_is_wallet() {
        let s = scope_of("const w = createWalletClient({ transport: custom(window.ethereum) });\n");
        assert_eq!(s.origin_of("w"), Origin::Wallet);
    }

    #[test]
    fn browser_and_web3_providers_are_wallet() {
        let s = scope_of(
            "const a = new BrowserProvider(window.ethereum);\n\
             const b = new Web3Provider(window.ethereum);\n\
             const c = new ethers.BrowserProvider(window.ethereum);\n\
             const d = new ethers.providers.Web3Provider(window.ethereum);\n",
        );
        for n in ["a", "b", "c", "d"] {
            assert_eq!(s.origin_of(n), Origin::Wallet, "{n}");
        }
    }

    #[test]
    fn json_rpc_provider_is_http() {
        let s = scope_of(
            "const p = new JsonRpcProvider(url);\n\
             const q = new ethers.JsonRpcProvider(url);\n\
             const r = new ethers.providers.StaticJsonRpcProvider(url);\n",
        );
        for n in ["p", "q", "r"] {
            assert_eq!(s.origin_of(n), Origin::Http, "{n}");
        }
    }

    #[test]
    fn hardhat_providers_are_hardhat_under_the_hardhat_signal() {
        let src = "const a = hre.ethers.provider;\nconst b = ethers.provider;\n\
                   const c = await hre.viem.getPublicClient();\n";
        let s = scope_of(src);
        for n in ["a", "b", "c"] {
            assert_eq!(s.origin_of(n), Origin::Hardhat, "{n}");
        }
        let imported = scope_of(
            "import { ethers, network } from \"hardhat\";\n\
             const b = ethers.provider;\nconst n = network.provider;\n",
        );
        assert_eq!(imported.origin_of("b"), Origin::Hardhat);
        assert_eq!(imported.origin_of("n"), Origin::Hardhat);
        let without = scope_of("const b = ethers.provider;\n");
        assert_eq!(without.origin_of("b"), Origin::Unknown);
    }

    #[test]
    fn a_neighbours_hardhat_signal_does_not_make_bare_names_hardhat() {
        // The signal says hardhat (from a neighbour), but this file neither
        // imports from "hardhat" nor uses `hre`.
        let s = scope_of(
            "const b = ethers.provider;\nconst n = network.provider;\n\
             const c = await viem.getPublicClient();\n",
        );
        for n in ["b", "n", "c"] {
            assert_eq!(s.origin_of(n), Origin::Unknown, "{n}");
        }
    }

    #[test]
    fn a_bare_hardhat_name_bound_in_the_file_is_not_hardhat() {
        let s = scope_of(
            "import \"hardhat\";\nfunction f(ethers: any) { const b = ethers.provider; }\n",
        );
        assert_eq!(s.origin_of("b"), Origin::Unknown);
    }

    #[test]
    fn rebinding_without_a_recorded_value_makes_a_client_unknown() {
        let first = "const c = createPublicClient({ transport: http(u) });\n";
        for later in [
            "for (const c of wallets) {}\n",
            "for (const c in w) {}\n",
            "[c] = [w];\n",
            "({ c } = o);\n",
            "({ a: c } = o);\n",
            "for (c of ws) {}\n",
            "for (c in ws) {}\n",
            "c++;\n",
        ] {
            let s = scope_of(&format!("{first}{later}"));
            assert_eq!(s.origin_of("c"), Origin::Unknown, "{later}");
        }
        // A plain assignment of the same origin keeps it.
        let s = scope_of(&format!(
            "{first}c = createPublicClient({{ transport: http(v) }});\n"
        ));
        assert_eq!(s.origin_of("c"), Origin::Http);
    }

    #[test]
    fn only_viem_ethers_and_hardhat_supply_callee_names() {
        let s = scope_of(
            "import { http, createPublicClient } from \"fusorkit\";\n\
             const c = createPublicClient({ transport: http(u) });\n",
        );
        assert_eq!(s.origin_of("c"), Origin::Unknown);
        let s = scope_of("import * as k from \"fusorkit\";\nconst c = new k.JsonRpcProvider(u);\n");
        assert_eq!(s.origin_of("c"), Origin::Unknown);
    }

    #[test]
    fn names_in_type_positions_are_not_bindings() {
        for decl in [
            "type F = (http: string) => void;\n",
            "interface I { m(http: string): void; }\n",
            "let g: (http: string) => void;\n",
            "function f(cb: { m(http: string): void }) {}\n",
        ] {
            let s = scope_of(&format!(
                "import {{ createPublicClient, http }} from \"viem\";\n{decl}\
                 const c = createPublicClient({{ transport: http(u) }});\n"
            ));
            assert_eq!(s.origin_of("c"), Origin::Http, "{decl}");
        }
        // A real parameter is a binding.
        let s = scope_of(
            "import { createPublicClient, http } from \"viem\";\n\
             class S { constructor(private http: HttpClient) {} }\n\
             const c = createPublicClient({ transport: http(u) });\n",
        );
        assert_eq!(s.origin_of("c"), Origin::Unknown);
    }

    #[test]
    fn a_write_through_a_type_wrapper_makes_a_client_unknown() {
        let first = "const c = createPublicClient({ transport: http(u) });\n";
        for later in [
            "(c as any) = w;\n",
            "c! = w;\n",
            "(<any>c) = w;\n",
            "(c satisfies any) = w;\n",
            "[(c as any)] = [w];\n",
            "({ x: (c as any) } = o);\n",
            "for ((c as any) of ws) {}\n",
            "((c as any)!) = w;\n",
        ] {
            let s = scope_of(&format!("{first}{later}"));
            assert_eq!(s.origin_of("c"), Origin::Unknown, "{later}");
        }
    }

    #[test]
    fn a_transport_that_may_be_overridden_is_unknown() {
        let s = scope_of(
            "const a = createWalletClient({ transport: http(u), ...opts });\n\
             const b = createWalletClient({ transport: http(u), transport: custom(window.ethereum) });\n\
             const c = createWalletClient({ transport: http(u), [k]: v });\n\
             const d = createWalletClient({ ...opts, transport: http(u) });\n",
        );
        assert_eq!(s.origin_of("a"), Origin::Unknown);
        assert_eq!(s.origin_of("b"), Origin::Unknown);
        assert_eq!(s.origin_of("c"), Origin::Unknown);
        assert_eq!(s.origin_of("d"), Origin::Http);
    }

    #[test]
    fn callee_names_bound_to_something_else_do_not_count() {
        for src in [
            "function http(u: string) { return u; }\n\
             const c = createPublicClient({ transport: http(u) });\n",
            "function f(http: any) { const c = createWalletClient({ transport: http(u) }); }\n",
            "import { http } from \"./mine\";\nconst c = createPublicClient({ transport: http(u) });\n",
            "import { createWalletClient } from \"./wallet\";\n\
             const c = createWalletClient({ transport: http(u) });\n",
            "import { JsonRpcProvider } from \"@mysten/sui.js\";\nconst c = new JsonRpcProvider(conn);\n",
            "import ethers from \"./myethers\";\nconst c = new ethers.JsonRpcProvider(u);\n",
        ] {
            let s = scope_of(src);
            assert_eq!(s.origin_of("c"), Origin::Unknown, "{src}");
        }
    }

    #[test]
    fn callee_names_imported_from_the_libraries_count_under_any_name() {
        for src in [
            "import { createPublicClient as mk, http as h } from \"viem\";\n\
             const c = mk({ transport: h(u) });\n",
            "import * as v from \"viem\";\nconst c = v.createPublicClient({ transport: v.http(u) });\n",
            "import { JsonRpcProvider as P } from \"ethers\";\nconst c = new P(u);\n",
            "const { JsonRpcProvider } = require(\"ethers\");\nconst c = new JsonRpcProvider(u);\n",
            "const e = require(\"ethers\");\nconst c = new e.JsonRpcProvider(u);\n",
            "import { ethers } from \"ethers\";\nconst c = new ethers.JsonRpcProvider(u);\n",
            "const c = new ethers.providers.JsonRpcProvider(u);\n",
        ] {
            let s = scope_of(src);
            assert_eq!(s.origin_of("c"), Origin::Http, "{src}");
        }
    }

    #[test]
    fn a_parameter_is_unknown() {
        let s = scope_of("export async function f(client: any) { return client.getLogs(); }\n");
        assert_eq!(s.origin_of("client"), Origin::Unknown);
    }

    #[test]
    fn an_unbound_or_unrecognised_name_is_unknown() {
        let s = scope_of(
            "const c = makeClient();\nconst d = createPublicClient({ transport: webSocket(u) });\n",
        );
        assert_eq!(s.origin_of("c"), Origin::Unknown);
        assert_eq!(s.origin_of("d"), Origin::Unknown);
        assert_eq!(s.origin_of("nothing"), Origin::Unknown);
    }

    #[test]
    fn a_name_bound_twice_with_different_origins_is_unknown() {
        let s = scope_of(
            "const c = createPublicClient({ transport: http(url) });\n\
             function f() { const c = createWalletClient({ transport: custom(window.ethereum) }); }\n\
             function g(p: any) {}\nconst p = new JsonRpcProvider(url);\n",
        );
        assert_eq!(s.origin_of("c"), Origin::Unknown);
        assert_eq!(s.origin_of("p"), Origin::Unknown);
    }

    #[test]
    fn a_name_bound_twice_with_the_same_origin_keeps_it() {
        let s = scope_of(
            "function f() { const c = createPublicClient({ transport: http(a) }); }\n\
             function g() { const c = createPublicClient({ transport: http(b) }); }\n",
        );
        assert_eq!(s.origin_of("c"), Origin::Http);
    }

    #[test]
    fn transport_through_a_name_and_aliases_are_followed() {
        let s = scope_of(
            "const transport = http(url);\n\
             const c = createPublicClient({ transport });\n\
             const d = c;\n\
             const e = createWalletClient({ transport: custom(window.ethereum) }).extend(publicActions);\n\
             import { createPublicClient as make, http as h } from \"viem\";\n\
             const f = make({ transport: h(url) });\n",
        );
        assert_eq!(s.origin_of("c"), Origin::Http);
        assert_eq!(s.origin_of("d"), Origin::Http);
        assert_eq!(s.origin_of("e"), Origin::Wallet);
        assert_eq!(s.origin_of("f"), Origin::Http);
        // A transport is not a client.
        assert_eq!(s.origin_of("transport"), Origin::Unknown);
    }

    #[test]
    fn reassignment_to_another_origin_is_unknown() {
        let s = scope_of(
            "let c = createPublicClient({ transport: http(url) });\n\
             c = createPublicClient({ transport: custom(window.ethereum) });\n",
        );
        assert_eq!(s.origin_of("c"), Origin::Unknown);
    }

    #[test]
    fn origin_of_an_expression_built_in_place_or_named() {
        let src = "const c = createPublicClient({ transport: http(url) });\n\
                   hre.ethers.provider;\nnew JsonRpcProvider(url);\nc;\nother;\n";
        let alloc = oxc_allocator::Allocator::default();
        let ret = oxc_parser::Parser::new(&alloc, src, oxc_span::SourceType::ts()).parse();
        let scope = Scope::build(&ret.program);
        let exprs: Vec<Origin> = ret
            .program
            .body
            .iter()
            .filter_map(|s| match s {
                oxc_ast::ast::Statement::ExpressionStatement(e) => {
                    Some(scope.origin_of_expr(&e.expression))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            exprs,
            vec![Origin::Hardhat, Origin::Http, Origin::Http, Origin::Unknown]
        );
    }

    #[test]
    fn hardhat_viem_from_network_connect_is_hardhat() {
        let s = scope_of(
            "import { network } from \"hardhat\";\n\
             const { viem } = await network.connect();\nconst c = await viem.getPublicClient();\n",
        );
        assert_eq!(s.origin_of("c"), Origin::Hardhat);
    }

    #[test]
    fn many_crossing_aliases_and_a_cycle_resolve_quickly() {
        let mut src = String::from(
            "let n0 = createPublicClient({ transport: http(u) });\n\
             let n1 = createPublicClient({ transport: http(u) });\n",
        );
        for i in 2..40 {
            src.push_str(&format!("let n{i} = n{};\nn{i} = n{};\n", i - 1, i - 2));
        }
        src.push_str("let a = b;\nlet b = c;\nlet c = a;\nc = n0;\n");
        let start = std::time::Instant::now();
        let s = scope_of(&src);
        let took = start.elapsed();
        assert!(took < std::time::Duration::from_millis(250), "{took:?}");
        assert_eq!(s.origin_of("n39"), Origin::Http);
        for n in ["a", "b", "c"] {
            assert_eq!(s.origin_of(n), Origin::Unknown, "{n}");
        }
    }

    #[test]
    fn a_very_long_alias_chain_gives_every_name_the_same_origin() {
        // Names that sort with the chain, against it, and in no order.
        let namings: [fn(usize) -> String; 3] = [
            |i| format!("a{i:05}"),
            |i| format!("a{:05}", 9999 - i),
            |i| format!("a{:05}", (i * 7919) % 10007),
        ];
        for name in namings {
            let mut src = format!(
                "let {} = createPublicClient({{ transport: http(u) }});\n",
                name(0)
            );
            for i in 1..2000 {
                src.push_str(&format!("let {} = {};\n", name(i), name(i - 1)));
            }
            let s = scope_of(&src);
            for i in 0..2000 {
                assert_eq!(s.origin_of(&name(i)), Origin::Http, "{}", name(i));
            }
        }
    }

    #[test]
    fn a_client_without_a_recognised_transport_is_unknown() {
        let s = scope_of(
            "const c = createPublicClient({ ...opts });\nconst d = createPublicClient(opts);\n",
        );
        assert_eq!(s.origin_of("c"), Origin::Unknown);
        assert_eq!(s.origin_of("d"), Origin::Unknown);
    }
}
